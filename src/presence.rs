//! "Someone is there" from the small camera on the ESP32-P4 7" board (OV02C10 on the MIPI-CSI connector),
//! used by tune.rs to raise a dimmed screen a little (`bl_cam`, off by default).
//!
//! About 5 times a second the sensor sends one 1288x728 picture (components/eye_shim). Each one is reduced to 40x22 averages of sampled pixels and
//! compared with a background that follows slowly (motion.rs).
//! Only these numbers are kept: no picture is stored and nobody is recognised. While an admin looks at the camera
//! on the web page (`picture`), and only then, pictures are also turned into JPEGs for that page.
//!
//! Not counted as motion: the whole picture changing at once (room light), and the first `HOLD_MS` after
//! the panel's own backlight or the exposure changed.

// used by the P4 build only
#![cfg_attr(not(esp32p4), allow(dead_code))]

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering};
use std::sync::Mutex;

use serde_json::{json, Value};

use crate::cam;

static ON: AtomicBool = AtomicBool::new(false);
/// Only inside the night window (`bl_cam` = 2): by day the camera is off.
static NIGHT_ONLY: AtomicBool = AtomicBool::new(false);
static SENS: AtomicU8 = AtomicU8::new(1);
/// The sensor answered on I2C.
static FOUND: AtomicBool = AtomicBool::new(false);
/// The panel crashed or hung before this start: the camera stays off until it is switched off and on
/// again (or a normal restart), so a fault in here can never keep the panel from coming up.
static HELD: AtomicBool = AtomicBool::new(false);
/// Pictures are arriving.
static LIVE: AtomicBool = AtomicBool::new(false);
/// Ignore the picture until then (cam::now_ms).
static HOLD: AtomicU32 = AtomicU32::new(0);
const HOLD_MS: u32 = 2000;
/// Last motion (cam::now_ms, 0 = none yet) and how often it started since boot.
static SEEN: AtomicU32 = AtomicU32::new(0);
static COUNT: AtomicU32 = AtomicU32::new(0);
/// For the web page: mean brightness 0..255, most changed cells within 5 s, pictures/s x 10.
static MEAN: AtomicU8 = AtomicU8::new(0);
static CHANGED: AtomicU32 = AtomicU32::new(0);
/// Biggest change of one cell within 5 s, x 10.
static DIFF10: AtomicU32 = AtomicU32::new(0);
static FPS10: AtomicU32 = AtomicU32::new(0);
/// How often the pictures stopped and the camera was opened again, since boot.
static LOST: AtomicU32 = AtomicU32::new(0);

/// Per sensitivity (low, medium, high): a cell counts from this difference (0..255), motion from this many cells.
const LEVELS: [(f32, u32); 3] = [(14.0, 36), (9.0, 18), (6.0, 9)];

fn level() -> (f32, u32) {
    LEVELS[SENS.load(Ordering::Relaxed).min(2) as usize]
}

/// Switched on, and not waiting for the night.
fn on_now() -> bool {
    ON.load(Ordering::Relaxed) && (!NIGHT_ONLY.load(Ordering::Relaxed) || crate::tune::night_now())
}

/// Settings changed.
pub fn apply(on: bool, night_only: bool, sens: u8) {
    NIGHT_ONLY.store(night_only, Ordering::Relaxed);
    SENS.store(sens.min(2), Ordering::Relaxed);
    ON.store(on, Ordering::Relaxed);
    if !on {
        HELD.store(false, Ordering::Relaxed);
    }
}

/// The panel's own light is about to change: it must not count as motion.
pub fn hold() {
    HOLD.store(cam::now_ms().wrapping_add(HOLD_MS).max(1), Ordering::Relaxed);
}

/// ms since the last motion (None = none yet, or the camera is off).
pub fn seen_ago() -> Option<u32> {
    let t = SEEN.load(Ordering::Relaxed);
    (on_now() && t != 0).then(|| cam::now_ms().wrapping_sub(t))
}

/// Someone looks at the camera on the web page until then (cam::now_ms, 0 = nobody).
static VIEW_UNTIL: AtomicU32 = AtomicU32::new(0);
/// The page keeps asking; this long after the last time the camera goes back to watching only.
const VIEW_MS: u32 = 5000;
/// The page waits for a picture. One is made per question, so a slow link never piles them up.
static VIEW_WANT: AtomicBool = AtomicBool::new(false);
/// The JPEG made last (cam::now_ms, bytes), taken by the page.
static PICTURE: Mutex<Option<(u32, Vec<u8>)>> = Mutex::new(None);

