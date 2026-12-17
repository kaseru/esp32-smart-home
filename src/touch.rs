//! XPT2046 resistive touch, bit-banged on its own pins (board.rs). It cannot share the panel's
//! SPI bus: that bus is held for good by lcd.rs, and the ILI9488 never releases its SDO line.
//!
//! Raw readings are mapped to screen pixels with an affine fit of 4 corner touches (least
//! squares, so swapped / mirrored axes need no settings), saved in NVS "app"/"touch_cal".
//! Gestures: tap, long press (800 ms), horizontal swipe (80 px); holding 10 s opens the
//! calibration screen again.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use esp_idf_svc::sys::*;
use serde_json::{json, Value};

use crate::{board, config, gfx, ui};

#[derive(Clone, Copy, Debug)]
pub enum TouchEv {
    /// Finger down at (x, y) (screen pixels).
    Down(i32, i32),
    /// Finger lifted.
    Up,
    Tap(i32, i32),
    Long(i32, i32),
    /// Horizontal swipe: +1 = right to left (next), -1 = left to right (previous).
    Swipe(i32),
}

/// sx = m0 rx + m1 ry + m2, sy = m3 rx + m4 ry + m5, made at screen rotation `rot`.
#[derive(Clone, Copy, Debug)]
struct Cal {
    m: [f32; 6],
    rot: u8,
}

static CAL: Mutex<Option<Cal>> = Mutex::new(None);
static CALIBRATING: AtomicBool = AtomicBool::new(false);
static CAL_REQ: AtomicBool = AtomicBool::new(false);
/// Set when the calibration screen closes: the main loop redraws everything.
static REDRAW: AtomicBool = AtomicBool::new(false);
/// Last touch: (raw x, raw y, screen x, screen y).
static LAST: Mutex<Option<(u16, u16, i32, i32)>> = Mutex::new(None);

/// Pressure (z) below this = not touched (TFT_eSPI uses 350).
const Z_MIN: i32 = 350;
const LONG: Duration = Duration::from_millis(800);
const RECAL_HOLD: Duration = Duration::from_secs(10);
const SWIPE_PX: i32 = 80;
/// Moving more than this cancels a tap / long press.
const TAP_SLOP: i32 = 25;
/// Calibration check: the centre touch may land this far from the cross.
const CAL_MAX_ERR: f32 = 10.0;
/// Calibration gives up when nobody touches for this long.
const CAL_WAIT: Duration = Duration::from_secs(60);

/// The touch calibration screen is up (nothing else may draw).
pub fn calibrating() -> bool {
    CALIBRATING.load(Ordering::Relaxed)
}

/// Open the calibration screen. False = no touch fitted.
pub fn request_cal() -> bool {
    if !board::hw().has_touch() {
        return false;
    }
    CAL_REQ.store(true, Ordering::Relaxed);
    true
}

/// The calibration screen just closed (taken once).
pub fn take_redraw() -> bool {
    REDRAW.swap(false, Ordering::Relaxed)
}

pub fn status_json() -> Value {
    let last = LAST.lock().ok().and_then(|l| *l);
    json!({
        "on": board::hw().has_touch(),
        "cal": CAL.lock().map(|c| c.is_some()).unwrap_or(false),
        "calibrating": calibrating(),
        "last": last.map(|(rx, ry, x, y)| json!({ "raw": [rx, ry], "x": x, "y": y })),
    })
}

// ---------------------------------------------------------------- XPT2046

struct Pins {
    clk: i32,
    cs: i32,
    din: i32,
    dout: i32,
    irq: i32,
}

impl Pins {
    fn set(&self, pin: i32, v: bool) {
        unsafe { gpio_set_level(pin, v as u32) };
    }

    fn clock(&self) {
        self.set(self.clk, true);
        unsafe { esp_rom_delay_us(1) };
        self.set(self.clk, false);
        unsafe { esp_rom_delay_us(1) };
    }

