//! Power / heat tuning that can be changed live from the web page (no reboot):
//! backlight level, Wi-Fi power save and transmit power, CPU clock, view mode, and a cap on how
//! many frames per second are drawn.
//!
//! With "Tự động giảm nhiệt" on, a small governor lowers some of these while the chip is hot and
//! gives them back when it has cooled down. The user's settings are the ceiling: the governor
//! never raises anything above them and never writes to the saved configuration. The screen is
//! never switched off.

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Mutex;

use esp_idf_svc::sys::*;

use crate::config::Config;
use crate::{cam, lcd, net};

// ---- heat levels (chip temperature, °C). Lower them temporarily to test the governor on a desk.
/// Level 1 / 2 / 3 is entered at these temperatures...
const LEVEL_AT: [f32; 3] = [65.0, 72.0, 78.0];
/// ...after staying there this many seconds in a row,
const UP_SECS: u16 = 30;
/// and left after this many seconds in a row at least `HYST` below the same threshold.
const DOWN_SECS: u16 = 120;
const HYST: f32 = 5.0;
/// Transmit power is only lowered while the signal is at least this good,
const RSSI_OK: i32 = -65;
/// and given back when it gets this bad or the camera stream is lost;
const RSSI_BAD: i32 = -75;
/// then it stays at the user's value for this long, so a weak link cannot flap.
const TXP_HOLD_SECS: u16 = 600;

static VIEW_FPS: AtomicU8 = AtomicU8::new(0);
static WIFI_PS: AtomicU8 = AtomicU8::new(1);
/// Max Wi-Fi transmit power, dBm.
static WIFI_TXP: AtomicU8 = AtomicU8::new(20);
static WIFI_UP: AtomicBool = AtomicBool::new(false);
static SHOW_CAM: AtomicBool = AtomicBool::new(true);
static FLIP: AtomicBool = AtomicBool::new(false);
static SHOW_BAT: AtomicBool = AtomicBool::new(true);

/// Battery icon enabled in the settings.
pub fn show_bat() -> bool {
    SHOW_BAT.load(Ordering::Relaxed)
}
static ECO: AtomicBool = AtomicBool::new(false);
static LEVEL: AtomicU8 = AtomicU8::new(0);

/// The values actually in force (user settings, lowered by the heat governor when it is active).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Eff {
    pub bl: u8,
    pub view_fps: u8,
    /// Top CPU clock, 160 or 240.
    pub cpu_max: u16,
    /// Clock drops to 80 MHz while both cores idle.
    pub cpu_auto: bool,
    pub txp: u8,
    pub eco: bool,
}

struct Gov {
    user: Eff,
    auto: bool,
    level: u8,
    up_s: u16,
    down_s: u16,
    /// The link is good enough to lower the transmit power.
    txp_ok: bool,
    txp_hold: u16,
}

static GOV: Mutex<Gov> = Mutex::new(Gov {
    user: Eff { bl: 60, view_fps: 0, cpu_max: 240, cpu_auto: false, txp: 20, eco: false },
    auto: false,
    level: 0,
    up_s: 0,
    down_s: 0,
    txp_ok: false,
    txp_hold: 0,
});

/// Max frames per second pushed to the screen (0 = no limit).
pub fn view_fps() -> u8 {
    VIEW_FPS.load(Ordering::Relaxed)
}

/// Eco view mode: the camera task decodes key frames only.
pub fn eco() -> bool {
    ECO.load(Ordering::Relaxed)
}

/// Current heat level, 0 (normal) ..= 3.
pub fn level() -> u8 {
    LEVEL.load(Ordering::Relaxed)
}