fn viewing() -> bool {
    let t = VIEW_UNTIL.load(Ordering::Relaxed);
    t != 0 && (t.wrapping_sub(cam::now_ms()) as i32) > 0
}

/// For the web page: the newest picture as a JPEG, None = none yet, ask again shortly (never waits: the web
/// server has one thread). Err = why there will be none.
pub fn picture() -> Result<Option<Vec<u8>>, &'static str> {
    if !FOUND.load(Ordering::Relaxed) {
        return Err("Thiết bị này không có camera.");
    }
    if HELD.load(Ordering::Relaxed) {
        return Err("Máy vừa gặp lỗi nên camera tạm tắt. Khởi động lại thiết bị để dùng tiếp.");
    }
    if crate::web::ota_progress() >= 0 {
        return Err("Thiết bị đang cập nhật phần mềm, xem lại sau vài phút.");
    }
    let now = cam::now_ms();
    VIEW_UNTIL.store(now.wrapping_add(VIEW_MS).max(1), Ordering::Relaxed);
    let p = PICTURE.lock().unwrap().take();
    VIEW_WANT.store(true, Ordering::Relaxed);
    Ok(p.filter(|(t, _)| now.wrapping_sub(*t) < 3000).map(|(_, v)| v))
}

/// null = this board has no camera.
pub fn status_json() -> Value {
    if !FOUND.load(Ordering::Relaxed) {
        return Value::Null;
    }
    json!({
        "on": ON.load(Ordering::Relaxed),
        "waits": ON.load(Ordering::Relaxed) && !on_now(),
        "held": HELD.load(Ordering::Relaxed),
        "live": LIVE.load(Ordering::Relaxed),
        "fps": FPS10.load(Ordering::Relaxed) as f32 / 10.0,
        "light": MEAN.load(Ordering::Relaxed),
        "changed": CHANGED.load(Ordering::Relaxed),
        "need": level().1,
        "diff": DIFF10.load(Ordering::Relaxed) as f32 / 10.0,
        "diff_need": level().0,
        "count": COUNT.load(Ordering::Relaxed),
        "lost": LOST.load(Ordering::Relaxed),
        "seen_s": seen_ago().map(|ms| ms / 1000),
    })
}

#[cfg(esp32p4)]
pub use eye::start;

#[cfg(esp32p4)]
mod eye {
    use std::time::Duration;

    use esp_idf_svc::sys::*;

    use super::*;
    use crate::motion::{Motion, Seen};

    extern "C" {
        // components/eye_shim
        fn eye_open(w: u32, h: u32, lanes: i32, mbps: i32) -> esp_err_t;
        fn eye_close() -> bool;
        fn eye_arm() -> esp_err_t;
        fn eye_ready() -> bool;
        fn eye_take() -> *const u8;
        fn eye_jpeg_open(w: u32, h: u32) -> *mut u8;
        fn eye_jpeg(w: u32, h: u32, quality: u32, out: *mut *const u8) -> u32;
        fn eye_jpeg_close();
    }

    const ADDR: u16 = 0x36;
    const W: usize = 1288;
    const H: usize = 728;
    /// Cells of 32x32 pixels, every 4th pixel of every 4th line read.
    const CELL: usize = 32;
    const COLS: usize = W / CELL;
    const ROWS: usize = H / CELL;
    const CELLS: usize = COLS * ROWS;
    const STEP: usize = 4;
    /// Time from one picture to the next.
    const PERIOD: Duration = Duration::from_millis(200);
    /// At least this long between two pictures, asleep and without the flash lock (eye_arm). In dim light a
    /// picture takes longer than PERIOD; without a pause this thread took the lock again at once, and the main
    /// thread (same core, lower priority) never got to write its settings: "Panel bị kẹt" for minutes (v0.7.92).
    const PAUSE: Duration = Duration::from_millis(50);
    /// Lines per frame: 1164 = 33 ms. Longer exposures stretch the frame, up to ~100 ms.
    const VTS_MIN: u32 = 1164;
    const EXP_MAX: u32 = 3400;
    /// Gain register: 0x0100 = 1x. Up to 8x, more is mostly noise.
    const GAIN_MIN: u32 = 0x0100;
    const GAIN_MAX: u32 = 0x0800;
    /// Exposure is left alone while the mean brightness is in here, else it is moved towards AIM.
    const LIGHT_OK: std::ops::RangeInclusive<f32> = 45.0..=130.0;
    const AIM: f32 = 80.0;
    /// RAW black level (64 of 1023).
    const BLACK: f32 = 16.0;