    /// Command byte, one busy clock, then the 12-bit result (CS must be low).
    fn read12(&self, cmd: u8) -> i32 {
        for i in (0..8).rev() {
            self.set(self.din, cmd >> i & 1 != 0);
            self.clock();
        }
        self.set(self.din, false);
        self.clock(); // busy
        let mut v = 0;
        for _ in 0..12 {
            self.clock();
            v = v << 1 | unsafe { gpio_get_level(self.dout) };
        }
        v
    }

    /// Raw (x, y) when pressed firmly enough: median of 5 readings per axis.
    fn sample(&self) -> Option<(u16, u16)> {
        if self.irq >= 0 && unsafe { gpio_get_level(self.irq) } != 0 {
            return None; // pen interrupt high = not touched
        }
        self.set(self.cs, false);
        let z = |p: &Pins| 4095 + p.read12(0xB0) - p.read12(0xC0);
        let mut res = None;
        if z(self) >= Z_MIN {
            let mut xs = [0i32; 5];
            let mut ys = [0i32; 5];
            for i in 0..5 {
                xs[i] = self.read12(0xD0);
                ys[i] = self.read12(0x90);
            }
            // still pressed after the readings: a finger lifting gives wild values
            if z(self) >= Z_MIN {
                xs.sort_unstable();
                ys.sort_unstable();
                res = Some((xs[2] as u16, ys[2] as u16));
            }
        }
        self.read12(0x90); // leave with the pen interrupt enabled (PD = 00)
        self.set(self.cs, true);
        res
    }
}

// ---------------------------------------------------------------- calibration

fn load_cal() -> Option<Cal> {
    let j: Value = serde_json::from_str(&config::load_str("touch_cal")?).ok()?;
    let m: Vec<f32> = j.get("m")?.as_array()?.iter().filter_map(|v| v.as_f64()).map(|v| v as f32).collect();
    let m: [f32; 6] = m.try_into().ok()?;
    Some(Cal { m, rot: j.get("rot").and_then(|v| v.as_u64()).unwrap_or(0) as u8 })
}

fn save_cal(c: &Cal) -> bool {
    config::save_str("touch_cal", &json!({ "m": c.m, "rot": c.rot }).to_string())
}

fn rot() -> u8 {
    config::get().lcd_rot.min(3)
}

/// Raw reading -> screen pixel.
fn map(c: &Cal, rx: u16, ry: u16) -> (i32, i32) {
    let (rx, ry) = (rx as f32, ry as f32);
    let (w, h) = (board::w(), board::h());
    let mut x = (c.m[0] * rx + c.m[1] * ry + c.m[2]).round() as i32;
    let mut y = (c.m[3] * rx + c.m[4] * ry + c.m[5]).round() as i32;
    // the screen was turned 180° since the calibration
    if (rot() & 2) != (c.rot & 2) {
        (x, y) = (w - 1 - x, h - 1 - y);
    }
    (x.clamp(0, w - 1), y.clamp(0, h - 1))
}

/// Least-squares fit of v = a rx + b ry + c over the points.
fn fit(pts: &[(f64, f64, f64)]) -> Option<[f64; 3]> {
    // normal equations: [Σxx Σxy Σx; Σxy Σyy Σy; Σx Σy n] p = [Σxv; Σyv; Σv]
    let mut a = [[0f64; 3]; 3];
    let mut b = [0f64; 3];
    for &(x, y, v) in pts {
        let r = [x, y, 1.0];
        for i in 0..3 {
            for j in 0..3 {
                a[i][j] += r[i] * r[j];
            }
            b[i] += r[i] * v;
        }
    }
    let det = |m: &[[f64; 3]; 3]| {
        m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
            + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
    };
    let d = det(&a);
    if d.abs() < 1e-9 {
        return None;
    }
    let mut p = [0f64; 3];
    for (k, pk) in p.iter_mut().enumerate() {
        let mut m = a;
        for i in 0..3 {
            m[i][k] = b[i];
        }
        *pk = det(&m) / d;
    }
    Some(p)
}

