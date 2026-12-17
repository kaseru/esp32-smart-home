// Thin wrapper over esp-homekit-sdk for src/homekit.rs: one bridge, bridged accessories keyed by
// a fixed AID, one main value each. Everything the Rust side needs, nothing more.
#pragma once

#include <stdbool.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/// Accessory types (src/homekit.rs maps widgets onto these).
enum {
    HK_SWITCH = 0,
    HK_OUTLET = 1,
    HK_TEMP = 2,      // value = °C
    HK_HUMID = 3,     // value = %
    HK_CONTACT = 4,   // value 1 = open (not detected)
    HK_LEAK = 5,      // value 1 = leak
    HK_SMOKE = 6,     // value 1 = smoke
    HK_MOTION = 7,    // value 1 = motion
    HK_OCCUPANCY = 8, // value 1 = occupied
    HK_COVER = 9,     // value = current position 0..100
    HK_BUTTON = 10,   // wireless switch: hk_add_buttons / hk_press
};

/// Write from a controller: switch 0/1, cover target position 0..100. Runs on the HAP server
/// task: must only queue the command. Return 0 = accepted, else the accessory answers "busy".
typedef int (*hk_write_fn)(uint32_t aid, int32_t value);

/// Set the identity and callbacks, create the bridge. Call once, before hk_add / hk_start.
/// code = "123-45-678", setup_id = 4 chars [0-9A-Z].
int hk_init(const char *name, const char *serial, const char *fw, const char *code, const char *setup_id, hk_write_fn w);
/// Add a bridged accessory (also after hk_start: Apple Home picks it up through the config number).
int hk_add(uint32_t aid, int type, const char *name);
/// Add a wireless switch with `n` buttons (1..6): stateless programmable switches "Nút 1"…,
/// each can get its own Apple Home automation for a single / double press and a hold.
int hk_add_buttons(uint32_t aid, const char *name, int n);
/// A button was pressed: button 1..n, ev 0 = single press, 1 = double press, 2 = hold.
void hk_press(uint32_t aid, int button, int ev);
/// Remove a bridged accessory (freed later, once no request can still be using it).
void hk_remove(uint32_t aid);
/// Start / stop the HAP server. Both write NVS: call from a task whose stack is in internal RAM.
int hk_start(void);
int hk_stop(void);
/// Bump the configuration number (c#) so controllers fetch the accessory list again.
int hk_bump(void);
/// New value from the device (pushed to controllers when it differs).
void hk_set(uint32_t aid, float value);
/// Cover: target position too (0..100) and moving state (0 = going down, 1 = going up, 2 = stopped).
void hk_set_cover(uint32_t aid, int current, int target, int state);
/// false = the accessory answers "No Response" in Apple Home.
void hk_set_online(uint32_t aid, bool online);
int hk_paired(void);
int hk_conns(void);
/// Forget every pairing; the HomeKit core restarts the chip afterwards.
int hk_reset_pairings(void);
/// "X-HM://…" setup payload for the QR code (static buffer, valid until the next call).
const char *hk_setup_uri(const char *code, const char *setup_id);

#ifdef __cplusplus
}
#endif
