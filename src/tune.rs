//! Power / heat tuning that can be changed live from the web page (no reboot):
//! backlight level, Wi-Fi power save and transmit power, CPU clock, and a cap on how many frames
//! per second are drawn.

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use esp_idf_svc::sys::*;

use crate::config::Config;
use crate::{cam, lcd, net};

static VIEW_FPS: AtomicU8 = AtomicU8::new(0);
static WIFI_PS: AtomicU8 = AtomicU8::new(1);
/// Max Wi-Fi transmit power, dBm.
static WIFI_TXP: AtomicU8 = AtomicU8::new(20);
static SHOW_CAM: AtomicBool = AtomicBool::new(true);
static ECO: AtomicBool = AtomicBool::new(false);

/// Max frames per second pushed to the screen (0 = no limit).
pub fn view_fps() -> u8 {
    VIEW_FPS.load(Ordering::Relaxed)
}

/// Eco view mode: the camera task decodes key frames only.
pub fn eco() -> bool {
    ECO.load(Ordering::Relaxed)
}

pub fn wifi_ps_label(v: u8) -> &'static str {
    match v {
        0 => "tắt (nhanh nhất, nóng nhất)",
        2 => "tối đa",
        _ => "nhẹ",
    }
}

/// Transmit power steps offered on the web page (dBm); anything else falls back to full power.
fn txp_step(dbm: u8) -> u8 {
    match dbm {
        8 | 14 => dbm,
        _ => 20,
    }
}

/// Apply Wi-Fi power save and transmit power (call again after the Wi-Fi driver has started and
/// whenever the setup AP opens / closes).
pub fn apply_wifi() {
    let ps = match WIFI_PS.load(Ordering::Relaxed) {
        0 => wifi_ps_type_t_WIFI_PS_NONE,
        2 => wifi_ps_type_t_WIFI_PS_MAX_MODEM,
        _ => wifi_ps_type_t_WIFI_PS_MIN_MODEM,
    };
    // The setup AP always runs at full power so a phone can reach it from anywhere in the room.
    let dbm = if net::ap_active() { 20 } else { WIFI_TXP.load(Ordering::Relaxed) };
    unsafe {
        esp_wifi_set_ps(ps);
        // unit: 0.25 dBm. Fails with ESP_ERR_WIFI_NOT_STARTED before the driver runs - main calls
        // this again after net::start().
        let r = esp_wifi_set_max_tx_power((dbm * 4) as i8);
        if r != ESP_OK {
            log::debug!("esp_wifi_set_max_tx_power({dbm} dBm): {r}");
        }
    }
}

/// CPU clock: fixed 160 or 240 MHz, or 0 = automatic (240 MHz under load, 80 MHz while both cores
/// idle; the peripheral clock stays at 80 MHz, so SPI / backlight PWM / UART are unaffected).
/// Anything else -> 240. No light sleep.
fn apply_cpu(mhz: u16) {
    let (max, min) = match mhz {
        0 => (240, 80),
        160 => (160, 160),
        _ => (240, 240),
    };
    let pm = esp_pm_config_t { max_freq_mhz: max, min_freq_mhz: min, light_sleep_enable: false };
    let r = unsafe { esp_pm_configure(&pm as *const _ as *const core::ffi::c_void) };
    if r != ESP_OK {
        log::warn!("esp_pm_configure({min}-{max} MHz) failed: {r}");
    }
}

/// Apply all tunables from the config. `wifi_up` = the Wi-Fi driver is running.
pub fn apply(c: &Config, wifi_up: bool) {
    VIEW_FPS.store(c.view_fps, Ordering::Relaxed);
    ECO.store(c.view_mode == 1, Ordering::Relaxed);
    WIFI_PS.store(c.wifi_ps.min(2), Ordering::Relaxed);
    WIFI_TXP.store(txp_step(c.wifi_txp), Ordering::Relaxed);
    lcd::backlight(c.bl_level.clamp(5, 100));
    apply_cpu(c.cpu_mhz);
    // camera shown / hidden: the cam task re-reads the config when restarted
    if SHOW_CAM.swap(c.show_cam != 0, Ordering::Relaxed) != (c.show_cam != 0) {
        cam::restart();
    }
    if wifi_up {
        apply_wifi();
    }
    log::info!(
        "tune: cpu {} MHz (0 = auto), backlight {}%, wifi ps {}, tx {} dBm, view fps {}, camera {}",
        c.cpu_mhz,
        c.bl_level,
        c.wifi_ps,
        txp_step(c.wifi_txp),
        c.view_fps,
        if c.show_cam != 0 { "on" } else { "off" }
    );
}
