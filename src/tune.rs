//! Power / heat tuning that can be changed live from the web page (no reboot):
//! backlight level, Wi-Fi power save and transmit power, CPU clock, view mode, and a cap on how
//! many frames per second are drawn.
//!
//! With "Tự động giảm nhiệt" on, a small governor lowers some of these while the chip is hot and
//! gives them back when it has cooled down. The user's settings are the ceiling: the governor
//! never raises anything above them and never writes to the saved configuration.
//!
//! Automatic brightness (`bl_auto`): the backlight glides down to `bl_low` after `bl_secs` seconds
//! without a touch and back up to `bl_level` on the next one. The screen stays live and readable, so
//! that touch also does its job (unlike a touch that ends a screen rest). With `bl_cam` (P4 board with a
//! camera) motion in front of the panel lifts it to `bl_near` in between, and postpones / ends a screen
//! rest; a night rest too unless `night_eye` is off.
//!
//! Screen rest (`idle_min`, off by default): after that many minutes without a touch or a button
//! press the backlight drops to `idle_bl` (0 = off) and the camera only decodes key frames
//! without drawing them. Like the governor it is only an upper limit on what is in force.
//!
//! Night rest (`night_from`..`night_to`, local hours): inside that window the screen goes fully
//! dark (backlight off, panel asleep) after `NIGHT_AWAKE_MS` without use, whatever `idle_min`
//! says; a touch, a button or a toast (doorbell...) wakes it, and it comes back by itself when
//! the window ends. With `night_eye` (and `bl_cam`) motion wakes it too and counts as use. A dark rest also puts the panel to sleep so the glass is not driven: a
//! frozen picture held for hours is what leaves image retention on these IPS panels.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering};
use std::sync::Mutex;

use esp_idf_svc::sys::*;

use crate::config::Config;
use crate::{cam, lcd, net, presence};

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
static ROT: AtomicU8 = AtomicU8::new(0);
static SHOW_BAT: AtomicBool = AtomicBool::new(true);

/// Battery icon enabled in the settings.
pub fn show_bat() -> bool {
    SHOW_BAT.load(Ordering::Relaxed)
}
static ECO: AtomicBool = AtomicBool::new(false);
static LEVEL: AtomicU8 = AtomicU8::new(0);

/// Automatic brightness: on, % when nobody touches the screen, after this many seconds.
static BL_AUTO: AtomicBool = AtomicBool::new(false);
static BL_LOW: AtomicU8 = AtomicU8::new(25);
static BL_SECS: AtomicU8 = AtomicU8::new(30);
/// At the low level now.
static DIM: AtomicBool = AtomicBool::new(false);
/// Someone moves in front of the camera: `BL_NEAR` instead of `BL_LOW`.
static NEAR: AtomicBool = AtomicBool::new(false);
static BL_NEAR: AtomicU8 = AtomicU8::new(50);
/// Length of the backlight's glide up / down, ms.
const FADE_UP_MS: u32 = 200;
const FADE_NEAR_MS: u32 = 600;
const FADE_DOWN_MS: u32 = 1200;

/// Screen rest: minutes without use before resting (0 = never), backlight % while resting.
static IDLE_MIN: AtomicU8 = AtomicU8::new(0);
static IDLE_BL: AtomicU8 = AtomicU8::new(10);
/// The screen is resting now.
static ASLEEP: AtomicBool = AtomicBool::new(false);
/// Last touch / button press / toast (cam::now_ms).
static LAST_USE: AtomicU32 = AtomicU32::new(0);
/// Night window in local hours, [from, to); from == to = no night rest.
static NIGHT_FROM: AtomicU8 = AtomicU8::new(0);
static NIGHT_TO: AtomicU8 = AtomicU8::new(0);
/// Motion in front of the camera ends a night rest too (`night_eye`).
static NIGHT_EYE: AtomicBool = AtomicBool::new(true);
/// The current rest is a night rest (screen fully dark).
static NIGHT: AtomicBool = AtomicBool::new(false);
/// At night the screen stays on this long after the last use.
const NIGHT_AWAKE_MS: u32 = 2 * 60_000;
/// The panel is asleep (sleep in sent).
static PANEL_OFF: AtomicBool = AtomicBool::new(false);
/// Why the screen last woke up ("" = not yet).
static WAKE_WHY: Mutex<&'static str> = Mutex::new("");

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
    if DIM.load(Ordering::Relaxed) {
        let low = BL_LOW.load(Ordering::Relaxed);
        e.bl = e.bl.min(if NEAR.load(Ordering::Relaxed) { BL_NEAR.load(Ordering::Relaxed).max(low) } else { low });
    }
    if ASLEEP.load(Ordering::Relaxed) {
        e.bl = if NIGHT.load(Ordering::Relaxed) { 0 } else { e.bl.min(IDLE_BL.load(Ordering::Relaxed)) };
        e.eco = true;
    }
    e
}

