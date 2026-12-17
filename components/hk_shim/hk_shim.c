// See include/hk_shim.h.
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <freertos/FreeRTOS.h>
#include <freertos/semphr.h>
#include <esp_log.h>
#include <esp_timer.h>

#include <hap.h>
#include <hap_apple_chars.h>
#include <hap_apple_servs.h>

#include "hk_shim.h"

static const char *TAG = "hk";

#define MAX_ACC 40
/// A removed accessory is freed this long after it left the database (a request that was
/// walking the list when it was removed has long finished by then).
#define FREE_AFTER_US (30LL * 1000 * 1000)

typedef struct {
    uint32_t aid; // 0 = free slot
    int type;
    bool online;
    hap_acc_t *acc;
    hap_char_t *main; // On / current temperature / contact state … / current position
    hap_char_t *target;
    hap_char_t *pos_state;
    hap_char_t *btn[6]; // HK_BUTTON: programmable switch event of each button
    int nbtn;
} slot_t;

typedef struct {
    hap_acc_t *acc;
    int64_t since;
} grave_t;

static slot_t slots[MAX_ACC];
static grave_t graves[MAX_ACC];
static SemaphoreHandle_t lock;
static hk_write_fn on_write;
static volatile int conns;
static char uri[32];

static slot_t *find(uint32_t aid)
{
    for (int i = 0; i < MAX_ACC; i++) {
        if (slots[i].aid == aid) {
            return &slots[i];
        }
    }
    return NULL;
}

static void bury_old(bool all)
{
    int64_t now = esp_timer_get_time();
    for (int i = 0; i < MAX_ACC; i++) {
        if (graves[i].acc && (all || now - graves[i].since > FREE_AFTER_US)) {
            hap_acc_delete(graves[i].acc);
            graves[i].acc = NULL;
        }
    }
}

static int identify(hap_acc_t *ha)
{
    ESP_LOGI(TAG, "identify aid %u", (unsigned)hap_acc_get_aid(ha));
    return HAP_SUCCESS;
}

static void on_event(hap_event_t event, void *data)
{
    switch (event) {
    case HAP_EVENT_CTRL_CONNECTED:
        conns++;
        break;
    case HAP_EVENT_CTRL_DISCONNECTED:
        if (conns > 0) {
            conns--;
        }
        break;
    case HAP_EVENT_CTRL_PAIRED:
        ESP_LOGW(TAG, "paired: %s", data ? (char *)data : "?");
        break;
    case HAP_EVENT_CTRL_UNPAIRED:
        ESP_LOGW(TAG, "unpaired: %s", data ? (char *)data : "?");
        break;
    case HAP_EVENT_PAIRING_STARTED:
        ESP_LOGW(TAG, "pairing started");
        break;
    case HAP_EVENT_PAIRING_ABORTED:
        ESP_LOGW(TAG, "pairing aborted");
        break;
    default:
        break;
    }
}

static int read_cb(hap_char_t *hc, hap_status_t *status, void *serv_priv, void *read_priv)
{
    uint32_t aid = (uint32_t)(uintptr_t)serv_priv;
    bool online = false;
    xSemaphoreTake(lock, portMAX_DELAY);
    slot_t *s = find(aid);
    online = s && s->online;
    xSemaphoreGive(lock);
    if (!online) {
        *status = HAP_STATUS_COMM_ERR;
        return HAP_FAIL;
    }
    *status = HAP_STATUS_SUCCESS;
    return HAP_SUCCESS;
}

