// One picture at a time from the MIPI-CSI port of the ESP32-P4: RAW10 from the sensor, reduced to RAW8 by the ISP,
// moved to PSRAM by DW_GDMA. The sensor itself is driven over I2C by src/presence.rs.
//
// ESP-IDF's own driver (esp_cam_ctlr_csi, v5.5.7) must NOT be used here. Its frame interrupt also runs while
// a flash write has the cache off, and then calls dw_gdma_channel_config_transfer(), which lies in flash. Every
// saved setting could crash the panel (measured v0.7.84-0.7.85 test builds: WATCHDOG and panic within seconds,
// one of them lost the stored configuration). This file uses no interrupt at all: the caller's thread arms
// the DMA, lets the sensor send one frame and asks whether it has arrived.
//
// eye_arm() .. eye_take() also holds the lock every flash operation takes first, so the cache is never switched
// off in the middle of a frame: a write waits for the picture (up to ~0.15 s), a picture waits for the write.
#include "esp_cache.h"
#include "esp_check.h"
#include "esp_clk_tree.h"
#include "esp_heap_caps.h"
#include "esp_rom_sys.h"
#include "esp_private/cache_utils.h"
#include "esp_private/dw_gdma.h"
#include "esp_private/esp_clk_tree_common.h"
#include "esp_private/mipi_csi_share_hw_ctrl.h"
#include "esp_private/periph_ctrl.h"
#include "driver/isp.h"
#include "driver/jpeg_encode.h"
#include "hal/dw_gdma_ll.h"
#include "hal/mipi_csi_brg_ll.h"
#include "hal/mipi_csi_hal.h"
#include "hal/mipi_csi_ll.h"
#include "soc/mipi_csi_periph.h"

static const char *TAG = "eye";
static mipi_csi_hal_context_t s_hal;
static dw_gdma_channel_handle_t s_dma;
static int s_ch;
static isp_proc_handle_t s_isp;
static int s_brg = -1;
static uint8_t *s_buf;
static size_t s_len;