/// (automatic heat control on, values in force).
pub fn in_force() -> (bool, Eff) {
    let g = GOV.lock().unwrap();
    (g.auto, effective(&g))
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

/// Lower of a frame cap and `cap` (0 = no limit).
fn cap_fps(v: u8, cap: u8) -> u8 {
    if v == 0 {
        cap
    } else {
        v.min(cap)
    }
}

fn effective(g: &Gov) -> Eff {
    let mut e = g.user;
    if g.level >= 1 {
        e.bl = e.bl.min(40);
        e.view_fps = cap_fps(e.view_fps, 8);
        if g.txp_ok {
            e.txp = e.txp.min(14);
        }
    }
    if g.level >= 2 {
        e.bl = e.bl.min(25);
        e.view_fps = cap_fps(e.view_fps, 5);
        e.cpu_max = 160;
        if g.txp_ok {
            e.txp = 8;
        }
    }
    if g.level >= 3 {
        e.bl = e.bl.min(15);
        e.eco = true;
    }
    e
}

/// Apply Wi-Fi power save and transmit power. Does nothing until the driver runs; called again
/// whenever the setup AP opens / closes.
pub fn apply_wifi() {
    if !WIFI_UP.load(Ordering::Relaxed) {
        return;
    }
    let ps = match WIFI_PS.load(Ordering::Relaxed) {
        0 => wifi_ps_type_t_WIFI_PS_NONE,
        2 => wifi_ps_type_t_WIFI_PS_MAX_MODEM,
        _ => wifi_ps_type_t_WIFI_PS_MIN_MODEM,
    };
    // The setup AP always runs at full power so a phone can reach it from anywhere in the room.
    let dbm = if net::ap_active() { 20 } else { WIFI_TXP.load(Ordering::Relaxed) };
    unsafe {
        esp_wifi_set_ps(ps);
        let r = esp_wifi_set_max_tx_power((dbm * 4) as i8); // unit: 0.25 dBm
        if r != ESP_OK {
            log::warn!("esp_wifi_set_max_tx_power({dbm} dBm) failed: {r}");
        }
    }
}

/// The Wi-Fi driver has started: Wi-Fi settings can be applied from now on.
pub fn wifi_started() {
    WIFI_UP.store(true, Ordering::Relaxed);
    apply_wifi();
}

/// CPU clock: top speed 160 or 240 MHz; `auto` = drop to 80 MHz while both cores idle (the
/// peripheral clock stays at 80 MHz, so SPI / backlight PWM / UART are unaffected). No light sleep.
fn apply_cpu(max: u16, auto: bool) {
    let max = if max == 160 { 160 } else { 240 };
    let min = if auto { 80 } else { max };
    let pm = esp_pm_config_t { max_freq_mhz: max, min_freq_mhz: min, light_sleep_enable: false };
    let r = unsafe { esp_pm_configure(&pm as *const _ as *const core::ffi::c_void) };
    if r != ESP_OK {
        log::warn!("esp_pm_configure({min}-{max} MHz) failed: {r}");
    }
}

/// Put `e` in force; with `prev`, only what changed is touched.
fn apply_eff(e: &Eff, prev: Option<&Eff>) {
    VIEW_FPS.store(e.view_fps, Ordering::Relaxed);
    ECO.store(e.eco, Ordering::Relaxed);
    if prev.map_or(true, |p| p.bl != e.bl) {
        lcd::backlight(e.bl);
    }
    if prev.map_or(true, |p| (p.cpu_max, p.cpu_auto) != (e.cpu_max, e.cpu_auto)) {
        apply_cpu(e.cpu_max, e.cpu_auto);
    }
    if prev.map_or(true, |p| p.txp != e.txp) {
        WIFI_TXP.store(e.txp, Ordering::Relaxed);
        apply_wifi();
    }
}

/// Apply all tunables from the config. `wifi_up` = the Wi-Fi driver is running.
pub fn apply(c: &Config, wifi_up: bool) {
    if wifi_up {
        WIFI_UP.store(true, Ordering::Relaxed);
    }
    WIFI_PS.store(c.wifi_ps.min(2), Ordering::Relaxed);
    let e = {
        let mut guard = GOV.lock().unwrap();
        let g = &mut *guard;
        g.user = Eff {
            bl: c.bl_level.clamp(5, 100),
            view_fps: c.view_fps,
            cpu_max: if c.cpu_mhz == 160 { 160 } else { 240 },
            cpu_auto: c.cpu_mhz == 0,
            txp: txp_step(c.wifi_txp),
            eco: c.view_mode == 1,
        };
        g.auto = c.heat_auto != 0;
        if !g.auto {
            (g.level, g.up_s, g.down_s, g.txp_ok, g.txp_hold) = (0, 0, 0, false, 0);
            LEVEL.store(0, Ordering::Relaxed);
        }
        let e = effective(g);
        apply_eff(&e, None); // also re-applies Wi-Fi power save
        e
    };
    if FLIP.swap(c.lcd_flip != 0, Ordering::Relaxed) != (c.lcd_flip != 0) {
        crate::lcd::with(|s| s.set_flip(c.lcd_flip != 0));
    }
    SHOW_BAT.store(c.show_bat != 0, Ordering::Relaxed);
    // camera shown / hidden: the cam task re-reads the config when restarted
    if SHOW_CAM.swap(c.show_cam != 0, Ordering::Relaxed) != (c.show_cam != 0) {
        cam::restart();
    }
    log::info!(
        "tune: cpu {} MHz (0 = auto), backlight {}%, wifi ps {}, tx {} dBm, view fps {}, eco {}, camera {}, heat auto {} (level {}, in force {:?})",
        c.cpu_mhz,
        c.bl_level,
        c.wifi_ps,
        txp_step(c.wifi_txp),
        c.view_fps,
        c.view_mode == 1,
        if c.show_cam != 0 { "on" } else { "off" },
        c.heat_auto != 0,
        level(),
        e
    );
}

/// Heat governor step, driven by the system monitor's once-a-second temperature sample
/// (NaN = no sensor reading -> level 0).
pub fn on_temp(temp: f32) {
    let mut guard = GOV.lock().unwrap();
    let g = &mut *guard;
    if !g.auto {
        return;
    }
    let before = effective(g);
    let lvl = g.level as usize;
    if temp.is_nan() {
        (g.level, g.up_s, g.down_s) = (0, 0, 0);
    } else {
        g.up_s = if lvl < LEVEL_AT.len() && temp >= LEVEL_AT[lvl] { g.up_s + 1 } else { 0 };
        g.down_s = if lvl > 0 && temp < LEVEL_AT[lvl - 1] - HYST { g.down_s + 1 } else { 0 };
        if g.up_s >= UP_SECS {
            g.level += 1;
        } else if g.down_s >= DOWN_SECS {
            g.level -= 1;
        }
    }
    if g.level as usize != lvl {
        (g.up_s, g.down_s) = (0, 0);
        LEVEL.store(g.level, Ordering::Relaxed);
        log::warn!("heat: {temp:.1}°C, level {lvl} -> {}", g.level);
    }

    // May the transmit power be lowered? Only on a good link; a bad link or a lost stream gives
    // it back and keeps it there for a while.
    if g.level == 0 {
        (g.txp_ok, g.txp_hold) = (false, 0);
    } else {
        g.txp_hold = g.txp_hold.saturating_sub(1);
        let rssi = net::rssi(); // 0 = not connected
        let bad = rssi == 0 || rssi <= RSSI_BAD || cam::state() == cam::CamState::Error;
        if g.txp_ok && bad {
            (g.txp_ok, g.txp_hold) = (false, TXP_HOLD_SECS);
        } else if !g.txp_ok && g.txp_hold == 0 && !bad && rssi >= RSSI_OK {
            g.txp_ok = true;
        }
    }

    let after = effective(g);
    if after != before {
        apply_eff(&after, Some(&before));
        log::info!("heat: in force {after:?}");
    }
}