    /// While the screen rests, what the camera sees goes to the log this often.
    const REST_LOG_MS: u32 = 10 * 60_000;

    struct Sensor(i2c_master_dev_handle_t);
    // only used by the presence thread
    unsafe impl Send for Sensor {}

    impl Sensor {
        fn write(&self, reg: u16, v: u8) -> bool {
            let b = [(reg >> 8) as u8, reg as u8, v];
            unsafe { i2c_master_transmit(self.0, b.as_ptr(), 3, 50) == ESP_OK }
        }

        fn write16(&self, reg: u16, v: u16) -> bool {
            self.write(reg, (v >> 8) as u8) && self.write(reg + 1, v as u8)
        }

        fn read(&self, reg: u16) -> Option<u8> {
            let r = reg.to_be_bytes();
            let mut v = 0u8;
            (unsafe { i2c_master_transmit_receive(self.0, r.as_ptr(), 2, &mut v, 1, 50) } == ESP_OK).then_some(v)
        }

        /// Total exposure in lines x gain (1.0 = one line at 1x): lines first, then gain.
        fn expose(&self, total: f32) -> f32 {
            let total = total.clamp(4.0, (EXP_MAX * GAIN_MAX / GAIN_MIN) as f32);
            let lines = (total as u32).clamp(4, EXP_MAX);
            let gain = ((total / lines as f32 * GAIN_MIN as f32) as u32).clamp(GAIN_MIN, GAIN_MAX);
            self.write16(0x380e, (lines + 32).max(VTS_MIN) as u16);
            self.write16(0x3501, lines as u16);
            self.write16(0x3508, gain as u16);
            total
        }

        /// One picture: the sensor sends a single frame into the waiting DMA, then is quiet again.
        fn shoot(&self) -> Option<&'static [u8]> {
            // SAFETY: eye_open succeeded; only this thread uses it. The buffer lives for good and is not
            // written to until the next eye_arm.
            unsafe {
                if eye_arm() != ESP_OK {
                    eye_take();
                    return None;
                }
                self.write(0x0100, 1);
                let t = std::time::Instant::now();
                while !eye_ready() && t.elapsed() < Duration::from_millis(500) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                self.write(0x0100, 0);
                let p = eye_take();
                (!p.is_null()).then(|| core::slice::from_raw_parts(p, W * H))
            }
        }