static int write_cb(hap_write_data_t write_data[], int count, void *serv_priv, void *write_priv)
{
    uint32_t aid = (uint32_t)(uintptr_t)serv_priv;
    int ret = HAP_SUCCESS;
    for (int i = 0; i < count; i++) {
        hap_write_data_t *w = &write_data[i];
        const char *uuid = hap_char_get_type_uuid(w->hc);
        int32_t v;
        if (!strcmp(uuid, HAP_CHAR_UUID_ON)) {
            v = w->val.b ? 1 : 0;
        } else if (!strcmp(uuid, HAP_CHAR_UUID_TARGET_POSITION)) {
            v = (int32_t)w->val.u;
        } else {
            *(w->status) = HAP_STATUS_RES_ABSENT;
            ret = HAP_FAIL;
            continue;
        }
        if (on_write && on_write(aid, v) == 0) {
            hap_char_update_val(w->hc, &w->val);
            *(w->status) = HAP_STATUS_SUCCESS;
        } else {
            *(w->status) = HAP_STATUS_COMM_ERR;
            ret = HAP_FAIL;
        }
    }
    return ret;
}

int hk_init(const char *name, const char *serial, const char *fw, const char *code, const char *setup_id, hk_write_fn w)
{
    lock = xSemaphoreCreateMutex();
    on_write = w;

    hap_cfg_t cfg;
    hap_get_config(&cfg);
    cfg.unique_param = UNIQUE_NONE;
    cfg.max_event_notif_chars = MAX_ACC + 4;
    hap_set_config(&cfg);

    if (hap_init(HAP_TRANSPORT_WIFI) != HAP_SUCCESS) {
        return -1;
    }
    hap_register_event_handler(on_event);

    hap_acc_cfg_t acfg = {
        .name = (char *)name,
        .manufacturer = "nvr-panel",
        .model = "NVR Panel",
        .serial_num = (char *)serial,
        .fw_rev = (char *)fw,
        .hw_rev = NULL,
        .pv = "1.1.0",
        .identify_routine = identify,
        .cid = HAP_CID_BRIDGE,
    };
    hap_acc_t *bridge = hap_acc_create(&acfg);
    if (!bridge) {
        return -2;
    }
    uint8_t product_data[] = {'N', 'V', 'R', 'P', 'A', 'N', 'E', 'L'};
    hap_acc_add_product_data(bridge, product_data, sizeof(product_data));
    hap_acc_add_wifi_transport_service(bridge, 0);
    hap_add_accessory(bridge);

    hap_set_setup_code(code);
    hap_set_setup_id(setup_id);
    return 0;
}