/// Backlight % while resting: 0 (off) or 5..=30.
fn idle_bl_step(v: u8) -> u8 {
    if v == 0 {
        0
    } else {
        v.clamp(5, 30)
    }
}

/// The screen is resting (dimmed / dark, video not drawn).
pub fn asleep() -> bool {
    ASLEEP.load(Ordering::Relaxed)
}

/// Automatic brightness is at its low level.
pub fn dimmed() -> bool {
    DIM.load(Ordering::Relaxed)
}

/// Resting fully dark for the night and motion must not wake it: the camera can stop.
#[cfg_attr(not(esp32p4), allow(dead_code))]
pub fn night_blind() -> bool {
    asleep() && NIGHT.load(Ordering::Relaxed) && !NIGHT_EYE.load(Ordering::Relaxed)
}

/// (resting now, why it last woke up) for the web page.
pub fn rest_state() -> (bool, &'static str) {
    (asleep(), *WAKE_WHY.lock().unwrap())
}

/// Rest / wake the screen; false when it already was in that state.
fn set_asleep(v: bool) -> bool {
    set_flag(&ASLEEP, v)
}

/// Change a flag `effective` looks at and put the result in force; false = no change.
fn set_flag(flag: &AtomicBool, v: bool) -> bool {
    let g = GOV.lock().unwrap();
    let before = effective(&g);
    if flag.swap(v, Ordering::Relaxed) == v {
        return false;
    }
    let after = effective(&g);
    apply_eff(&after, Some(&before));
    true
}

/// Someone used the panel (`why`: "chạm", "nút") or something must be seen ("thông báo"):
/// restart the rest timer and wake the screen. True = it was resting, so the caller drops
/// that touch / press (it only wakes the screen).
pub fn wake(why: &'static str) -> bool {
    LAST_USE.store(cam::now_ms(), Ordering::Relaxed);
    set_flag(&DIM, false);
    if !set_asleep(false) {
        return false;
    }
    NIGHT.store(false, Ordering::Relaxed);
    *WAKE_WHY.lock().unwrap() = why;
    log::info!("screen: awake ({why})");
    true
}

/// Local hour (Vietnam time) once SNTP has set the clock.
fn local_hour() -> Option<u8> {
    let t = unsafe { time(core::ptr::null_mut()) } as i64;
    (t >= 1_700_000_000).then(|| ((t + 7 * 3600) % 86400 / 3600) as u8)
}

/// Inside the night window now (false while the clock is unknown).
pub fn night_now() -> bool {
    let (from, to) = (NIGHT_FROM.load(Ordering::Relaxed), NIGHT_TO.load(Ordering::Relaxed));
    match local_hour() {
        Some(h) if from != to => {
            if from < to {
                (from..to).contains(&h)
            } else {
                h >= from || h < to
            }
        }
        _ => false,
    }
}

/// Main loop (every ~50 ms): rest the screen once it has not been used for `idle_min` minutes,
/// or for `NIGHT_AWAKE_MS` inside the night window; wake it when the night ends; put the panel
/// to sleep while the rest is dark. Runs on the main thread, which never holds the screen here.
pub fn idle_tick() {
    let night = night_now();
    if asleep() && NIGHT.load(Ordering::Relaxed) && !night {
        wake("hết giờ nghỉ đêm");
    }
    if asleep() && night && !NIGHT.swap(true, Ordering::Relaxed) {
        // resting dimmed when the night starts: go fully dark
        let g = GOV.lock().unwrap();
        apply_eff(&effective(&g), None);
    }
    // someone in front of the camera (presence.rs)
    let seen = presence::seen_ago();
    let near_ms = BL_SECS.load(Ordering::Relaxed) as u32 * 1000;
    let near = seen.is_some_and(|ms| ms < near_ms);
    let night_eye = NIGHT_EYE.load(Ordering::Relaxed);
    set_flag(&NEAR, near);
    if near && asleep() && (night_eye || !NIGHT.load(Ordering::Relaxed)) && set_asleep(false) {
        NIGHT.store(false, Ordering::Relaxed);
        *WAKE_WHY.lock().unwrap() = "có người";
        log::info!("screen: awake (có người)");
    }
    if !asleep() && !web_busy() {
        let idle = cam::now_ms().wrapping_sub(LAST_USE.load(Ordering::Relaxed));
        let min = IDLE_MIN.load(Ordering::Relaxed) as u32;
        if BL_AUTO.load(Ordering::Relaxed) && !dimmed() && idle >= BL_SECS.load(Ordering::Relaxed) as u32 * 1000 {
            set_flag(&DIM, true);
        }
        // not before `near` is over, or the same motion would wake it again at once
        let (used, stay) = match seen {
            Some(ms) if night_eye => (idle.min(ms), NIGHT_AWAKE_MS.max(near_ms)),
            _ => (idle, NIGHT_AWAKE_MS),
        };
        if night && used >= stay {
            NIGHT.store(true, Ordering::Relaxed);
            if set_asleep(true) {
                log::info!("screen: night rest");
            }
        } else if min != 0 && idle.min(seen.unwrap_or(u32::MAX)) >= min * 60_000 && set_asleep(true) {
            log::info!("screen: resting after {min} min without use");
        }
    }
    let dark = asleep() && (NIGHT.load(Ordering::Relaxed) || IDLE_BL.load(Ordering::Relaxed) == 0);
    if PANEL_OFF.swap(dark, Ordering::Relaxed) != dark {
        lcd::with(|s| s.set_panel_off(dark));
        log::info!("screen: panel {}", if dark { "asleep" } else { "awake" });
    }
}