        /// Reset + full set-up, not streaming yet.
        fn setup(&self) -> bool {
            self.write(0x0103, 1);
            std::thread::sleep(Duration::from_millis(20));
            REGS.iter().all(|(r, v)| self.write(*r, *v))
        }
    }

    /// Look for the camera on the touch chip's I2C bus and watch it on a thread of its own.
    pub fn start(bus: i2c_master_bus_handle_t) {
        let dc = i2c_device_config_t {
            dev_addr_length: i2c_addr_bit_len_t_I2C_ADDR_BIT_LEN_7,
            device_address: ADDR,
            scl_speed_hz: 400_000,
            ..Default::default()
        };
        let mut dev: i2c_master_dev_handle_t = core::ptr::null_mut();
        unsafe {
            if i2c_master_probe(bus, ADDR, 20) != ESP_OK || i2c_master_bus_add_device(bus, &dc, &mut dev) != ESP_OK {
                return;
            }
        }
        let s = Sensor(dev);
        let id = (s.read(0x300a), s.read(0x300b));
        log::warn!("eye: camera at 0x{ADDR:02X}, chip {id:02X?}");
        if id != (Some(0x56), Some(0x02)) {
            return; // some other sensor: this set-up does not fit it
        }
        FOUND.store(true, Ordering::Relaxed);
        let why = unsafe { esp_reset_reason() };
        #[allow(non_upper_case_globals)]
        let crashed = matches!(
            why,
            esp_reset_reason_t_ESP_RST_PANIC | esp_reset_reason_t_ESP_RST_INT_WDT | esp_reset_reason_t_ESP_RST_TASK_WDT | esp_reset_reason_t_ESP_RST_WDT
        );
        // a restart asked for (update, web page) may fall into the first pictures: not a hang
        let hung = why != esp_reset_reason_t_ESP_RST_SW && unsafe { core::ptr::addr_of!(TRYING).read_volatile() } == TRYING_MAGIC;
        trying(false);
        if crashed || hung {
            HELD.store(true, Ordering::Relaxed);
            log::warn!("eye: the last run crashed, camera stays off");
        }
        crate::spawn_psram(c"eye", 8192, 2, Some(0), move || run(s));
    }

    /// Set while the first pictures after a start are taken, cleared once they went well. Survives a reset
    /// (not a power cut): found set at boot = the panel hung in here.
    #[link_section = ".rtc_noinit"]
    static mut TRYING: u32 = 0;
    const TRYING_MAGIC: u32 = 0x4579_6531;

    fn trying(v: bool) {
        unsafe { core::ptr::addr_of_mut!(TRYING).write_volatile(if v { TRYING_MAGIC } else { 0 }) };
    }

    fn run(s: Sensor) {
        // Late enough that the camera can be switched off on the web page before it starts.
        while cam::now_ms() < 30_000 {
            std::thread::sleep(Duration::from_millis(500));
        }
        let mut open = false;
        let mut opened = false;
        // times in a row that no or hardly any picture came
        let mut fails = 0u32;
        loop {
            while !wanted() {
                std::thread::sleep(Duration::from_millis(500));
            }
            trying(true);
            if !open {
                let r = unsafe { eye_open(W as u32, H as u32, 1, 750) };
                if r != ESP_OK && !opened {
                    log::error!("eye: MIPI-CSI did not start: {r}");
                    trying(false);
                    FOUND.store(false, Ordering::Relaxed);
                    return;
                }
                open = r == ESP_OK;
                opened = true;
            }
            let lost = if !open {
                Some((0, "MIPI-CSI did not start again"))
            } else if s.setup() {
                watch(&s, fails).map(|n| (n, "no picture from the camera"))
            } else {
                Some((0, "the sensor did not take its settings"))
            };
            trying(false);
            *PICTURE.lock().unwrap() = None;
            LIVE.store(false, Ordering::Relaxed);
            FPS10.store(0, Ordering::Relaxed);
            let Some((good, why)) = lost else {
                fails = 0;
                std::thread::sleep(Duration::from_secs(2));
                continue;
            };
            // the receiving side may be stuck: only closing and opening it resets that
            let stopped = unsafe { eye_close() };
            open = false;
            LOST.fetch_add(1, Ordering::Relaxed);
            fails = if good >= GOOD { 1 } else { fails + 1 };
            // 1st, 2nd, 4th, 8th… time: a dead camera must not push everything else out of the flash log
            if fails.is_power_of_two() {
                log::warn!("eye: {why} (after {good} good ones, {fails} in a row, DMA stopped: {stopped}), opening it again");
            }
            std::thread::sleep(Duration::from_secs(2 * fails.min(30) as u64));
        }
    }

    /// Motion counts: the camera is switched on and not resting for the night.
    fn watching() -> bool {
        on_now() && !crate::tune::night_blind()
    }

    /// Someone needs the camera, and nothing is being flashed.
    fn wanted() -> bool {
        (watching() || viewing()) && !HELD.load(Ordering::Relaxed) && crate::web::ota_progress() < 0
    }

    /// Pictures for the web page: half size, each 2x2 block of the sensor's colour pattern becomes one pixel.
    const VW: usize = 640;
    const VH: usize = 360;
    /// Where red is in a 2x2 block: 1 = first line, 2 = second line. Green is at 0 and 3.
    const RED: usize = 1;

    /// Exists only while someone looks: ~0.9 MB of PSRAM and the chip's JPEG codec.
    struct View {
        rgb: &'static mut [u8],
        /// White balance of red and blue, follows slowly.
        wb: [f32; 2],
        /// Per colour r, g, b: raw value -> brightness x 1.5 (high half) and brightness (low half).
        lut: Box<[[u32; 256]; 3]>,
        /// -128..384 -> 0..255
        clip: Box<[u8; 512]>,
        n: u32,
        colour_us: u32,
        jpeg_us: u32,
        bytes: u32,
    }

    impl View {
        fn open() -> Option<View> {
            let p = unsafe { eye_jpeg_open(VW as u32, VH as u32) };
            if p.is_null() {
                log::warn!("eye: no memory to show the camera on the web page");
                return None;
            }
            // SAFETY: that many bytes, ours until eye_jpeg_close (Drop)
            let rgb = unsafe { core::slice::from_raw_parts_mut(p, VW * VH * 3) };
            let clip = Box::new(std::array::from_fn(|i| (i as i32 - 128).clamp(0, 255) as u8));
            Some(View { rgb, wb: [0.0; 2], lut: Box::new([[0; 256]; 3]), clip, n: 0, colour_us: 0, jpeg_us: 0, bytes: 0 })
        }

        fn make(&mut self, px: &[u8]) -> Option<Vec<u8>> {
            let t = std::time::Instant::now();
            // G and red / blue, then blue / red and G
            let block = |x: usize, y: usize| {
                let i = (y * 2 + (H - VH * 2) / 2) * W + x * 2 + (W - VW * 2) / 2;
                [px[i], px[i + 1], px[i + W], px[i + W + 1]]
            };
            let mut sum = [0u32; 4];
            for y in (0..VH).step_by(8) {
                for x in (0..VW).step_by(8) {
                    for (s, v) in sum.iter_mut().zip(block(x, y)) {
                        *s += v as u32;
                    }
                }
            }
            let mean = sum.map(|s| (s as f32 / (VW * VH / 64) as f32 - BLACK).max(0.5));
            let g = (mean[0] + mean[3]) / 2.0;
            for (w, m) in self.wb.iter_mut().zip([mean[RED], mean[3 - RED]]) {
                let want = (g / m).clamp(0.5, 4.0);
                *w = if self.n == 0 { want } else { *w + (want - *w) * 0.2 };
            }
            // no factor below 1, or a lamp (all three colours at their limit) would be tinted; a dark room is
            // lifted above what the sensor alone manages
            let k = (55.0 / g).clamp(1.0, 4.0) / self.wb[0].min(self.wb[1]).min(1.0);
            for (t, w) in self.lut.iter_mut().zip([self.wb[0], 1.0, self.wb[1]]) {
                for (v, e) in t.iter_mut().enumerate() {
                    let c = (((v as f32 - BLACK).max(0.0) / (255.0 - BLACK) * k * w).min(1.0).powf(1.0 / 2.2) * 255.0) as u32;
                    *e = (c * 3 / 2) << 16 | c;
                }
            }
            // the raw colours are pale: x1.5 away from grey, c' = 1.5 c - (r + 2g + b) / 8. Both numbers come from
            // one table, the limits from another: this loop runs 230,000 times per picture
            let [lr, lg, lb] = &*self.lut;
            let clip = &self.clip;
            for (y, row) in self.rgb.chunks_exact_mut(VW * 3).enumerate() {
                let i = (y * 2 + (H - VH * 2) / 2) * W + (W - VW * 2) / 2;
                let (a, b) = (&px[i..][..VW * 2], &px[i + W..][..VW * 2]);
                for ((o, a), b) in row.chunks_exact_mut(3).zip(a.chunks_exact(2)).zip(b.chunks_exact(2)) {
                    let (vr, vb) = if RED == 1 { (a[1], b[0]) } else { (b[0], a[1]) };
                    let (r, g, b) = (lr[vr as usize], lg[(a[0] as usize + b[1] as usize) / 2], lb[vb as usize]);
                    let grey = ((r & 0xffff) + 2 * (g & 0xffff) + (b & 0xffff)) >> 3;
                    let c = |v: u32| clip[((v >> 16) + 128 - grey) as usize & 511];
                    o[0] = c(b);
                    o[1] = c(g);
                    o[2] = c(r);
                }
            }
            self.colour_us += t.elapsed().as_micros() as u32;
            let t = std::time::Instant::now();
            let mut out = core::ptr::null();
            let len = unsafe { eye_jpeg(VW as u32, VH as u32, 75, &mut out) } as usize;
            if len == 0 {
                return None;
            }
            // SAFETY: valid until the next eye_jpeg
            let v = unsafe { core::slice::from_raw_parts(out, len) }.to_vec();
            self.jpeg_us += t.elapsed().as_micros() as u32;
            self.bytes += len as u32;
            self.n += 1;
            if self.n == 1 {
                log::info!("eye: shown on the web page, block {mean:.0?}, white balance {:.2?}", self.wb);
            }
            Some(v)
        }
    }

    impl Drop for View {
        fn drop(&mut self) {
            unsafe { eye_jpeg_close() };
            let n = self.n.max(1);
            log::info!("eye: web page closed, {} pictures, each {} us colours + {} us JPEG, {} bytes", self.n, self.colour_us / n, self.jpeg_us / n, self.bytes / n);
        }
    }

    /// Pictures after which the camera counts as working.
    const GOOD: u32 = 50;

    /// Until the camera is no longer wanted (None) or stops sending (Some(pictures until then)).
    /// `fails`: how often it stopped in a row before this.
    fn watch(s: &Sensor, fails: u32) -> Option<u32> {
        let mut exp = s.expose(2000.0);
        let mut m = Motion::new(CELLS);
        let mut cur = vec![0f32; CELLS];
        let mut good = 0u32;
        let mut view: Option<View> = None;
        let (mut n, mut t0, mut peak, mut top) = (0u32, cam::now_ms(), 0u32, 0f32);
        // the same two numbers since the last line in the log, while the screen rests
        let (mut rest_t0, mut rest_peak, mut rest_top) = (cam::now_ms(), 0u32, 0f32);
        if fails == 0 {
            log::info!("eye: watching");
        }
        let mut next = std::time::Instant::now();
        while wanted() {
            std::thread::sleep(next.saturating_duration_since(std::time::Instant::now()).max(PAUSE));
            next = std::time::Instant::now() + PERIOD;
            let Some(px) = s.shoot() else {
                return Some(good);
            };
            LIVE.store(true, Ordering::Relaxed);
            good += 1;
            if good == GOOD {
                trying(false);
                if fails > 0 {
                    log::warn!("eye: pictures are back (attempt {fails})");
                }
            }
            n += 1;
            let now = cam::now_ms();
            if now.wrapping_sub(t0) >= 5000 {
                FPS10.store(n * 10_000 / now.wrapping_sub(t0), Ordering::Relaxed);
                CHANGED.store(peak, Ordering::Relaxed);
                DIFF10.store((top * 10.0) as u32, Ordering::Relaxed);
                (n, t0, peak, top) = (0, now, 0, 0.0);
            }
            shrink(px, &mut cur);
            let mean = cur.iter().sum::<f32>() / CELLS as f32;
            MEAN.store(mean as u8, Ordering::Relaxed);
            if !viewing() {
                if view.take().is_some() {
                    *PICTURE.lock().unwrap() = None;
                }
            } else if VIEW_WANT.swap(false, Ordering::Relaxed) {
                if view.is_none() {
                    view = View::open();
                }
                if let Some(v) = view.as_mut().and_then(|v| v.make(px)) {
                    *PICTURE.lock().unwrap() = Some((cam::now_ms(), v));
                }
            }
            if !crate::tune::asleep() {
                (rest_t0, rest_peak, rest_top) = (now, 0, 0.0);
            } else if now.wrapping_sub(rest_t0) >= REST_LOG_MS {
                // tells a room too dark for the camera from one where nobody passed
                log::info!("eye: resting, light {mean:.0}, at most {rest_peak} cells changed, biggest change {rest_top:.1}");
                (rest_t0, rest_peak, rest_top) = (now, 0, 0.0);
            }
            if !LIGHT_OK.contains(&mean) {
                let want = exp * (AIM - BLACK) / (mean - BLACK).max(2.0);
                let was = exp;
                exp = s.expose(want.clamp(exp / 8.0, exp * 8.0));
                if (exp / was - 1.0).abs() > 0.05 {
                    m.reset();
                    continue;
                }
            }
            if (HOLD.load(Ordering::Relaxed).wrapping_sub(now) as i32) > 0 {
                m.reset();
                continue;
            }
            if !watching() {
                m.reset(); // only here for the web page
                continue;
            }
            let (diff, need) = level();
            let seen = m.feed(&cur, diff, need);
            peak = peak.max(m.changed);
            top = top.max(m.diff);
            rest_peak = rest_peak.max(m.changed);
            rest_top = rest_top.max(m.diff);
            match seen {
                Seen::Still => {}
                Seen::Light => hold(),
                Seen::Motion => {
                    if seen_ago().map_or(true, |ms| ms > 10_000) {
                        COUNT.fetch_add(1, Ordering::Relaxed);
                        log::info!("eye: motion ({} of {CELLS} cells, light {mean:.0})", m.changed);
                    }
                    SEEN.store(now.max(1), Ordering::Relaxed);
                    CHANGED.fetch_max(m.changed, Ordering::Relaxed);
                }
            }
        }
        log::info!("eye: off");
        None
    }

    fn shrink(px: &[u8], out: &mut [f32]) {
        const N: usize = CELL / STEP;
        for (r, row) in out.chunks_exact_mut(COLS).enumerate() {
            let mut sum = [0u32; COLS];
            for l in 0..N {
                // odd / even lines and columns carry different colours: step over both
                let y = r * CELL + l * STEP + (l & 1);
                let line = &px[y * W..][..COLS * CELL];
                for (c, s) in line.chunks_exact(CELL).zip(sum.iter_mut()) {
                    for k in 0..N {
                        *s += c[k * STEP + (k >> 1 & 1)] as u32;
                    }
                }
            }
            for (o, s) in row.iter_mut().zip(sum) {
                *o = s as f32 / (N * N) as f32;
            }
        }
    }

    /// 1288x728 RAW10, 1 lane, 24 MHz clock: the table in the firmware this board is sold with.
    #[rustfmt::skip]
    const REGS: [(u16, u8); 224] = [
        (0x0301, 0x08), (0x0303, 0x06), (0x0304, 0x01), (0x0305, 0x77), (0x0313, 0x40), (0x031c, 0x4f), (0x3016, 0x12),
        (0x301b, 0xf0), (0x3020, 0x97), (0x3021, 0x23), (0x3022, 0x01), (0x3026, 0xb4), (0x3027, 0xf1), (0x303b, 0x00),
        (0x303c, 0x4f), (0x303d, 0xe6), (0x303e, 0x00), (0x303f, 0x03), (0x3501, 0x04), (0x3502, 0x6c), (0x3504, 0x0c),
        (0x3507, 0x00), (0x3508, 0x08), (0x3509, 0x00), (0x350a, 0x01), (0x350b, 0x00), (0x350c, 0x41), (0x3600, 0x84),
        (0x3603, 0x08), (0x3610, 0x57), (0x3611, 0x1b), (0x3613, 0x78), (0x3623, 0x00), (0x3632, 0xa0), (0x3642, 0xe8),
        (0x364c, 0x70), (0x365d, 0x00), (0x365f, 0x0f), (0x3708, 0x30), (0x3714, 0x24), (0x3725, 0x02), (0x3737, 0x08),
        (0x3739, 0x28), (0x3749, 0x32), (0x374a, 0x32), (0x374b, 0x32), (0x374c, 0x32), (0x374d, 0x81), (0x374e, 0x81),
        (0x374f, 0x81), (0x3752, 0x36), (0x3753, 0x36), (0x3754, 0x36), (0x3761, 0x00), (0x376c, 0x81), (0x3774, 0x18),
        (0x3776, 0x08), (0x377c, 0x81), (0x377d, 0x81), (0x377e, 0x81), (0x37a0, 0x44), (0x37a6, 0x44), (0x37aa, 0x0d),
        (0x37ae, 0x00), (0x37cb, 0x03), (0x37cc, 0x01), (0x37d8, 0x02), (0x37d9, 0x10), (0x37e1, 0x10), (0x37e2, 0x18),
        (0x37e3, 0x08), (0x37e4, 0x08), (0x37e5, 0x02), (0x37e6, 0x08), (0x3800, 0x01), (0x3801, 0x40), (0x3802, 0x00),
        (0x3803, 0xb4), (0x3804, 0x06), (0x3805, 0x4f), (0x3806, 0x03), (0x3807, 0x8f), (0x3808, 0x05), (0x3809, 0x08),
        (0x380a, 0x02), (0x380b, 0xd8), (0x380c, 0x08), (0x380d, 0xe8), (0x380e, 0x04), (0x380f, 0x8c), (0x3810, 0x00),
        (0x3811, 0x07), (0x3812, 0x00), (0x3813, 0x04), (0x3814, 0x01), (0x3815, 0x01), (0x3816, 0x01), (0x3817, 0x01),
        (0x3820, 0xa0), (0x3821, 0x00), (0x3822, 0x80), (0x3823, 0x08), (0x3824, 0x00), (0x3825, 0x20), (0x3826, 0x00),
        (0x3827, 0x08), (0x382a, 0x00), (0x382b, 0x08), (0x382d, 0x00), (0x382e, 0x00), (0x382f, 0x23), (0x3834, 0x00),
        (0x3839, 0x00), (0x383a, 0xd1), (0x383e, 0x03), (0x393d, 0x29), (0x393f, 0x6e), (0x394b, 0x06), (0x394c, 0x06),
        (0x394d, 0x08), (0x394e, 0x0a), (0x394f, 0x01), (0x3950, 0x01), (0x3951, 0x01), (0x3952, 0x01), (0x3953, 0x01),
        (0x3954, 0x01), (0x3955, 0x01), (0x3956, 0x01), (0x3957, 0x0e), (0x3958, 0x08), (0x3959, 0x08), (0x395a, 0x08),
        (0x395b, 0x13), (0x395c, 0x09), (0x395d, 0x05), (0x395e, 0x02), (0x395f, 0x00), (0x395f, 0x00), (0x3960, 0x00),
        (0x3961, 0x00), (0x3962, 0x00), (0x3963, 0x00), (0x3964, 0x00), (0x3965, 0x00), (0x3966, 0x00), (0x3967, 0x00),
        (0x3968, 0x01), (0x3969, 0x01), (0x396a, 0x01), (0x396b, 0x01), (0x396c, 0x10), (0x396d, 0xf0), (0x396e, 0x11),
        (0x396f, 0x00), (0x3970, 0x37), (0x3971, 0x37), (0x3972, 0x37), (0x3973, 0x37), (0x3974, 0x00), (0x3975, 0x3c),
        (0x3976, 0x3c), (0x3977, 0x3c), (0x3978, 0x3c), (0x3c00, 0x0f), (0x3c20, 0x01), (0x3c21, 0x08), (0x3f00, 0x8b),
        (0x3f02, 0x0f), (0x4000, 0xc3), (0x4001, 0xe0), (0x4002, 0x00), (0x4003, 0x40), (0x4008, 0x04), (0x4009, 0x23),
        (0x400a, 0x04), (0x400b, 0x01), (0x4041, 0x20), (0x4077, 0x06), (0x4078, 0x00), (0x4079, 0x1a), (0x407a, 0x7f),
        (0x407b, 0x01), (0x4080, 0x03), (0x4081, 0x84), (0x4308, 0x03), (0x4309, 0xff), (0x430d, 0x00), (0x4500, 0x07),
        (0x4501, 0x00), (0x4503, 0x00), (0x450a, 0x04), (0x450e, 0x00), (0x450f, 0x00), (0x4800, 0x64), (0x4806, 0x00),
        (0x4813, 0x00), (0x4815, 0x40), (0x4816, 0x12), (0x481f, 0x30), (0x4837, 0x15), (0x4857, 0x05), (0x4884, 0x04),
        (0x4900, 0x00), (0x4901, 0x00), (0x4902, 0x01), (0x4d00, 0x03), (0x4d01, 0xd8), (0x4d02, 0xba), (0x4d03, 0xa0),
        (0x4d04, 0xb7), (0x4d05, 0x34), (0x4d0d, 0x00), (0x5000, 0xfd), (0x5001, 0x50), (0x5006, 0x00), (0x5080, 0x40),
        (0x5181, 0x2b), (0x5202, 0xa3), (0x5206, 0x01), (0x5207, 0x00), (0x520a, 0x01), (0x520b, 0x00), (0x4f00, 0x01),
    ];
}