int hk_add(uint32_t aid, int type, const char *name)
{
    if (aid < 2) {
        return -1;
    }
    xSemaphoreTake(lock, portMAX_DELAY);
    bury_old(false);
    slot_t *s = find(aid);
    if (s) {
        xSemaphoreGive(lock);
        return -2;
    }
    s = find(0);
    if (!s) {
        xSemaphoreGive(lock);
        return -3;
    }
    char serial[12];
    snprintf(serial, sizeof(serial), "W%u", (unsigned)aid);
    hap_acc_cfg_t cfg = {
        .name = (char *)name,
        .manufacturer = "nvr-panel",
        .model = "Widget",
        .serial_num = serial,
        .fw_rev = "1.0",
        .hw_rev = NULL,
        .pv = "1.1.0",
        .identify_routine = identify,
        .cid = HAP_CID_BRIDGE,
    };
    hap_acc_t *acc = hap_acc_create(&cfg);
    hap_serv_t *sv = NULL;
    const char *main_uuid = NULL;
    switch (type) {
    case HK_SWITCH:
        sv = hap_serv_switch_create(false);
        main_uuid = HAP_CHAR_UUID_ON;
        break;
    case HK_OUTLET:
        sv = hap_serv_outlet_create(false, true);
        main_uuid = HAP_CHAR_UUID_ON;
        break;
    case HK_TEMP:
        sv = hap_serv_temperature_sensor_create(0);
        main_uuid = HAP_CHAR_UUID_CURRENT_TEMPERATURE;
        break;
    case HK_HUMID:
        sv = hap_serv_humidity_sensor_create(0);
        main_uuid = HAP_CHAR_UUID_CURRENT_RELATIVE_HUMIDITY;
        break;
    case HK_CONTACT:
        sv = hap_serv_contact_sensor_create(0);
        main_uuid = HAP_CHAR_UUID_CONTACT_SENSOR_STATE;
        break;
    case HK_LEAK:
        sv = hap_serv_leak_sensor_create(0);
        main_uuid = HAP_CHAR_UUID_LEAK_DETECTED;
        break;
    case HK_SMOKE:
        sv = hap_serv_smoke_sensor_create(0);
        main_uuid = HAP_CHAR_UUID_SMOKE_DETECTED;
        break;
    case HK_MOTION:
        sv = hap_serv_motion_sensor_create(false);
        main_uuid = HAP_CHAR_UUID_MOTION_DETECTED;
        break;
    case HK_OCCUPANCY:
        sv = hap_serv_occupancy_sensor_create(0);
        main_uuid = HAP_CHAR_UUID_OCCUPANCY_DETECTED;
        break;
    case HK_COVER:
        sv = hap_serv_window_covering_create(0, 0, 2);
        main_uuid = HAP_CHAR_UUID_CURRENT_POSITION;
        break;
    default:
        break;
    }
    if (!acc || !sv) {
        if (sv) {
            hap_serv_delete(sv);
        }
        if (acc) {
            hap_acc_delete(acc);
        }
        xSemaphoreGive(lock);
        return -4;
    }
    hap_serv_add_char(sv, hap_char_name_create((char *)name));
    hap_serv_set_priv(sv, (void *)(uintptr_t)aid);
    hap_serv_set_read_cb(sv, read_cb);
    if (type == HK_SWITCH || type == HK_OUTLET || type == HK_COVER) {
        hap_serv_set_write_cb(sv, write_cb);
    }
    hap_acc_add_serv(acc, sv);

    s->aid = aid;
    s->type = type;
    s->online = false;
    s->acc = acc;
    s->main = hap_serv_get_char_by_uuid(sv, main_uuid);
    s->target = type == HK_COVER ? hap_serv_get_char_by_uuid(sv, HAP_CHAR_UUID_TARGET_POSITION) : NULL;
    s->pos_state = type == HK_COVER ? hap_serv_get_char_by_uuid(sv, HAP_CHAR_UUID_POSITION_STATE) : NULL;
    hap_add_bridged_accessory(acc, (int)aid);
    xSemaphoreGive(lock);
    return 0;
}

int hk_add_buttons(uint32_t aid, const char *name, int n)
{
    if (aid < 2 || n < 1 || n > 6) {
        return -1;
    }
    xSemaphoreTake(lock, portMAX_DELAY);
    bury_old(false);
    slot_t *s = find(aid) ? NULL : find(0);
    if (!s) {
        xSemaphoreGive(lock);
        return -2;
    }
    char serial[12];
    snprintf(serial, sizeof(serial), "W%u", (unsigned)aid);
    hap_acc_cfg_t cfg = {
        .name = (char *)name,
        .manufacturer = "nvr-panel",
        .model = "Button",
        .serial_num = serial,
        .fw_rev = "1.0",
        .hw_rev = NULL,
        .pv = "1.1.0",
        .identify_routine = identify,
        .cid = HAP_CID_BRIDGE,
    };
    hap_acc_t *acc = hap_acc_create(&cfg);
    if (!acc) {
        xSemaphoreGive(lock);
        return -4;
    }
    memset(s, 0, sizeof(*s));
    // buttons are told apart by number (Service Label namespace 1 = Arabic numerals)
    if (n > 1) {
        hap_acc_add_serv(acc, hap_serv_service_label_create(1));
    }
    for (int i = 0; i < n; i++) {
        hap_serv_t *sv = hap_serv_stateless_programmable_switch_create(0);
        char bn[12];
        snprintf(bn, sizeof(bn), "Nút %d", i + 1);
        hap_serv_add_char(sv, hap_char_name_create(bn));
        hap_serv_add_char(sv, hap_char_service_label_index_create(i + 1));
        hap_serv_set_priv(sv, (void *)(uintptr_t)aid);
        hap_acc_add_serv(acc, sv);
        s->btn[i] = hap_serv_get_char_by_uuid(sv, HAP_CHAR_UUID_PROGRAMMABLE_SWITCH_EVENT);
    }
    s->aid = aid;
    s->type = HK_BUTTON;
    s->online = true;
    s->acc = acc;
    s->nbtn = n;
    hap_add_bridged_accessory(acc, (int)aid);
    xSemaphoreGive(lock);
    return 0;
}