/// Wait for one firm touch and its release; median raw reading. None = nobody touched in time.
fn wait_touch(p: &Pins) -> Option<(u16, u16)> {
    let t0 = Instant::now();
    // a finger still down from the previous step must lift first
    while p.sample().is_some() {
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut got: Vec<(u16, u16)> = Vec::new();
    let mut misses = 0;
    loop {
        if t0.elapsed() > CAL_WAIT {
            return None;
        }
        match p.sample() {
            Some(s) => {
                got.push(s);
                misses = 0;
            }
            None if !got.is_empty() => {
                misses += 1;
                if misses >= 3 {
                    break;
                }
            }
            None => {}
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    if got.len() < 3 {
        return wait_touch(p); // a brush, not a touch
    }
    // drop the first / last readings (finger landing / lifting), median of the rest
    let n = got.len();
    let mid = &got[n / 4..n - n / 4];
    let mut xs: Vec<u16> = mid.iter().map(|s| s.0).collect();
    let mut ys: Vec<u16> = mid.iter().map(|s| s.1).collect();
    xs.sort_unstable();
    ys.sort_unstable();
    Some((xs[xs.len() / 2], ys[ys.len() / 2]))
}

/// Run the calibration screen until it succeeds, or nobody touches for CAL_WAIT.
fn calibrate(p: &Pins) {
    CALIBRATING.store(true, Ordering::Relaxed);
    std::thread::sleep(Duration::from_millis(100)); // let a frame being drawn finish
    let (w, h) = (board::w(), board::h());
    let mg = w / 16;
    let corners = [(mg, mg), (w - 1 - mg, mg), (w - 1 - mg, h - 1 - mg), (mg, h - 1 - mg)];
    let title = "Hiệu chỉnh cảm ứng";
    let mut hint = String::from("Chạm chính xác vào tâm dấu +");
    let mut col = gfx::MUTED;
    'again: loop {
        let mut raw = Vec::new();
        for (i, &(x, y)) in corners.iter().enumerate() {
            ui::draw_cal(x, y, title, &format!("{hint} ({}/5)", i + 1), col);
            let Some(r) = wait_touch(p) else { break 'again };
            raw.push((r, (x, y)));
        }
        let xs: Vec<_> = raw.iter().map(|((rx, ry), (sx, _))| (*rx as f64, *ry as f64, *sx as f64)).collect();
        let ys: Vec<_> = raw.iter().map(|((rx, ry), (_, sy))| (*rx as f64, *ry as f64, *sy as f64)).collect();
        let (Some(a), Some(b)) = (fit(&xs), fit(&ys)) else {
            hint = "Chưa đọc được, làm lại".into();
            col = gfx::RED;
            continue;
        };
        let cal = Cal { m: [a[0] as f32, a[1] as f32, a[2] as f32, b[0] as f32, b[1] as f32, b[2] as f32], rot: rot() };
        let (cx, cy) = (w / 2, h / 2);
        ui::draw_cal(cx, cy, title, "Chạm vào dấu + để kiểm tra (5/5)", gfx::MUTED);
        let Some((rx, ry)) = wait_touch(p) else { break 'again };
        let (x, y) = map(&cal, rx, ry);
        let err = (((x - cx).pow(2) + (y - cy).pow(2)) as f32).sqrt();
        log::warn!("touch: calibration {:?}, check error {err:.1} px", cal.m);
        if err > CAL_MAX_ERR {
            hint = format!("Lệch {err:.0} điểm ảnh, làm lại");
            col = gfx::AMBER;
            continue;
        }
        let saved = save_cal(&cal);
        *CAL.lock().unwrap() = Some(cal);
        ui::draw_cal(-1, -1, "Xong", if saved { "Đã lưu hiệu chỉnh cảm ứng" } else { "Lỗi lưu NVS" }, if saved { gfx::GREEN } else { gfx::RED });
        std::thread::sleep(Duration::from_millis(1200));
        break;
    }
    CALIBRATING.store(false, Ordering::Relaxed);
    REDRAW.store(true, Ordering::Relaxed);
}

// ---------------------------------------------------------------- task

fn task(p: Pins, tx: SyncSender<TouchEv>) {
    let post = |ev| {
        let _ = tx.try_send(ev);
    };
    if CAL.lock().unwrap().is_none() {
        std::thread::sleep(Duration::from_millis(1500)); // after the boot splash
        CAL_REQ.store(true, Ordering::Relaxed);
    }
    // touch in progress: (start point, last point, since, long sent)
    let mut cur: Option<((i32, i32), (i32, i32), Instant, bool)> = None;
    let (mut hits, mut misses) = (0, 0);
    loop {
        if CAL_REQ.swap(false, Ordering::Relaxed) {
            calibrate(&p);
            cur = None;
            continue;
        }
        let s = p.sample();
        let cal = *CAL.lock().unwrap();
        match s {
            Some((rx, ry)) => {
                misses = 0;
                hits += 1;
                let pt = cal.map(|c| map(&c, rx, ry));
                if let Ok(mut l) = LAST.lock() {
                    let (x, y) = pt.unwrap_or((-1, -1));
                    *l = Some((rx, ry, x, y));
                }
                match (&mut cur, pt) {
                    (None, Some(pt)) if hits >= 2 => {
                        cur = Some((pt, pt, Instant::now(), false));
                        post(TouchEv::Down(pt.0, pt.1));
                    }
                    (Some((start, last, since, long)), Some(pt)) => {
                        *last = pt;
                        let moved = (pt.0 - start.0).abs().max((pt.1 - start.1).abs());
                        if !*long && moved < TAP_SLOP && since.elapsed() >= LONG {
                            *long = true;
                            post(TouchEv::Long(start.0, start.1));
                        }
                        if since.elapsed() >= RECAL_HOLD && moved < TAP_SLOP {
                            post(TouchEv::Up);
                            CAL_REQ.store(true, Ordering::Relaxed);
                        }
                    }
                    (None, None) if hits >= 2 => {
                        // not calibrated: only "hold 10 s" works
                        cur = Some(((0, 0), (0, 0), Instant::now(), true));
                    }
                    (Some((_, _, since, _)), None) => {
                        if since.elapsed() >= RECAL_HOLD {
                            CAL_REQ.store(true, Ordering::Relaxed);
                        }
                    }
                    _ => {}
                }
            }
            None => {
                hits = 0;
                misses += 1;
                if misses >= 3 {
                    if let Some((start, last, _, long)) = cur.take() {
                        if cal.is_some() {
                            post(TouchEv::Up);
                            let (dx, dy) = (last.0 - start.0, last.1 - start.1);
                            if dx.abs() >= SWIPE_PX && dx.abs() > 2 * dy.abs() {
                                post(TouchEv::Swipe(if dx < 0 { 1 } else { -1 }));
                            } else if !long && dx.abs().max(dy.abs()) < TAP_SLOP {
                                post(TouchEv::Tap(start.0, start.1));
                            }
                        }
                    }
                }
            }
        }
        std::thread::sleep(Duration::from_millis(if cur.is_some() { 15 } else { 25 }));
    }
}

/// Start reading the touch panel when the board has one; events come on the channel.
pub fn start() -> Option<Receiver<TouchEv>> {
    let hw = board::hw();
    if !hw.has_touch() {
        return None;
    }
    let p = Pins { clk: hw.t_clk, cs: hw.t_cs, din: hw.t_din, dout: hw.t_do, irq: hw.t_irq };
    unsafe {
        let outs = gpio_config_t {
            pin_bit_mask: (1u64 << p.clk) | (1u64 << p.cs) | (1u64 << p.din),
            mode: gpio_mode_t_GPIO_MODE_OUTPUT,
            ..Default::default()
        };
        gpio_config(&outs);
        let mut ins = 1u64 << p.dout;
        if p.irq >= 0 {
            ins |= 1u64 << p.irq;
        }
        let inp = gpio_config_t {
            pin_bit_mask: ins,
            mode: gpio_mode_t_GPIO_MODE_INPUT,
            pull_up_en: gpio_pullup_t_GPIO_PULLUP_ENABLE,
            ..Default::default()
        };
        gpio_config(&inp);
        gpio_set_level(p.cs, 1);
        gpio_set_level(p.clk, 0);
    }
    *CAL.lock().unwrap() = load_cal();
    let (tx, rx) = sync_channel(16);
    // saves the calibration to NVS -> stack in internal RAM
    crate::spawn(c"touch", 6144, 5, None, move || task(p, tx));
    Some(rx)
}
