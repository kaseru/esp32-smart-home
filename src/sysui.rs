//! When the boot, restart and firmware update screens are shown (the pictures: syspaint.rs).
//!
//! While one of them is up it owns the screen: the camera, the status screens and the 7" grid
//! check `owns_screen` and do not draw, and touches / buttons do nothing.
//!
//! Boot: a small task animates while main starts everything, so the bar keeps moving through the
//! slow steps (and a step that hangs stays readable). Update: the web server reports the phase,
//! the main loop draws (`tick`).

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::gfx::Canvas;
use crate::syspaint::{self, Geo, Part, Phase, Rect};
use crate::{board, cam, lcd, touch, tune};

fn geo() -> Geo {
    syspaint::geo(board::w(), board::h())
}

/// The boot screen or an update screen is up: nothing else may draw.
pub fn owns_screen() -> bool {
    BOOT.load(Ordering::Acquire) || phase().is_some()
}

/// Paint the whole screen.
fn full(f: impl FnOnce(&mut Part)) {
    lcd::with(|s| {
        f(&mut Part { c: s.canvas(), ox: 0, oy: 0 });
        s.flush_all();
    });
}

/// Paint rectangle `r` off-screen (`buf` is reused), then put it on the screen in one go.
fn part(buf: &mut Vec<u16>, r: Rect, f: impl FnOnce(&mut Part)) {
    let (x, y, w, h) = r;
    buf.resize((w * h) as usize, 0);
    f(&mut Part { c: Canvas { px: buf, w, h }, ox: x, oy: y });
    lcd::with(|s| {
        s.canvas().blit(x, y, w, h, buf);
        s.flush(x, y, w, h);
    });
}

// ---------------------------------------------------------------- boot

static BOOT: AtomicBool = AtomicBool::new(false);
/// Step now running: how far the bar goes (%) and its text.
static STEP: Mutex<(u8, &str)> = Mutex::new((8, "Đang nạp cài đặt…"));
/// The icon's entrance takes this long; a faster boot waits for it.
const BOOT_MIN_MS: u32 = 1300;

/// Show the boot screen (first thing after lcd::init) and start animating it.
pub fn boot_start() {
    BOOT.store(true, Ordering::Release);
    full(|p| syspaint::boot_base(p, &geo()));
    // draws only, never writes flash: its stack can be in PSRAM. Core 1: main starts things on core 0.
    crate::spawn_psram(c"bootui", 8 * 1024, 2, Some(1), boot_task);
}

/// Main begins the next step.
pub fn boot_step(pct: u8, text: &'static str) {
    *STEP.lock().unwrap() = (pct, text);
}

/// Everything is started: the bar fills up and the boot screen goes away.
pub fn boot_done() {
    boot_step(100, "Sẵn sàng");
}

