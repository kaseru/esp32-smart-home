//! Power / heat tuning that can be changed live from the web page (no reboot):
//! backlight level, Wi-Fi power save, and a cap on how many frames per second are drawn.

use std::sync::atomic::{AtomicU8, Ordering};

use esp_idf_svc::sys::*;

use crate::config::Config;
use crate::lcd;

static VIEW_FPS: AtomicU8 = AtomicU8::new(0);
static WIFI_PS: AtomicU8 = AtomicU8::new(1);

/// Max frames per second pushed to the screen (0 = no limit).
pub fn view_fps() -> u8 {
    VIEW_FPS.load(Ordering::Relaxed)
}

pub fn wifi_ps_label(v: u8) -> &'static str {
    match v {
        0 => "tắt (nhanh nhất, nóng nhất)",
        2 => "tối đa",
        _ => "nhẹ",
    }
}

/// Apply Wi-Fi power save (call again after the Wi-Fi driver has started).
pub fn apply_wifi_ps() {
    let ps = match WIFI_PS.load(Ordering::Relaxed) {
        0 => wifi_ps_type_t_WIFI_PS_NONE,
        2 => wifi_ps_type_t_WIFI_PS_MAX_MODEM,
        _ => wifi_ps_type_t_WIFI_PS_MIN_MODEM,
    };
    unsafe { esp_wifi_set_ps(ps) };
}

/// Apply all tunables from the config. `wifi_up` = the Wi-Fi driver is running.
pub fn apply(c: &Config, wifi_up: bool) {
    VIEW_FPS.store(c.view_fps, Ordering::Relaxed);
    WIFI_PS.store(c.wifi_ps.min(2), Ordering::Relaxed);
    lcd::backlight(c.bl_level.clamp(5, 100));
    if wifi_up {
        apply_wifi_ps();
    }
    log::info!(
        "tune: backlight {}%, wifi ps {}, view fps {}",
        c.bl_level,
        c.wifi_ps,
        c.view_fps
    );
}