// The hardware then stays set up until eye_close(). After an error eye_close() must follow before the next try.
esp_err_t eye_open(uint32_t w, uint32_t h, int lanes, int mbps)
{
    s_len = w * h;
    if (!s_buf) { // kept for good: a channel that did not stop may still write to it
        s_buf = heap_caps_aligned_calloc(128, 1, (s_len + 127) & ~127u, MALLOC_CAP_SPIRAM);
    }
    ESP_RETURN_ON_FALSE(s_buf, ESP_ERR_NO_MEM, TAG, "no memory");

    PERIPH_RCC_ATOMIC() {
        mipi_csi_ll_enable_host_bus_clock(0, 0);
        mipi_csi_ll_enable_host_bus_clock(0, 1);
        mipi_csi_ll_reset_host_clock(0);
    }
    ESP_RETURN_ON_ERROR(mipi_csi_brg_claim(MIPI_CSI_BRG_USER_CSI, &s_brg), TAG, "bridge");
    ESP_RETURN_ON_ERROR(esp_clk_tree_enable_src((soc_module_clk_t)MIPI_CSI_PHY_CLK_SRC_DEFAULT, true), TAG, "clock");
    PERIPH_RCC_ATOMIC() {
        mipi_csi_ll_set_phy_clock_source(0, MIPI_CSI_PHY_CLK_SRC_DEFAULT);
        mipi_csi_ll_enable_phy_config_clock(0, 0);
        mipi_csi_ll_enable_phy_config_clock(0, 1);
    }
    // (the HAL's names for the two sizes are swapped: "height" goes into the pixels-per-line register)
    mipi_csi_hal_config_t hc = { .frame_height = w, .frame_width = h, .lanes_num = lanes, .lane_bit_rate_mbps = mbps };
    mipi_csi_hal_init(&s_hal, &hc);
    mipi_csi_brg_ll_set_burst_len(s_hal.bridge_dev, 512);
    mipi_csi_brg_ll_enable_color_conversion(s_hal.bridge_dev, true);
    mipi_csi_brg_ll_set_color_mode_bypass(s_hal.bridge_dev, true);

    dw_gdma_channel_alloc_config_t dc = {
        .src = {
            .block_transfer_type = DW_GDMA_BLOCK_TRANSFER_CONTIGUOUS,
            .role = DW_GDMA_ROLE_PERIPH_CSI,
            .handshake_type = DW_GDMA_HANDSHAKE_HW,
            .num_outstanding_requests = 5,
            .status_fetch_addr = MIPI_CSI_BRG_MEM_BASE,
        },
        .dst = {
            .block_transfer_type = DW_GDMA_BLOCK_TRANSFER_CONTIGUOUS,
            .role = DW_GDMA_ROLE_MEM,
            .handshake_type = DW_GDMA_HANDSHAKE_HW,
            .num_outstanding_requests = 5,
        },
        .flow_controller = DW_GDMA_FLOW_CTRL_SRC,
        .chan_priority = 0, // the screen's channel goes first
    };
    ESP_RETURN_ON_ERROR(dw_gdma_new_channel(&dc, &s_dma), TAG, "dma");
    ESP_RETURN_ON_ERROR(dw_gdma_channel_get_id(s_dma, &s_ch), TAG, "dma id");
    // A channel's interrupts reach the CPU after reset, and the driver only switches that off when callbacks
    // are registered. Without this the first finished frame raised an interrupt nobody clears: core 0 was
    // stuck in it for good (v0.7.85, v0.7.87 test builds).
    dw_gdma_ll_channel_enable_intr_propagation(DW_GDMA_LL_GET_HW(0), s_ch, UINT32_MAX, false);

    esp_isp_processor_cfg_t ic = {
        .clk_hz = 80 * 1000 * 1000,
        .input_data_source = ISP_INPUT_DATA_SOURCE_CSI,
        .input_data_color_type = ISP_COLOR_RAW10,
        .output_data_color_type = ISP_COLOR_RAW8,
        .h_res = w,
        .v_res = h,
    };
    ESP_RETURN_ON_ERROR(esp_isp_new_processor(&ic, &s_isp), TAG, "isp");
    return esp_isp_enable(s_isp);
}

// Give everything back, so that the next eye_open() resets the CSI host, the bridge and the ISP. Setting up only
// the sensor again does not bring the pictures back once the receiving side is stuck (v0.8.6: dead for hours,
// fine again after a restart). Only between eye_take() and eye_arm(). False = the DMA channel did not stop.
bool eye_close(void)
{
    bool stopped = true;
    if (s_isp) {
        esp_isp_disable(s_isp); // an error only says that it was not enabled yet
        ESP_ERROR_CHECK_WITHOUT_ABORT(esp_isp_del_processor(s_isp));
        s_isp = NULL;
    }
    if (s_dma) {
        stopped = !(DW_GDMA_LL_GET_HW(0)->chen0.val & (1u << s_ch));
        if (stopped) {
            dw_gdma_del_channel(s_dma);
        } // else it stays taken and the next eye_open() gets another one (there are 4)
        s_dma = NULL;
    }
    if (s_brg >= 0) {
        mipi_csi_brg_declaim(s_brg);
        s_brg = -1;
    }
    return stopped;
}

// Get ready for one frame. The sensor must be quiet, and start sending after this. Holds the flash until
// eye_take(), which must follow on the same thread, whatever this returns.
esp_err_t eye_arm(void)
{
    spi_flash_op_lock();
    dw_gdma_block_transfer_config_t t = {
        .src = {
            .addr = MIPI_CSI_BRG_MEM_BASE,
            .burst_mode = DW_GDMA_BURST_MODE_FIXED,
            .burst_items = DW_GDMA_BURST_ITEMS_512,
            .burst_len = 16,
            .width = DW_GDMA_TRANS_WIDTH_64,
        },
        .dst = {
            .addr = (uint32_t)s_buf,
            .burst_mode = DW_GDMA_BURST_MODE_INCREMENT,
            .burst_items = DW_GDMA_BURST_ITEMS_512,
            .burst_len = 16,
            .width = DW_GDMA_TRANS_WIDTH_64,
        },
        .size = s_len / 8,
    };
    ESP_RETURN_ON_ERROR(dw_gdma_channel_config_transfer(s_dma, &t), TAG, "transfer");
    ESP_RETURN_ON_ERROR(dw_gdma_channel_enable_ctrl(s_dma, true), TAG, "start");
    mipi_csi_brg_ll_enable(s_hal.bridge_dev, true);
    return ESP_OK;
}

