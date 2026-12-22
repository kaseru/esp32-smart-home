//! XPT2046 resistive touch, bit-banged on its own pins (board.rs). It cannot share the panel's
//! SPI bus: that bus is held for good by lcd.rs, and the ILI9488 never releases its SDO line.
//!
//! Raw readings are mapped to screen pixels with an affine fit of 4 corner touches (least
//! squares, so swapped / mirrored axes need no settings), saved in NVS "app"/"touch_cal".
//! Gestures: tap, long press (800 ms), horizontal swipe (80 px); holding 10 s opens the
//! calibration screen again.
//!
//! P4 7" board (`p4_7`): GT911 capacitive touch on I2C instead (fixed pins, see `Gt911`). It reports
//! screen pixels, so there is no calibration: the same gestures run on an identity mapping.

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

/// The board has the GT911 capacitive touch (no calibration).
fn capacitive() -> bool {
    board::hw().board == "p4_7"
}

/// Open the calibration screen. False = no resistive touch fitted (capacitive needs none).
pub fn request_cal() -> bool {
    if !board::hw().has_touch() || capacitive() {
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
        "capacitive": capacitive(),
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

// ---------------------------------------------------------------- GT911 (P4 7" board)

/// GT911 on the JC1060P470C: I2C SDA 7 / SCL 8, INT 21, RST 22 (ESPHome configs of this board; the
/// firmware it was sold with logs "GT911 at 0x5d").
const GT_SDA: i32 = 7;
const GT_SCL: i32 = 8;
const GT_INT: i32 = 21;
const GT_RST: i32 = 22;
/// Every I2C transfer gives up after this.
const GT_TIMEOUT_MS: i32 = 20;

struct Gt911 {
    dev: i2c_master_dev_handle_t,
    /// The chip reports portrait (x across the 600 side): swap and mirror into the 1024x600 landscape.
    portrait: bool,
}

// The handle is only used by the touch task.
unsafe impl Send for Gt911 {}

impl Gt911 {
    fn read(&self, reg: u16, buf: &mut [u8]) -> bool {
        let r = reg.to_be_bytes();
        unsafe { i2c_master_transmit_receive(self.dev, r.as_ptr(), 2, buf.as_mut_ptr(), buf.len(), GT_TIMEOUT_MS) == ESP_OK }
    }

    fn write(&self, reg: u16, v: u8) -> bool {
        let b = [(reg >> 8) as u8, reg as u8, v];
        unsafe { i2c_master_transmit(self.dev, b.as_ptr(), 3, GT_TIMEOUT_MS) == ESP_OK }
    }

    /// Find the chip (0x5D, else 0x14; reset it once into 0x5D if neither answers) and read its setup.
    fn open() -> Option<Gt911> {
        unsafe {
            let mut bc: i2c_master_bus_config_t = core::mem::zeroed();
            bc.i2c_port = -1; // any free controller
            bc.sda_io_num = GT_SDA;
            bc.scl_io_num = GT_SCL;
            bc.__bindgen_anon_1.clk_source = soc_periph_i2c_clk_src_t_I2C_CLK_SRC_DEFAULT;
            bc.glitch_ignore_cnt = 7;
            bc.flags.set_enable_internal_pullup(1);
            let mut bus: i2c_master_bus_handle_t = core::ptr::null_mut();
            if i2c_new_master_bus(&bc, &mut bus) != ESP_OK {
                log::error!("touch: I2C bus did not start");
                return None;
            }
            let probe = |a: u16| i2c_master_probe(bus, a, GT_TIMEOUT_MS) == ESP_OK;
            // what else is on this bus (a camera module on the MIPI-CSI connector answers here too)
            let found: Vec<String> = (0x08..0x78u16).filter(|a| probe(*a)).map(|a| format!("0x{a:02X}")).collect();
            log::warn!("touch: I2C bus: {}", found.join(" "));
            #[cfg(esp32p4)]
            crate::presence::start(bus);
            let mut addr = [0x5Du16, 0x14].into_iter().find(|a| probe(*a));
            if addr.is_none() {
                // INT low while RST rises = address 0x5D
                let o = gpio_config_t {
                    pin_bit_mask: (1u64 << GT_INT) | (1u64 << GT_RST),
                    mode: gpio_mode_t_GPIO_MODE_OUTPUT,
                    ..Default::default()
                };
                gpio_config(&o);
                gpio_set_level(GT_INT, 0);
                gpio_set_level(GT_RST, 0);
                std::thread::sleep(Duration::from_millis(10));
                gpio_set_level(GT_RST, 1);
                std::thread::sleep(Duration::from_millis(10));
                gpio_set_direction(GT_INT, gpio_mode_t_GPIO_MODE_INPUT);
                std::thread::sleep(Duration::from_millis(60));
                addr = [0x5Du16, 0x14].into_iter().find(|a| probe(*a));
            }
            let Some(addr) = addr else {
                log::error!("touch: GT911 not found on I2C (0x5D / 0x14)");
                return None;
            };
            let dc = i2c_device_config_t {
                dev_addr_length: i2c_addr_bit_len_t_I2C_ADDR_BIT_LEN_7,
                device_address: addr,
                scl_speed_hz: 400_000,
                ..Default::default()
            };
            let mut dev: i2c_master_dev_handle_t = core::ptr::null_mut();
            if i2c_master_bus_add_device(bus, &dc, &mut dev) != ESP_OK {
                return None;
            }
            let mut g = Gt911 { dev, portrait: false };
            let mut id = [0u8; 4];
            let mut res = [0u8; 4];
            g.read(0x8140, &mut id);
            g.read(0x8048, &mut res);
            let (xm, ym) = (u16::from_le_bytes([res[0], res[1]]), u16::from_le_bytes([res[2], res[3]]));
            g.portrait = xm < ym;
            log::warn!(
                "touch: GT{} at 0x{addr:02X}, reports {xm}x{ym}{}",
                String::from_utf8_lossy(&id).trim_end_matches('\0'),
                if g.portrait { " (portrait: swapped into landscape)" } else { "" }
            );
            Some(g)
        }
    }

    /// First finger in screen pixels, or None.
    fn sample(&self) -> Option<(u16, u16)> {
        let mut st = [0u8; 1];
        if !self.read(0x814E, &mut st) || st[0] & 0x80 == 0 {
            return self.last();
        }
        let n = st[0] & 0x0F;
        let mut p = [0u8; 4];
        let got = n > 0 && self.read(0x8150, &mut p);
        self.write(0x814E, 0); // buffer read: the chip may report the next one
        let pt = got.then(|| {
            let (rx, ry) = (u16::from_le_bytes([p[0], p[1]]), u16::from_le_bytes([p[2], p[3]]));
            let (w, h) = (board::w() as u16, board::h() as u16);
            if self.portrait {
                // ESPHome on this board: swap_xy + mirror_y
                (ry.min(w - 1), (h - 1).saturating_sub(rx))
            } else {
                (rx.min(w - 1), ry.min(h - 1))
            }
        });
        GT_LAST.store(pt.map_or(u32::MAX, |(x, y)| (x as u32) << 16 | y as u32), Ordering::Relaxed);
        pt
    }

    /// No new report since the last read: the finger is where it was (or still lifted).
    fn last(&self) -> Option<(u16, u16)> {
        let v = GT_LAST.load(Ordering::Relaxed);
        (v != u32::MAX).then(|| ((v >> 16) as u16, v as u16))
    }
}

/// Last GT911 point (x << 16 | y), u32::MAX = lifted.
static GT_LAST: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(u32::MAX);

enum Src {
    Xpt(Pins),
    Gt(Gt911),
}

impl Src {
    fn sample(&self) -> Option<(u16, u16)> {
        match self {
            Src::Xpt(p) => p.sample(),
            Src::Gt(g) => g.sample(),
        }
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

fn task(src: Src, tx: SyncSender<TouchEv>) {
    let post = |ev| {
        let _ = tx.try_send(ev);
    };
    let cap = matches!(src, Src::Gt(_));
    if cap {
        // capacitive: reports screen pixels already
        *CAL.lock().unwrap() = Some(Cal { m: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0], rot: rot() });
    }
    if CAL.lock().unwrap().is_none() {
        std::thread::sleep(Duration::from_millis(1500)); // after the boot splash
        CAL_REQ.store(true, Ordering::Relaxed);
    }
    // touch in progress: (start point, last point, since, long sent)
    let mut cur: Option<((i32, i32), (i32, i32), Instant, bool)> = None;
    let (mut hits, mut misses) = (0, 0);
    loop {
        if CAL_REQ.swap(false, Ordering::Relaxed) {
            if let Src::Xpt(p) = &src {
                calibrate(p);
            }
            cur = None;
            continue;
        }
        let s = src.sample();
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
                        if !cap && since.elapsed() >= RECAL_HOLD && moved < TAP_SLOP {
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
    if capacitive() {
        let g = Gt911::open()?;
        let (tx, rx) = sync_channel(16);
        crate::spawn(c"touch", 6144, 5, None, move || task(Src::Gt(g), tx));
        return Some(rx);
    }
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
    crate::spawn(c"touch", 6144, 5, None, move || task(Src::Xpt(p), tx));
    Some(rx)
}