fn boot_task() {
    let g = geo();
    let t0 = Instant::now();
    let mut buf = Vec::new();
    let mut shown = 0f32;
    let mut text = "";
    let mut last = 0;
    // the first touch calibration (3.5") may start during boot and needs the screen
    while !touch::calibrating() {
        let ms = t0.elapsed().as_millis() as u32;
        let (pct, step) = *STEP.lock().unwrap();
        // the bar glides to its goal, whatever the frame rate
        shown += (pct as f32 / 100.0 - shown) * (1.0 - (-((ms - last) as f32) / 140.0).exp());
        last = ms;
        part(&mut buf, syspaint::tile_rect(&g), |p| syspaint::boot_tile(p, &g, ms));
        part(&mut buf, syspaint::bar_rect(&g), |p| syspaint::boot_bar(p, &g, shown, ms));
        if step != text {
            text = step;
            part(&mut buf, syspaint::step_rect(&g), |p| syspaint::boot_step(p, &g, text));
        }
        if pct == 100 && shown > 0.985 && ms >= BOOT_MIN_MS {
            break;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    BOOT.store(false, Ordering::Release);
}

// ---------------------------------------------------------------- firmware update

/// Current `Phase` (0 = no update).
static PHASE: AtomicU8 = AtomicU8::new(0);
static GOT: AtomicU32 = AtomicU32::new(0);
static TOTAL: AtomicU32 = AtomicU32::new(0);
/// The present phase is on the screen.
static DRAWN: AtomicBool = AtomicBool::new(false);
/// How long a failed update stays on the screen.
const FAILED_MS: u32 = 8000;
/// The tick of a finished update is shown at least this long before the restart.
const DONE_MS: u64 = 1500;

struct Anim {
    /// Phase on the screen, and since when (cam::now_ms).
    phase: Option<Phase>,
    since: u32,
    last: u32,
    shown: f32,
    /// Bytes received as written on the screen, in 0.1 MB.
    words: u32,
    buf: Vec<u16>,
}
static ANIM: Mutex<Anim> = Mutex::new(Anim { phase: None, since: 0, last: 0, shown: 0.0, words: 0, buf: Vec::new() });

fn phase() -> Option<Phase> {
    [Phase::Prepare, Phase::Write, Phase::Check, Phase::Done, Phase::Failed]
        .into_iter()
        .find(|p| *p as u8 == PHASE.load(Ordering::Acquire))
}

fn set_phase(p: Phase) {
    DRAWN.store(false, Ordering::Release);
    PHASE.store(p as u8, Ordering::Release);
}

/// Called by the web server. Before the long flash steps (`Prepare`: ~10 s of erasing, `Check`) it
/// waits until the main loop has drawn the phase, since hardly anything runs during them.
pub fn ota_phase(p: Phase) {
    set_phase(p);
    if matches!(p, Phase::Prepare | Phase::Check) {
        for _ in 0..80 {
            if DRAWN.load(Ordering::Acquire) || tune::asleep() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

pub fn ota_bytes(got: usize, total: usize) {
    TOTAL.store(total as u32, Ordering::Relaxed);
    GOT.store(got as u32, Ordering::Relaxed);
}

/// The screen was off / covered: draw everything again next time.
pub fn invalidate() {
    ANIM.lock().unwrap().phase = None;
}

/// Main loop, while `owns_screen`: draw the next picture of the update screen.
pub fn tick() {
    if BOOT.load(Ordering::Acquire) || touch::calibrating() {
        return;
    }
    let mut guard = ANIM.lock().unwrap();
    let a = &mut *guard;
    let Some(ph) = phase() else {
        a.phase = None;
        return;
    };
    let g = geo();
    let now = cam::now_ms();
    let (got, total) = (GOT.load(Ordering::Relaxed), TOTAL.load(Ordering::Relaxed));
    let goal = match ph {
        Phase::Check => 1.0,
        _ => got as f32 / total.max(1) as f32,
    };
    let new = a.phase != Some(ph);
    if new {
        // the glow behind the ring only changes its colour at the end
        let same_bg = matches!((a.phase, ph), (Some(Phase::Prepare), Phase::Write) | (Some(Phase::Write), Phase::Check));
        if !same_bg {
            full(|p| syspaint::ota_base(p, &g, ph));
            a.shown = goal;
        }
        a.phase = Some(ph);
        a.since = now;
        a.last = now;
    }
    let ms = now.wrapping_sub(a.since);
    if ph == Phase::Failed && ms > FAILED_MS {
        // unless a new update has started meanwhile
        let _ = PHASE.compare_exchange(ph as u8, 0, Ordering::AcqRel, Ordering::Relaxed);
        a.phase = None;
        a.buf = Vec::new();
        return;
    }
    a.shown += (goal - a.shown) * (1.0 - (-(now.wrapping_sub(a.last) as f32) / 200.0).exp());
    a.last = now;
    // a failed update is a still picture
    if new || ph != Phase::Failed {
        let shown = a.shown;
        part(&mut a.buf, syspaint::ring_rect(&g), |p| syspaint::ota_ring(p, &g, ph, shown, ms));
    }
    if new || (ph == Phase::Write && a.words != got / 100_000) {
        a.words = got / 100_000;
        part(&mut a.buf, syspaint::words_rect(&g), |p| syspaint::ota_words(p, &g, ph, got, total));
    }
    if phase() == Some(ph) {
        DRAWN.store(true, Ordering::Release);
    }
}

/// Last picture before esp_restart: the tick of a finished update, or "restarting". Takes 1 - 2 s,
/// which also lets the web server send its answer.
pub fn before_restart() {
    if phase() == Some(Phase::Done) {
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_millis(DONE_MS) {
            tick();
            std::thread::sleep(Duration::from_millis(30));
        }
        return;
    }
    // keep the camera from drawing over it (never cleared: the chip restarts)
    BOOT.store(true, Ordering::Release);
    full(|p| syspaint::restart(p, &geo()));
    std::thread::sleep(Duration::from_millis(800));
}