// The whole frame is in memory (the DMA channel switches itself off then).
bool eye_ready(void)
{
    return !(DW_GDMA_LL_GET_HW(0)->chen0.val & (1u << s_ch));
}

// Stop receiving.
static const uint8_t *finish(void)
{
    bool ok = eye_ready();
    mipi_csi_brg_ll_enable(s_hal.bridge_dev, false);
    if (!ok) {
        // like dw_gdma_channel_abort(), which would wait for ever for a channel that does not answer
        dw_gdma_dev_t *dev = DW_GDMA_LL_GET_HW(0);
        dw_gdma_channel_enable_ctrl(s_dma, false);
        esp_rom_delay_us(100);
        if (!eye_ready()) {
            dev->chen1.val = 0x101u << s_ch;
            for (int i = 0; i < 100 && (dev->chen1.val & (0x101u << s_ch)); i++) {
                esp_rom_delay_us(10);
            }
        }
        return NULL;
    }
    if (esp_cache_msync(s_buf, (s_len + 127) & ~127u, ESP_CACHE_MSYNC_FLAG_DIR_M2C) != ESP_OK) {
        return NULL;
    }
    return s_buf;
}

// The picture (w * h bytes) if a whole frame came, else NULL. The sensor must have been told to stop.
const uint8_t *eye_take(void)
{
    const uint8_t *p = finish();
    spi_flash_op_unlock();
    return p;
}

// ---- pictures for the web page: RGB888 (B, G, R in memory) -> JPEG in the chip's codec. Only set up while someone looks.
static jpeg_encoder_handle_t s_jpeg;
static uint8_t *s_rgb, *s_out;
static size_t s_rgb_len, s_out_len;

void eye_jpeg_close(void)
{
    if (s_jpeg) {
        jpeg_del_encoder_engine(s_jpeg);
        s_jpeg = NULL;
    }
    free(s_rgb);
    free(s_out);
    s_rgb = s_out = NULL;
}

// The buffer to fill with w * h * 3 bytes, NULL = no memory (then nothing stays allocated).
uint8_t *eye_jpeg_open(uint32_t w, uint32_t h)
{
    jpeg_encode_engine_cfg_t ec = { .timeout_ms = 200 };
    jpeg_encode_memory_alloc_cfg_t in = { .buffer_direction = JPEG_ENC_ALLOC_INPUT_BUFFER };
    jpeg_encode_memory_alloc_cfg_t out = { .buffer_direction = JPEG_ENC_ALLOC_OUTPUT_BUFFER };
    s_rgb = jpeg_alloc_encoder_mem(w * h * 3, &in, &s_rgb_len);
    s_out = jpeg_alloc_encoder_mem(w * h, &out, &s_out_len);
    if (!s_rgb || !s_out || jpeg_new_encoder_engine(&ec, &s_jpeg) != ESP_OK) {
        eye_jpeg_close();
        return NULL;
    }
    return s_rgb;
}

// Length of the JPEG at *out (valid until the next call), 0 = failed.
uint32_t eye_jpeg(uint32_t w, uint32_t h, uint32_t quality, const uint8_t **out)
{
    jpeg_encode_cfg_t c = {
        .width = w,
        .height = h,
        .src_type = JPEG_ENCODE_IN_FORMAT_RGB888,
        .sub_sample = JPEG_DOWN_SAMPLING_YUV422,
        .image_quality = quality,
    };
    uint32_t n = 0;
    *out = s_out;
    return jpeg_encoder_process(s_jpeg, &c, s_rgb, w * h * 3, s_out, s_out_len, &n) == ESP_OK ? n : 0;
}
