//! Power / heat tuning that can be changed live from the web page (no reboot):
//! backlight level, Wi-Fi power save, and a cap on how many frames per second are drawn.

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use esp_idf_svc::sys::*;

use crate::config::Config;
use crate::{cam, lcd};

static VIEW_FPS: AtomicU8 = AtomicU8::new(0);
static WIFI_PS: AtomicU8 = AtomicU8::new(1);
static SHOW_CAM: AtomicBool = AtomicBool::new(true);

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

/// CPU clock: 160 or 240 MHz (anything else -> 240). Fixed min = max, no light sleep.
fn apply_cpu(mhz: u16) {
    let mhz = if mhz == 160 { 160 } else { 240 };
    let pm = esp_pm_config_t { max_freq_mhz: mhz, min_freq_mhz: mhz, light_sleep_enable: false };
    let r = unsafe { esp_pm_configure(&pm as *const _ as *const core::ffi::c_void) };
    if r != ESP_OK {
        log::warn!("esp_pm_configure({mhz} MHz) failed: {r}");
    }
}

/// Apply all tunables from the config. `wifi_up` = the Wi-Fi driver is running.
pub fn apply(c: &Config, wifi_up: bool) {
    VIEW_FPS.store(c.view_fps, Ordering::Relaxed);
    WIFI_PS.store(c.wifi_ps.min(2), Ordering::Relaxed);
    lcd::backlight(c.bl_level.clamp(5, 100));
    apply_cpu(c.cpu_mhz);
    // camera shown / hidden: the cam task re-reads the config when restarted
    if SHOW_CAM.swap(c.show_cam != 0, Ordering::Relaxed) != (c.show_cam != 0) {
        cam::restart();
    }
    if wifi_up {
        apply_wifi_ps();
    }
    log::info!(
        "tune: cpu {} MHz, backlight {}%, wifi ps {}, view fps {}, camera {}",
        c.cpu_mhz,
        c.bl_level,
        c.wifi_ps,
        c.view_fps,
        if c.show_cam != 0 { "on" } else { "off" }
    );
}