void hk_press(uint32_t aid, int button, int ev)
{
    xSemaphoreTake(lock, portMAX_DELAY);
    slot_t *s = find(aid);
    if (s && aid && s->type == HK_BUTTON && button >= 1 && button <= s->nbtn && ev >= 0 && ev <= 2) {
        hap_val_t v = {.u = (uint32_t)ev};
        // event-only characteristic: the SDK notifies every press, even a repeat of the last one
        hap_char_update_val(s->btn[button - 1], &v);
    }
    xSemaphoreGive(lock);
}

void hk_remove(uint32_t aid)
{
    xSemaphoreTake(lock, portMAX_DELAY);
    bury_old(false);
    slot_t *s = find(aid);
    if (s && aid) {
        hap_remove_bridged_accessory(s->acc);
        for (int i = 0; i < MAX_ACC; i++) {
            if (!graves[i].acc) {
                graves[i].acc = s->acc;
                graves[i].since = esp_timer_get_time();
                break;
            }
        }
        // no free grave (40 removals within 30 s): leak it rather than free it under a reader
        memset(s, 0, sizeof(*s));
    }
    xSemaphoreGive(lock);
}

int hk_start(void)
{
    return hap_start();
}

int hk_stop(void)
{
    conns = 0;
    return hap_stop();
}

int hk_bump(void)
{
    return hap_update_config_number();
}

static void update(hap_char_t *hc, int type, float value)
{
    if (!hc) {
        return;
    }
    const hap_val_t *old = hap_char_get_val(hc);
    hap_val_t v;
    switch (type) {
    case HK_SWITCH:
    case HK_OUTLET:
    case HK_MOTION:
        v.b = value != 0;
        if (old && old->b == v.b) {
            return;
        }
        break;
    case HK_TEMP:
    case HK_HUMID:
        v.f = type == HK_HUMID ? (value < 0 ? 0 : value > 100 ? 100 : value) : (value < -270 ? -270 : value > 100 ? 100 : value);
        if (old && old->f == v.f) {
            return;
        }
        break;
    default: // uint8 values
        v.u = value <= 0 ? 0 : value >= 100 ? 100 : (uint32_t)(value + 0.5f);
        if (old && old->u == v.u) {
            return;
        }
        break;
    }
    hap_char_update_val(hc, &v);
}

void hk_set(uint32_t aid, float value)
{
    xSemaphoreTake(lock, portMAX_DELAY);
    slot_t *s = find(aid);
    if (s && aid) {
        update(s->main, s->type, value);
    }
    xSemaphoreGive(lock);
}

void hk_set_cover(uint32_t aid, int current, int target, int state)
{
    xSemaphoreTake(lock, portMAX_DELAY);
    slot_t *s = find(aid);
    if (s && aid && s->type == HK_COVER) {
        update(s->main, HK_COVER, current);
        update(s->target, HK_COVER, target);
        update(s->pos_state, HK_COVER, state);
    }
    xSemaphoreGive(lock);
}

void hk_set_online(uint32_t aid, bool online)
{
    xSemaphoreTake(lock, portMAX_DELAY);
    slot_t *s = find(aid);
    if (s && aid) {
        s->online = online;
    }
    xSemaphoreGive(lock);
}

int hk_paired(void)
{
    return hap_get_paired_controller_count();
}

int hk_conns(void)
{
    return conns;
}

int hk_reset_pairings(void)
{
    return hap_reset_pairings();
}

const char *hk_setup_uri(const char *code, const char *setup_id)
{
    char *p = esp_hap_get_setup_payload((char *)code, (char *)setup_id, false, HAP_CID_BRIDGE);
    if (!p) {
        return "";
    }
    snprintf(uri, sizeof(uri), "%s", p);
    free(p);
    return uri;
}