/// Firmware update or touch calibration on screen: never rest then.
fn web_busy() -> bool {
    crate::web::ota_progress() >= 0 || crate::touch::calibrating()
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
/// P4 (v3 chips, CPU PLL at 400 MHz) only runs 400 / 200 / 100 MHz from that PLL: the "240" setting is
/// 400 there, "160" is 200, and `auto` drops to 100. Settings and the web page keep the S3 numbers.
fn apply_cpu(max: u16, auto: bool) {
    #[cfg(not(esp32p4))]
    let (max, min) = {
        let max = if max == 160 { 160 } else { 240 };
        (max, if auto { 80 } else { max })
    };
    #[cfg(esp32p4)]
    let (max, min) = {
        let max = if max == 160 { 200 } else { 400 };
        (max, if auto { 100 } else { max })
    };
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
        presence::hold();
        match prev {
            // the panel goes to sleep right after: no glide to black
            Some(p) if e.bl > 0 => {
                let ms = match e.bl > p.bl {
                    false => FADE_DOWN_MS,
                    true if DIM.load(Ordering::Relaxed) => FADE_NEAR_MS,
                    true => FADE_UP_MS,
                };
                lcd::backlight_fade(e.bl, ms)
            },
            _ => lcd::backlight(e.bl),
        }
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
    IDLE_MIN.store(c.idle_min, Ordering::Relaxed);
    IDLE_BL.store(idle_bl_step(c.idle_bl), Ordering::Relaxed);
    NIGHT_FROM.store(c.night_from.min(23), Ordering::Relaxed);
    NIGHT_TO.store(c.night_to.min(23), Ordering::Relaxed);
    NIGHT_EYE.store(c.night_eye != 0, Ordering::Relaxed);
    BL_AUTO.store(c.bl_auto != 0, Ordering::Relaxed);
    BL_LOW.store(c.bl_low.clamp(5, 100), Ordering::Relaxed);
    BL_SECS.store(c.bl_secs.clamp(5, 240), Ordering::Relaxed);
    BL_NEAR.store(c.bl_near.clamp(5, 100), Ordering::Relaxed);
    presence::apply(c.bl_auto != 0 && c.bl_cam != 0, c.bl_cam == 2, c.cam_sens);
    DIM.store(false, Ordering::Relaxed);
    LAST_USE.store(cam::now_ms(), Ordering::Relaxed); // new settings: count from now
    if c.idle_min == 0 {
        ASLEEP.store(false, Ordering::Relaxed);
        NIGHT.store(false, Ordering::Relaxed);
    }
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
    let rot = c.lcd_rot.min(3);
    if ROT.swap(rot, Ordering::Relaxed) != rot {
        crate::lcd::with(|s| s.set_rotation(rot));
    }
    SHOW_BAT.store(c.show_bat != 0, Ordering::Relaxed);
    // camera shown / hidden: the cam task re-reads the config when restarted
    if SHOW_CAM.swap(c.show_cam != 0, Ordering::Relaxed) != (c.show_cam != 0) {
        cam::restart();
    }
    log::info!(
        "tune: cpu {} MHz (0 = auto), backlight {}% (auto {}: {}% after {} s), wifi ps {}, tx {} dBm, view fps {}, eco {}, camera {}, heat auto {} (level {}, in force {:?}), rest after {} min at {}%, night {}-{}h (motion wakes: {})",
        c.cpu_mhz,
        c.bl_level,
        c.bl_auto != 0,
        c.bl_low,
        c.bl_secs,
        c.wifi_ps,
        txp_step(c.wifi_txp),
        c.view_fps,
        c.view_mode == 1,
        if c.show_cam != 0 { "on" } else { "off" },
        c.heat_auto != 0,
        level(),
        e,
        c.idle_min,
        idle_bl_step(c.idle_bl),
        c.night_from,
        c.night_to,
        c.night_eye != 0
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
