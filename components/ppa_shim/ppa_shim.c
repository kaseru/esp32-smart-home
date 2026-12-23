// Camera picture -> framebuffer with the PPA of the ESP32-P4 (scales and turns YUV into RGB565 in hardware).
// Called by src/ppa.rs, always from the camera task.
#include "driver/ppa.h"
#include "esp_attr.h"
#include "esp_cache.h"
#include "freertos/FreeRTOS.h"
#include "freertos/semphr.h"

// The driver's own blocking mode waits for ever; here a PPA that does not answer only costs this long, once.
// A flash erase holds its interrupt back, so this is far more than the few ms a picture takes.
#define WAIT_MS 2000

static ppa_client_handle_t s_ppa;
static SemaphoreHandle_t s_done;
static StaticSemaphore_t s_done_mem;

static bool IRAM_ATTR on_done(ppa_client_handle_t c, ppa_event_data_t *e, void *arg)
{
    BaseType_t woken = pdFALSE;
    xSemaphoreGiveFromISR(s_done, &woken);
    return woken == pdTRUE;
}

esp_err_t ppa_shim_open(void)
{
    ppa_client_config_t cc = { .oper_type = PPA_OPERATION_SRM, .max_pending_trans_num = 1 };
    esp_err_t r = ppa_register_client(&cc, &s_ppa);
    if (r != ESP_OK) {
        return r;
    }
    s_done = xSemaphoreCreateBinaryStatic(&s_done_mem);
    ppa_event_callbacks_t cb = { .on_trans_done = on_done };
    return ppa_client_register_event_callbacks(s_ppa, &cb);
}

// Block (bx, by, bw x bh; all even) of the picture `in` (iw x ih, packed YUV420: lines of U Y Y, then V Y Y) enlarged sx/16 x sy/16 to (x, y) of the
// RGB565 framebuffer `fb` (fw x fh). `fb` starts on a cache line and is a whole number of them long.
// ESP_ERR_TIMEOUT: the PPA may still be writing, do not use it again.
esp_err_t ppa_shim_draw(const void *in, uint32_t iw, uint32_t ih, uint32_t bx, uint32_t by, uint32_t bw, uint32_t bh, void *fb, uint32_t fw, uint32_t fh,
                        uint32_t x, uint32_t y, uint32_t sx, uint32_t sy)
{
    // The driver drops what the cache holds of every whole row it writes to, also beside the picture.
    // Whatever was drawn there must be in memory first.
    esp_cache_msync((uint16_t *)fb + y * fw, (size_t)(bh * sy / 16) * fw * 2,
                    ESP_CACHE_MSYNC_FLAG_DIR_C2M | ESP_CACHE_MSYNC_FLAG_UNALIGNED);
    ppa_srm_oper_config_t c = {
        .in = {
            .buffer = in, .pic_w = iw, .pic_h = ih, .block_w = bw, .block_h = bh,
            .block_offset_x = bx, .block_offset_y = by,
            .srm_cm = PPA_SRM_COLOR_MODE_YUV420,
            .yuv_range = PPA_COLOR_RANGE_LIMIT,
            .yuv_std = PPA_COLOR_CONV_STD_RGB_YUV_BT601,
        },
        .out = {
            .buffer = fb, .buffer_size = fw * fh * 2, .pic_w = fw, .pic_h = fh,
            .block_offset_x = x, .block_offset_y = y,
            .srm_cm = PPA_SRM_COLOR_MODE_RGB565,
        },
        .rotation_angle = PPA_SRM_ROTATION_ANGLE_0,
        .scale_x = sx / 16.0f,
        .scale_y = sy / 16.0f,
        .mode = PPA_TRANS_MODE_NON_BLOCKING,
    };
    xSemaphoreTake(s_done, 0);
    esp_err_t r = ppa_do_scale_rotate_mirror(s_ppa, &c);
    if (r != ESP_OK) {
        return r;
    }
    return xSemaphoreTake(s_done, pdMS_TO_TICKS(WAIT_MS)) == pdTRUE ? ESP_OK : ESP_ERR_TIMEOUT;
}
