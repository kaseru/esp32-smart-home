//! On-screen UI: status screen (no video), widget button bar, toast + sensor overlay, touch.
//!
//! Sizes are written for the 240x240 screen and scaled by `M::s` (x1.5) on the 480x320 one,
//! which also uses the next bigger font everywhere.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::buttons::BTN_COUNT;
use crate::cam::{self, CamState};
use crate::font::{Font, FONT_16, FONT_22, FONT_30};
use crate::gfx::*;
use crate::widgets::{self, Act, Kind, Widget};
use crate::{battery, config, lcd, net, sysmon, sysui};

struct Toast {
    msg: String,
    col: u16,
    until: Instant,
}

static TOAST: Mutex<Option<Toast>> = Mutex::new(None);
static SHOW_STATS: AtomicBool = AtomicBool::new(false);
/// Bar page shown (see `pages`).
static PAGE: AtomicUsize = AtomicUsize::new(0);
/// Physical buttons held down (bit per slot), for the buttons drawn over the video.
static DOWN: AtomicU8 = AtomicU8::new(0);
/// Last button press / touch (cam::now_ms): the buttons over the video are only drawn for
/// `BTN_SHOW_MS` after it, so they do not sit on the same pixels all day (image retention).
static BTN_SEEN: AtomicU32 = AtomicU32::new(0);
const BTN_SHOW_MS: u32 = 10_000;
/// The finger now down landed on a hidden button: that touch only shows the buttons.
static REVEAL: AtomicBool = AtomicBool::new(false);

/// The buttons over the video are drawn now (always in the web preview).
fn buttons_shown() -> bool {
    SIM.with(|s| s.get()).is_some() || cam::now_ms().wrapping_sub(BTN_SEEN.load(Ordering::Relaxed)) < BTN_SHOW_MS
}

/// A hardware button was pressed: show the buttons over the video again for a while.
pub fn show_buttons() {
    BTN_SEEN.store(cam::now_ms(), Ordering::Relaxed);
}

/// Screen metrics.
struct M {
    w: i32,
    h: i32,
    /// Rows 0..view_h hold the status screens, the widget bar is below (the video itself
    /// covers the whole screen, the buttons are drawn over it).
    view_h: i32,
    big: bool,
    /// Normal and large text.
    f: &'static Font,
    fl: &'static Font,
}

impl M {
    /// A size meant for the 240x240 screen.
    fn s(&self, v: i32) -> i32 {
        if self.big {
            (v * 3 + 1) / 2
        } else {
            v
        }
    }
}

/// What the screen shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum View {
    /// Video with the buttons over it.
    Video,
    /// Status text + button bar.
    Info,
    /// Widget board (camera hidden) + button bar.
    Board,
}

impl View {
    pub fn parse(s: &str) -> Option<View> {
        match s {
            "video" => Some(View::Video),
            "info" => Some(View::Info),
            "board" => Some(View::Board),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            View::Video => "video",
            View::Info => "info",
            View::Board => "board",
        }
    }
}

std::thread_local! {
    /// Set while this thread draws / taps a preview: screen size and view to use instead of
    /// the real ones (the web server thread; the real screen is never touched then).
    static SIM: std::cell::Cell<Option<(i32, i32, View)>> = const { std::cell::Cell::new(None) };
}

fn with_sim<R>(w: i32, h: i32, v: View, f: impl FnOnce() -> R) -> R {
    SIM.with(|s| s.set(Some((w, h, v))));
    let r = f();
    SIM.with(|s| s.set(None));
    r
}

/// What the screen shows right now (or the simulated view).
fn view() -> View {
    if let Some((_, _, v)) = SIM.with(|s| s.get()) {
        return v;
    }
    if video_on() {
        View::Video
    } else if board_mode() {
        View::Board
    } else {
        View::Info
    }
}

fn m() -> M {
    let (w, h) = SIM.with(|s| s.get()).map(|(w, h, _)| (w, h)).unwrap_or((crate::board::w(), crate::board::h()));
    let big = w >= 480;
    M { w, h, view_h: h * 3 / 4, big, f: if big { &FONT_22 } else { &FONT_16 }, fl: if big { &FONT_30 } else { &FONT_22 } }
}

/// 7" screen (1024 px wide and more): the tile grid (grid.rs) replaces the views of the small
/// screens.
pub fn grid_mode() -> bool {
    m().w >= crate::grid::SW
}

/// Long press on the middle button: show / hide the CPU / RAM / temperature panel.
pub fn toggle_stats() {
    SHOW_STATS.fetch_xor(true, Ordering::Relaxed);
}

fn draw_stats(c: &mut Canvas) {
    let k = m();
    let m = sysmon::get();
    let mut lines = vec![
        format!("CPU {}% / {}%", m.cpu[0], m.cpu[1]),
        format!("RAM {}K/{}K", m.ram_free >> 10, m.ram_total >> 10),
        format!("PSRAM {:.1}M trống", m.psram_free as f32 / 1_048_576.0),
        if m.temp_c.is_nan() { "Nhiệt độ –".to_string() } else { format!("Nhiệt độ {:.0}°C", m.temp_c) },
        format!("Wi-Fi {} dBm", net::rssi()),
        format!("Video {:.1} fps", cam::fps()),
    ];
    let b = battery::get();
    if b.present {
        lines.push(match b.mv {
            mv if mv > 0 => format!("Pin {}%, {:.2} V", b.level, mv as f32 / 1000.0),
            _ => format!("Pin {}%", b.level),
        });
    }
    let lh = k.f.line_height as i32 - 2;
    let w = lines.iter().map(|l| k.f.text_width(l)).max().unwrap_or(0) + 16;
    let (dx, dy) = nudge();
    let (x, y, h) = (k.w - w - 6 + dx, 6 + dy, lines.len() as i32 * lh + 10);
    c.round_rect(x, y, w, h, 8, BG);
    for (i, l) in lines.iter().enumerate() {
        let col = match i {
            0 if m.cpu[0] > 90 || m.cpu[1] > 90 => AMBER,
            1 if m.ram_free < 20 * 1024 => RED,
            3 if !m.temp_c.is_nan() && m.temp_c > 70.0 => RED,
            6 if !b.charging && b.level <= battery::LOW_LEVEL => RED,
            _ => WHITE,
        };
        c.text(k.f, x + 8, y + 5 + i as i32 * lh, l, col);
    }
}

#[derive(Clone, Copy)]
enum StatIcon {
    Cpu,
    Ram,
    Temp,
}

/// Pixel icons on a 10 px tall grid (scaled like the rest), drawn with fills only so they
/// also work on the translucent pill over the video: (x, y, w, h) rects.
const ICON_CPU: &[(i32, i32, i32, i32)] = &[
    (3, 0, 1, 2), (6, 0, 1, 2), (3, 8, 1, 2), (6, 8, 1, 2), // pins top / bottom
    (0, 3, 2, 1), (0, 6, 2, 1), (8, 3, 2, 1), (8, 6, 2, 1), // pins left / right
    (2, 2, 6, 1), (2, 7, 6, 1), (2, 3, 1, 4), (7, 3, 1, 4), // body
    (4, 4, 2, 2),                                           // die
];
const ICON_RAM: &[(i32, i32, i32, i32)] = &[
    (0, 1, 10, 1), (0, 6, 10, 1), (0, 2, 1, 4), (9, 2, 1, 4), // board
    (2, 3, 2, 2), (6, 3, 2, 2),                               // chips
    (1, 7, 1, 2), (3, 7, 1, 2), (6, 7, 1, 2), (8, 7, 1, 2),   // contacts, notch in the middle
];
const ICON_TEMP: &[(i32, i32, i32, i32)] = &[
    (2, 0, 2, 1), (1, 1, 1, 6), (4, 1, 1, 6), // tube
    (2, 3, 2, 4),                             // mercury
    (1, 6, 4, 4), (0, 7, 6, 2),               // bulb
];

impl StatIcon {
    fn rects(self) -> &'static [(i32, i32, i32, i32)] {
        match self {
            StatIcon::Cpu => ICON_CPU,
            StatIcon::Ram => ICON_RAM,
            StatIcon::Temp => ICON_TEMP,
        }
    }

    /// Width on the 240 px grid.
    fn w(self) -> i32 {
        match self {
            StatIcon::Temp => 6,
            _ => 10,
        }
    }
}

/// One item of the system line: icon, value, colour.
type Stat = (StatIcon, String, u16);

/// Always-visible system line: CPU (average of the 2 cores), free internal RAM (KB), chip
/// temperature, each tinted amber / red when it gets high.
fn stat_parts() -> Vec<Stat> {
    let m = sysmon::get();
    let cpu = (m.cpu[0] + m.cpu[1]) / 2;
    let kb = m.ram_free >> 10;
    let mut v = vec![
        (StatIcon::Cpu, format!("{cpu}%"), if cpu > 90 { RED } else if cpu > 75 { AMBER } else { WHITE }),
        (StatIcon::Ram, format!("{kb}K"), if kb < 20 { RED } else if kb < 40 { AMBER } else { WHITE }),
    ];
    if !m.temp_c.is_nan() {
        let t = m.temp_c.round() as i32;
        v.push((StatIcon::Temp, format!("{t}°"), if t > 70 { RED } else if t > 60 { AMBER } else { WHITE }));
    }
    v
}

fn stat_part_w(k: &M, (i, t, _): &Stat) -> i32 {
    k.s(i.w()) + k.s(3) + k.f.text_width(t)
}

fn stat_width(k: &M, parts: &[Stat]) -> i32 {
    parts.iter().map(|p| stat_part_w(k, p)).sum::<i32>() + k.s(6) * (parts.len() as i32 - 1).max(0)
}

/// Draws the parts from `x` on the text line starting at `y`.
fn draw_stat_line(c: &mut Canvas, x: i32, y: i32, parts: &[Stat]) {
    let k = m();
    let iy = y + (k.f.line_height as i32 - k.s(10)) / 2;
    let mut x = x;
    for p in parts {
        let (icon, t, col) = p;
        for &(dx, dy, w, h) in icon.rects() {
            let (x0, y0) = (k.s(dx), k.s(dy));
            c.fill(x + x0, iy + y0, k.s(dx + w) - x0, k.s(dy + h) - y0, *col);
        }
        c.text(k.f, x + k.s(icon.w()) + k.s(3), y, t, *col);
        x += stat_part_w(&k, p) + k.s(6);
    }
}

/// Stats pill over the video: bottom-right next to the clock, or just above the clock when
/// there is no room beside it (small screen).
fn stats_pill(c: &mut Canvas) {
    let k = m();
    let (cx, cy, cw, h) = clock_rect();
    let pad = k.s(7);
    let parts = stat_parts();
    let w = stat_width(&k, &parts) + 2 * pad;
    let (x, y) = if cx + cw + k.s(6) + w <= k.w - k.s(6) { (k.w - k.s(6) - w + nudge().0, cy) } else { (cx, cy - h - k.s(4)) };
    c.round_rect_a(x, y, w, h, h / 2, BLACK, 9);
    draw_stat_line(c, x + pad, y + pill_ty(k.f), &parts);
}

pub fn toast(msg: &str, col: u16, ms: u64) {
    crate::tune::wake("thông báo");
    *TOAST.lock().unwrap() = Some(Toast {
        msg: msg.into(),
        col,
        until: Instant::now() + Duration::from_millis(ms),
    });
}

/// Battery icon + percentage, right-aligned to `right`; nothing when no battery is fitted.
fn draw_battery(c: &mut Canvas, right: i32, y: i32) {
    let b = battery::get();
    if !b.present || !crate::tune::show_bat() {
        return;
    }
    let low = !b.charging && b.level <= battery::LOW_LEVEL;
    let col = if b.charging { GREEN } else if low { RED } else { WHITE };
    battery_icon_text(c, right, y, &b, col, BG);
}

const BAT_W: i32 = 44;
/// Darker amber so white text stays readable on an open-door pill.
const DOOR_OPEN: u16 = rgb(196, 112, 0);

/// Always-visible battery icon over the video (top-right), no backdrop.
fn battery_pill(c: &mut Canvas) {
    let k = m();
    let (dx, dy) = nudge();
    draw_battery(c, k.w - k.s(6) + dx, k.s(7) + dy);
}

/// iOS-style battery: 44x20 body with the % inside (and a bolt while charging), right-aligned
/// to `right`, vertically centred on the 24 px line starting at `y`.
fn battery_icon_text(c: &mut Canvas, right: i32, y: i32, b: &battery::Battery, col: u16, bg: u16) {
    let k = m();
    let (bw, bh) = (k.s(BAT_W), k.s(20));
    let bx = right - bw - 2;
    let by = y - 1;
    c.round_rect(bx, by, bw, bh, k.s(6), col);
    c.round_rect(bx + 1, by + 1, bw - 2, bh - 2, k.s(5), bg);
    c.fill(bx + bw, by + k.s(6), 2, bh - 2 * k.s(6), col);
    let fill = ((bw - 4) * b.level as i32 / 100).max(if b.level > 0 { 1 } else { 0 });
    c.round_rect(bx + 2, by + 2, fill, bh - 4, k.s(4), col);
    let fg = if b.level >= 50 { bg } else { WHITE };
    let t = b.level.to_string();
    let tw = k.f.text_width(&t);
    let bolt_w = if b.charging { k.s(9) } else { 0 };
    let tx = bx + (bw - tw - bolt_w) / 2 + bolt_w;
    c.text(k.f, tx, by + 1, &t, fg);
    if b.charging {
        // lightning bolt 7x12, rows of (x offset, width)
        const BOLT: [(i32, i32); 12] = [(4, 3), (3, 3), (3, 3), (2, 3), (2, 3), (1, 5), (1, 5), (3, 3), (2, 3), (2, 2), (1, 2), (1, 2)];
        let (x0, y0) = (tx - k.s(9), by + k.s(4));
        for (j, (dx, w)) in BOLT.iter().enumerate() {
            let (ya, yb) = (k.s(j as i32), k.s(j as i32 + 1));
            c.fill(x0 + k.s(*dx), y0 + ya, k.s(*w), yb - ya, fg);
        }
    }
}

/// "Cửa đang mở" -> "Mở", "Cửa đóng" -> "Đóng": next to the door icon only the state is needed.
fn short_state(t: &str) -> String {
    let t = t.strip_prefix("Cửa ").unwrap_or(t);
    let t = t.strip_prefix("đang ").unwrap_or(t);
    let mut ch = t.chars();
    match ch.next() {
        Some(f) => f.to_uppercase().collect::<String>() + ch.as_str(),
        None => String::new(),
    }
}

/// Door icon 14x18: closed = solid leaf, open = swung leaf and a dark doorway.
fn door_icon(c: &mut Canvas, x: i32, y: i32, open: bool, fg: u16, bg: u16) {
    let k = m();
    let mut r = |dx: i32, dy: i32, w: i32, h: i32, col: u16| {
        let (x0, y0) = (k.s(dx), k.s(dy));
        c.fill(x + x0, y + y0, k.s(dx + w) - x0, k.s(dy + h) - y0, col)
    };
    r(0, 17, 16, 2, fg); // floor
    r(1, 0, 14, 17, fg); // frame
    r(3, 2, 10, 15, bg); // doorway
    if open {
        r(3, 3, 4, 14, fg); // leaf swung inward
        r(7, 5, 1, 10, fg);
    } else {
        r(4, 3, 8, 14, fg);
        r(10, 10, 1, 2, bg); // knob
    }
}

/// Seconds the overlay stays at one offset before moving 1 px.
const NUDGE_S: i64 = 120;
/// Square loop of radius 2 walked 1 px at a time (16 steps, one lap = 32 min).
const NUDGE_PATH: [(i32, i32); 16] = [
    (0, -2), (1, -2), (2, -2), (2, -1), (2, 0), (2, 1), (2, 2), (1, 2),
    (0, 2), (-1, 2), (-2, 2), (-2, 1), (-2, 0), (-2, -1), (-2, -2), (-1, -2),
];

/// Anti image retention: everything drawn over the video (door / sensor pills, battery, clock,
/// stats, buttons) moves together by up to 2 px, 1 px every 2 minutes, so their edges never
/// sit on the same pixels for hours. Rects used for touch go through it too. 0 in the web
/// preview so the mockup stays put.
fn nudge() -> (i32, i32) {
    if SIM.with(|s| s.get()).is_some() {
        return (0, 0);
    }
    let s = unsafe { esp_idf_svc::sys::esp_timer_get_time() } / 1_000_000;
    NUDGE_PATH[((s / NUDGE_S) % NUDGE_PATH.len() as i64) as usize]
}

/// Something on the video overlay needs more than the once-a-second redraw of a still scene.
pub fn overlay_busy() -> bool {
    buttons_shown() || TOAST.lock().unwrap().as_ref().is_some_and(|t| Instant::now() < t.until)
}

/// Drawn over the video by the cam task, and over the info screen.
pub fn overlay(c: &mut Canvas, video: bool) {
    if grid_mode() {
        return;
    }
    let stats = SHOW_STATS.load(Ordering::Relaxed);
    if stats {
        draw_stats(c);
    }
    if video && !stats {
        battery_pill(c);
    }
    if video && !widgets::get().is_empty() {
        draw_sensor_pills(c);
    }
    if video && buttons_shown() {
        draw_video_buttons(c);
    }
    if video {
        clock_pill(c);
        stats_pill(c);
    }
    if let Some(t) = TOAST.lock().unwrap().as_ref() {
        if Instant::now() < t.until {
            let k = m();
            c.pill(k.f, -1, if video { k.h } else { k.view_h } - k.s(32), &t.msg, t.col, BLACK);
        }
    }
}

/// Clock in the bottom-left corner of the video. It is drawn by the cam task with every frame,
/// so when the picture hangs the clock stops too: easy to tell a frozen screen from a still
/// scene on the small panel.
fn clock_pill(c: &mut Canvas) {
    let (x, y, w, h) = clock_rect();
    let k = m();
    c.round_rect_a(x, y, w, h, h / 2, BLACK, 9);
    c.text(k.f, x + k.s(7), y + pill_ty(k.f), &crate::weblog::hms(), WHITE);
}

/// Where the clock is drawn over the video (x, y, w, h).
fn clock_rect() -> (i32, i32, i32, i32) {
    let k = m();
    let h = pill_h(k.f);
    let (dx, dy) = nudge();
    (k.s(6) + dx, k.h - k.s(6) - h + dy, k.f.text_width("00:00:00") + k.s(14), h)
}

/// `t` cut with "…" so it fits in `max` px (normal font).
fn fit(t: &str, max: i32) -> String {
    let f = m().f;
    if f.text_width(t) <= max {
        return t.to_string();
    }
    let mut s = String::new();
    for ch in t.chars() {
        s.push(ch);
        if f.text_width(&s) + f.text_width("…") > max {
            s.pop();
            break;
        }
    }
    s.trim_end().to_string() + "…"
}

/// Sensors marked "hiện nổi": value pills down the top-left corner of the video.
fn draw_sensor_pills(c: &mut Canvas) {
    let k = m();
    // keep clear of the battery pill (top-right), the buttons (right) and the toast (bottom)
    let max = if battery::get().present { k.s(120) } else { k.w - k.s(28) - if k.big { video_btn_w(false) } else { 0 } };
    let (ph, step) = (pill_h(k.f), pill_h(k.f) + k.s(4));
    let (dx, dy) = nudge();
    let x = k.s(6) + dx;
    let mut y = k.s(6) + dy;
    if let Some(p) = widgets::link_problem() {
        c.pill(k.f, x, y, &fit(p, max), RED, WHITE);
        y += step;
    }
    for w in widgets::get().iter().filter(|w| w.overlay && matches!(w.kind, Kind::Sensor | Kind::Contact)) {
        if y - dy + ph > k.view_h - k.s(36) {
            break;
        }
        let t = widgets::text(w);
        if t == "–" {
            continue; // not reported yet
        }
        let (bg, fg) = if widgets::is_on(w) == Some(true) && w.kind == Kind::Contact { (DOOR_OPEN, WHITE) } else { (PANEL, WHITE) };
        if w.kind == Kind::Contact {
            let t = fit(&short_state(&t), max - k.s(22));
            let pad = ph / 3;
            let pw = k.f.text_width(&t) + 2 * pad + k.s(22);
            c.round_rect(x, y, pw, ph, ph / 2, bg);
            door_icon(c, x + pad, y + (ph - k.s(19) + 1) / 2, widgets::is_on(w) == Some(true), fg, bg);
            c.text(k.f, x + pad + k.s(22), y + pill_ty(k.f), &t, fg);
        } else {
            c.pill(k.f, x, y, &fit(&t, max), bg, fg);
        }
        y += step;
    }
}

/// One page of the button bar: a shutter (open / stop / close) or up to 3 switches.
enum Page {
    Shutter(usize),
    Switches(Vec<usize>),
}

fn pages(list: &[Widget]) -> Vec<Page> {
    let mut out: Vec<Page> = Vec::new();
    for (i, w) in list.iter().enumerate() {
        match w.kind {
            Kind::Shutter => out.push(Page::Shutter(i)),
            Kind::Switch => {
                let room = matches!(out.last(), Some(Page::Switches(v)) if v.len() < 3);
                if room {
                    if let Some(Page::Switches(v)) = out.last_mut() {
                        v.push(i);
                    }
                } else {
                    out.push(Page::Switches(vec![i]));
                }
            }
            _ => {}
        }
    }
    out
}

/// Current page index, clamped to the number of pages (0 when there is none).
fn page_index(n: usize) -> usize {
    PAGE.load(Ordering::Relaxed).min(n.saturating_sub(1))
}

/// Changes whenever the bar must be redrawn (widget list, reported values, page).
pub fn bar_sig() -> (u32, u32, usize) {
    (widgets::gen(), widgets::values_gen(), PAGE.load(Ordering::Relaxed))
}

fn run(i: usize, a: Act, msg: String, col: u16) {
    match widgets::run(i, a) {
        Ok(()) => toast(&msg, col, 3000),
        Err(e) => toast(e, RED, 2500),
    }
}

/// Short press of button `slot` (0 left, 1 middle, 2 right): act on that widget of the page.
pub fn press(slot: usize) {
    let list = widgets::get();
    let pages = pages(&list);
    if pages.is_empty() {
        return toast("Chưa có widget điều khiển", RED, 2500);
    }
    match &pages[page_index(pages.len())] {
        Page::Shutter(i) => {
            let (a, msg, col) = match slot {
                0 => (Act::Open, "Đang mở cửa…", GREEN),
                1 => (Act::Stop, "Dừng", AMBER),
                _ => (Act::Close, "Đang đóng cửa…", RED),
            };
            run(*i, a, msg.into(), col);
        }
        Page::Switches(v) => {
            let Some(&i) = v.get(slot) else { return };
            let on = widgets::is_on(&list[i]).unwrap_or(false);
            let verb = if on { "Tắt" } else { "Bật" };
            run(i, Act::Toggle, fit(&format!("{verb} {}", list[i].name), m().s(200)), if on { AMBER } else { GREEN });
        }
    }
}

/// Hold the right button: next bar page; with a single shutter page it still means "close".
pub fn hold_right() {
    let list = widgets::get();
    let pages = pages(&list);
    if pages.len() > 1 {
        let next = (page_index(pages.len()) + 1) % pages.len();
        PAGE.store(next, Ordering::Relaxed);
        toast(&format!("Trang {}/{}", next + 1, pages.len()), ACCENT, 1500);
    } else if matches!(pages.first(), Some(Page::Shutter(_))) {
        press(2);
    }
}

/// Slot `i` of the bar under the status screen (x, y, w, h).
fn bar_rect(k: &M, i: usize) -> (i32, i32, i32, i32) {
    let w = (k.w - 18) / 3;
    (6 + i as i32 * (w + 4), k.view_h + 6, w, k.h - k.view_h - 12)
}

/// Shutter page: the three open / stop / close buttons.
fn draw_button(c: &mut Canvas, i: usize, label: &str, accent: u16, on: bool) {
    let k = m();
    let (x, y, w, h) = bar_rect(&k, i);
    c.round_rect(x, y, w, h, k.s(10), if on { accent } else { PANEL });
    let fg = if on { BLACK } else { WHITE };
    let cx = x + w / 2;
    let s9 = k.s(9);
    match i {
        0 => c.triangle_up(cx, y + k.s(14), s9, fg),
        1 => c.fill(cx - k.s(5), y + s9, k.s(10), k.s(10), fg),
        _ => c.triangle_down(cx, y + k.s(14), s9, fg),
    }
    c.text_center(k.f, cx, y + k.s(23), label, fg);
}

/// Switch button: name on top, Bật / Tắt below; green while on.
fn draw_switch(c: &mut Canvas, i: usize, w: &Widget, pressed: bool) {
    let k = m();
    let (x, y, bw, bh) = bar_rect(&k, i);
    let on = widgets::is_on(w);
    let bg = if pressed { ACCENT } else if on == Some(true) { GREEN } else { PANEL };
    let fg = if bg == PANEL { WHITE } else { BLACK };
    c.round_rect(x, y, bw, bh, k.s(10), bg);
    let cx = x + bw / 2;
    c.text_center(k.f, cx, y + k.s(4), &fit(&w.name, bw - 8), fg);
    let st = match on {
        Some(true) => "Bật",
        Some(false) => "Tắt",
        None => "–",
    };
    c.text_center(k.f, cx, y + k.s(24), st, if bg == PANEL { MUTED } else { fg });
}

/// Width of the buttons drawn over the video.
fn video_btn_w(shutter: bool) -> i32 {
    let k = m();
    match (shutter, k.big) {
        (true, _) => k.s(32),
        (false, false) => 64,
        (false, true) => 120,
    }
}

/// Button `slot` over the video, stacked down the right edge (x, y, w, h).
fn video_rect(shutter: bool, slot: usize) -> (i32, i32, i32, i32) {
    let k = m();
    let (bw, bh, gap) = (video_btn_w(shutter), k.s(if shutter { 32 } else { 30 }), k.s(6));
    let (dx, dy) = nudge();
    let x = k.w - k.s(6) - bw + dx;
    let y0 = (k.h - (3 * bh + 2 * gap)) / 2 + dy;
    (x, y0 + slot as i32 * (bh + gap), bw, bh)
}

/// Buttons drawn over the video: translucent so the picture stays visible, stacked down the right
/// edge. A shutter page is three small icons (no text); a switch page shows each switch name, tinted green while on.
fn draw_video_buttons(c: &mut Canvas) {
    let list = widgets::get();
    let pages = pages(&list);
    let p = page_index(pages.len());
    let Some(page) = pages.get(p) else { return };
    let down = DOWN.load(Ordering::Relaxed);
    let k = m();
    // vertical stack on the right edge, vertically centred: slot 0 on top
    let shutter = matches!(page, Page::Shutter(_));
    let r = k.s(10);
    let t8 = k.s(8);
    for slot in 0..3usize {
        let (x, y, bw, bh) = video_rect(shutter, slot);
        let pressed = down & (1 << slot) != 0;
        let cx = x + bw / 2;
        match page {
            Page::Shutter(_) => {
                let accent = [GREEN, AMBER, RED][slot];
                if pressed {
                    c.round_rect_a(x, y, bw, bh, r, accent, 12);
                } else {
                    c.round_rect_a(x, y, bw, bh, r, BLACK, 8);
                }
                match slot {
                    0 => c.triangle_up(cx, y + bh / 2, t8, WHITE),
                    1 => c.fill(cx - t8 / 2, y + bh / 2 - t8 / 2, t8, t8, WHITE),
                    _ => c.triangle_down(cx, y + bh / 2, t8, WHITE),
                }
            }
            Page::Switches(v) => {
                let Some(&i) = v.get(slot) else { continue };
                let on = widgets::is_on(&list[i]) == Some(true);
                if pressed {
                    c.round_rect_a(x, y, bw, bh, r, ACCENT, 12);
                } else if on {
                    c.round_rect_a(x, y, bw, bh, r, GREEN, 10);
                } else {
                    c.round_rect_a(x, y, bw, bh, r, BLACK, 8);
                }
                c.text_center(k.f, cx, y + (bh - k.f.line_height as i32) / 2 + 2, &fit(&list[i].name, bw - 6), WHITE);
            }
        }
    }
    if pages.len() > 1 {
        let (x, y, bw, bh) = video_rect(shutter, 2);
        let (d, sp) = (k.s(4), k.s(8));
        let y1 = y + bh + k.s(6);
        let x0 = x + bw / 2 - (pages.len() as i32 * sp - d) / 2;
        for n in 0..pages.len() {
            c.fill(x0 + n as i32 * sp, y1, d, k.s(3), if n == p { WHITE } else { MUTED });
        }
    }
}

fn video_on() -> bool {
    cam::state() == CamState::Playing && !sysui::owns_screen()
}

pub fn draw_bar(down: &[bool; BTN_COUNT]) {
    DOWN.store(down.iter().enumerate().fold(0u8, |m, (i, &d)| if d { m | 1 << i } else { m }), Ordering::Relaxed);
    if video_on() || grid_mode() {
        return; // the buttons are part of the video overlay now / tiles of the grid
    }
    if crate::touch::calibrating() {
        return;
    }
    let k = m();
    lcd::with(|s| {
        paint_bar(&mut s.canvas(), down);
        s.flush(0, k.view_h, k.w, k.h - k.view_h);
    });
}

/// The button bar under the status screens.
fn paint_bar(c: &mut Canvas, down: &[bool; BTN_COUNT]) {
    let list = widgets::get();
    let pages = pages(&list);
    let p = page_index(pages.len());
    let k = m();
    c.fill(0, k.view_h, k.w, k.h - k.view_h, BG);
    match pages.get(p) {
        None => c.text_center(k.f, k.w / 2, k.view_h + k.s(20), "Thêm widget trên trang web", MUTED),
        Some(Page::Shutter(_)) => {
            draw_button(c, 0, "Mở", GREEN, down[0]);
            draw_button(c, 1, "Dừng", AMBER, down[1]);
            draw_button(c, 2, "Đóng", RED, down[2]);
        }
        Some(Page::Switches(v)) => {
            for (slot, &i) in v.iter().enumerate() {
                draw_switch(c, slot, &list[i], down[slot]);
            }
        }
    }
    // page dots under the buttons
    if pages.len() > 1 {
        let x0 = k.w / 2 - (pages.len() as i32 * 8 - 4) / 2;
        for n in 0..pages.len() {
            c.fill(x0 + n as i32 * 8, k.h - 4, 4, 3, if n == p { WHITE } else { PANEL });
        }
    }
}

/// Split `m` at the last space that keeps the first line within `max` px.
fn wrap2(m: &str, max: i32) -> Option<(&str, &str)> {
    let f = self::m().f;
    m.match_indices(' ')
        .map(|(i, _)| i)
        .filter(|&i| f.text_width(&m[..i]) <= max)
        .last()
        .map(|i| (&m[..i], &m[i + 1..]))
}

/// Indices of the widgets on the bar page shown now.
fn on_page(pages: &[Page]) -> Vec<usize> {
    match pages.get(page_index(pages.len())) {
        Some(Page::Shutter(i)) => vec![*i],
        Some(Page::Switches(v)) => v.clone(),
        None => Vec::new(),
    }
}

/// Tile `n` of the widget board (x, y, w, h): 2 columns x 3 rows, 3 x 2 on the big screen.
fn tile_rect(k: &M, n: usize) -> (i32, i32, i32, i32) {
    let cols = if k.big { 3 } else { 2 };
    let (tw, th) = ((k.w - 4 * (cols + 1)) / cols, k.s(48));
    let n = n as i32;
    (4 + (n % cols) * (tw + 4), k.s(30) + (n / cols) * (th + k.s(2)), tw, th)
}

/// Camera hidden: the top area becomes a grid of up to 6 widget tiles (name + state).
fn draw_board(c: &mut Canvas) {
    let k = m();
    let list = widgets::get();
    let mine = on_page(&pages(&list));
    c.fill(0, 0, k.w, k.view_h, BG);
    let (head, col) = match widgets::link_problem() {
        Some(p) => (p, AMBER),
        None => ("Thiết bị", WHITE),
    };
    // stats right-aligned before the battery; the plain "Thiết bị" title gives way when the
    // row is too narrow for both (a link problem always stays)
    let bat = if battery::get().present && crate::tune::show_bat() { k.s(BAT_W) + k.s(10) } else { 0 };
    let parts = stat_parts();
    let sx = k.w - 8 - bat - stat_width(&k, &parts);
    let fits = sx >= 8 + k.f.text_width(head) + k.s(10);
    if fits || col != WHITE {
        c.text(k.f, 8, 4, head, col);
    }
    if fits || col == WHITE {
        draw_stat_line(c, sx, 4, &parts);
    }
    draw_battery(c, k.w - 8, 4);
    if list.is_empty() {
        c.text_center(k.f, k.w / 2, k.view_h * 4 / 9, "Chưa có widget", WHITE);
        c.text_center(k.f, k.w / 2, k.view_h * 4 / 9 + k.s(22), "Thêm trên trang web", MUTED);
        return;
    }
    for (n, w) in list.iter().enumerate().take(6) {
        let (x, y, tw, th) = tile_rect(&k, n);
        let r = k.s(10);
        let on = widgets::is_on(w) == Some(true);
        let bg = match w.kind {
            Kind::Switch if on => GREEN,
            Kind::Contact if on => AMBER,
            _ => PANEL,
        };
        let (fg, sub) = if bg == PANEL { (WHITE, MUTED) } else { (BLACK, BLACK) };
        if mine.contains(&n) {
            c.round_rect(x, y, tw, th, r, ACCENT); // controlled by the buttons right now
            c.round_rect(x + 2, y + 2, tw - 4, th - 4, r - 2, bg);
        } else {
            c.round_rect(x, y, tw, th, r, bg);
        }
        c.text(k.f, x + 8, y + k.s(3), &fit(&w.name, tw - 16), sub);
        let t = widgets::text(w);
        // icon in the bottom right corner, when the value leaves room for it
        let is = if k.big { 26 } else { 20 };
        let vw = if k.fl.text_width(&t) <= tw - 16 { k.fl.text_width(&t) } else { k.f.text_width(&t) };
        if vw + is + 20 <= tw {
            let icon = crate::icons::of(w);
            let up = widgets::link_up(w) && !widgets::zgw_offline(w);
            let col = if bg != PANEL { BLACK } else if up { icon.col } else { MUTED };
            crate::icons::draw(c, x + tw - 8 - is / 2, y + th - k.s(4) - is / 2, is, icon.ch, col);
        }
        if k.fl.text_width(&t) <= tw - 16 {
            c.text(k.fl, x + 8, y + k.s(19), &t, fg);
        } else {
            c.text(k.f, x + 8, y + k.s(24), &fit(&t, tw - 16), fg);
        }
    }
}

/// The status screen shows the widget board (camera hidden, nothing else to say).
fn board_mode() -> bool {
    let cfg = config::get();
    cfg.show_cam == 0 && net::sta_state() == net::StaState::Connected && !net::ap_active() && !sysui::owns_screen()
}

/// Top area (0..view_h) when there is no video: widget board when the camera is hidden,
/// otherwise status text.
pub fn draw_info() {
    if crate::touch::calibrating() {
        return;
    }
    if grid_mode() {
        return crate::grid::draw();
    }
    let k = m();
    let board = board_mode();
    lcd::with(|s| {
        let mut c = s.canvas();
        if board {
            draw_board(&mut c);
        } else {
            paint_info(&mut c);
        }
        overlay(&mut c, false);
        s.flush(0, 0, k.w, k.view_h);
    });
}

/// Status text (Wi-Fi, camera, setup AP) in the top area.
fn paint_info(c: &mut Canvas) {
    let k = m();
    let cfg = config::get();
    let cam_msg = cam::message();
    let tw = k.w - 24; // text width
    {
        c.fill(0, 0, k.w, k.view_h, BG);
        c.text(k.fl, 12, k.s(8), "Domus", WHITE);
        draw_battery(c, k.w - 12, k.s(12));

        let mut y = k.s(44);
        let line = |c: &mut Canvas, y: &mut i32, t: &str, col: u16, adv: i32| {
            c.text(k.f, 12, *y, t, col);
            *y += k.s(adv);
        };
        match net::sta_state() {
            net::StaState::Connected => {
                line(c, &mut y, &format!("IP {}  ({} dBm)", net::ip(), net::rssi()), GREEN, 22)
            }
            net::StaState::Connecting => {
                line(c, &mut y, &format!("Đang nối Wi-Fi {}…", cfg.wifi_ssid), AMBER, 22)
            }
            net::StaState::Idle => {}
        }
        if net::ap_active() {
            line(c, &mut y, "Cài đặt: nối Wi-Fi", ACCENT, 22);
            line(c, &mut y, &net::ap_ssid(), WHITE, 22);
            line(c, &mut y, &format!("Mật khẩu {}", net::AP_PASS), WHITE, 22);
            line(c, &mut y, &format!("Mở {}", net::ap_url()), WHITE, 22);
        }
        if !net::ap_active() {
            let col = match cam::state() {
                CamState::Error => RED,
                CamState::Connecting => AMBER,
                _ => MUTED,
            };
            // wrap long messages over two lines at a space
            match (k.f.text_width(&cam_msg) > tw).then(|| wrap2(&cam_msg, tw)).flatten() {
                Some((a, b)) => {
                    line(c, &mut y, a, col, 20);
                    line(c, &mut y, b, col, 22);
                }
                None => line(c, &mut y, &cam_msg, col, 22),
            }
        }
        if !widgets::get().is_empty() && y < k.view_h - k.s(44) {
            if let Some(p) = widgets::link_problem() {
                line(c, &mut y, p, AMBER, 22);
            }
            {
                for w in widgets::get().iter().filter(|w| w.overlay && !w.kind.is_control()) {
                    if y >= k.view_h - k.s(44) {
                        break;
                    }
                    line(c, &mut y, &fit(&format!("{}: {}", w.name, widgets::text(w)), tw), WHITE, 22);
                }
            }
        }
        let ver = concat!("v", env!("CARGO_PKG_VERSION"));
        let vy = k.view_h - k.s(22);
        let parts = stat_parts();
        let sx = k.w - 12 - stat_width(&k, &parts);
        if sx >= 12 + k.f.text_width(ver) + k.s(8) {
            c.text(k.f, 12, vy, ver, MUTED); // the version gives way on a narrow screen
        }
        draw_stat_line(c, sx, vy, &parts);
    }
}

// ---------------------------------------------------------------- touch

/// Button slot under (x, y): the buttons over the video, or the bar under the status screen.
pub fn slot_at(x: i32, y: i32) -> Option<usize> {
    if grid_mode() {
        return None;
    }
    let list = widgets::get();
    let pages = pages(&list);
    let page = pages.get(page_index(pages.len()))?;
    let slots = match page {
        Page::Shutter(_) => 3,
        Page::Switches(v) => v.len(),
    };
    let k = m();
    let pad = k.s(4); // a finger is not a pixel
    (0..slots).find(|&slot| {
        let (rx, ry, rw, rh) = if view() == View::Video { video_rect(matches!(page, Page::Shutter(_)), slot) } else { bar_rect(&k, slot) };
        x >= rx - pad && x < rx + rw + pad && y >= ry - pad && y < ry + rh + pad
    })
}

/// A finger went down at (x, y): shows the buttons over the video. Landing on a hidden button
/// only reveals it (the tap of that touch is dropped). Returns the slot to highlight.
pub fn touch_down(x: i32, y: i32) -> Option<usize> {
    let hidden = !buttons_shown();
    show_buttons();
    let slot = slot_at(x, y);
    let reveal = hidden && slot.is_some() && view() == View::Video;
    REVEAL.store(reveal, Ordering::Relaxed);
    if reveal {
        None
    } else {
        slot
    }
}

/// Tap at (x, y): a button slot acts like the hardware button; a switch tile on the widget
/// board toggles that switch.
pub fn tap(x: i32, y: i32) {
    if grid_mode() {
        return crate::grid::tap(x, y);
    }
    if REVEAL.swap(false, Ordering::Relaxed) && slot_at(x, y).is_some() {
        return; // this touch only showed the hidden buttons
    }
    if let Some(slot) = slot_at(x, y) {
        return press(slot);
    }
    if view() != View::Board {
        return;
    }
    let k = m();
    let list = widgets::get();
    let hit = (0..list.len().min(6)).find(|&n| {
        let (rx, ry, rw, rh) = tile_rect(&k, n);
        x >= rx && x < rx + rw && y >= ry && y < ry + rh
    });
    if let Some(i) = hit.filter(|&i| list[i].kind == Kind::Switch) {
        let on = widgets::is_on(&list[i]).unwrap_or(false);
        let verb = if on { "Tắt" } else { "Bật" };
        run(i, Act::Toggle, fit(&format!("{verb} {}", list[i].name), k.s(200)), if on { AMBER } else { GREEN });
    }
}

/// Horizontal swipe: next (`dir` > 0) or previous page of buttons.
pub fn swipe(dir: i32) {
    if grid_mode() {
        return if crate::detail::is_open() { crate::detail::swipe(dir) } else { crate::grid::swipe(dir) };
    }
    let list = widgets::get();
    let pages = pages(&list);
    if pages.len() < 2 {
        return;
    }
    let n = pages.len();
    let p = page_index(n);
    let next = if dir > 0 { (p + 1) % n } else { (p + n - 1) % n };
    PAGE.store(next, Ordering::Relaxed);
    toast(&format!("Trang {}/{}", next + 1, n), ACCENT, 1500);
}

/// Long press outside the buttons: show / hide the CPU / RAM / temperature panel.
pub fn long_press(x: i32, y: i32) {
    if !grid_mode() && slot_at(x, y).is_none() {
        toggle_stats();
    }
}

/// Touch calibration screen: cross at (x, y), title and hint lines.
pub fn draw_cal(x: i32, y: i32, title: &str, hint: &str, col: u16) {
    let k = m();
    lcd::with(|s| {
        let mut c = s.canvas();
        c.fill(0, 0, k.w, k.h, BG);
        c.text_center(k.fl, k.w / 2, k.h / 2 - k.s(40), title, WHITE);
        c.text_center(k.f, k.w / 2, k.h / 2 - k.s(6), hint, col);
        if x >= 0 {
            let l = k.s(14);
            c.fill(x - l, y - 1, 2 * l + 1, 3, RED);
            c.fill(x - 1, y - l, 3, 2 * l + 1, RED);
            c.fill(x - 3, y - 3, 7, 7, WHITE);
        }
        s.flush_all();
    });
}

// ---------------------------------------------------------------- preview on the web page

/// The screen of board `board` ("zc154" / "s3_35") as a BMP, drawn off-screen with the same code
/// as the real one: `view` None = what the device shows now. The video is the live picture
/// when the camera plays. Returns the BMP and the view drawn.
pub fn preview(board: &str, view_req: Option<View>, look: Option<Option<crate::grid::Look>>) -> Option<(Vec<u8>, View)> {
    if board == "p4_7" {
        let bmp = match look {
            Some(l) => crate::theme::with_look(l.as_ref(), preview_grid),
            None => preview_grid(),
        };
        return Some((bmp, View::Info));
    }
    let (w, h) = crate::board::Hw::any_preset(board)?.size();
    let v = view_req.unwrap_or_else(view);
    let frame = if v == View::Video { cam::frame_for(w, h) } else { None };
    let has_frame = frame.is_some();
    let mut px = frame.unwrap_or_else(|| vec![BLACK; (w * h) as usize]); // PSRAM
    with_sim(w, h, v, || {
        let mut c = Canvas { px: &mut px, w, h };
        let k = m();
        match v {
            View::Video => {
                if !has_frame {
                    c.text_center(k.f, w / 2, h / 2 - k.s(10), "Chưa có hình camera", MUTED);
                }
                overlay(&mut c, true);
            }
            View::Info | View::Board => {
                if v == View::Board {
                    draw_board(&mut c);
                } else {
                    paint_info(&mut c);
                }
                overlay(&mut c, false);
                paint_bar(&mut c, &[false; BTN_COUNT]);
            }
        }
    });
    Some((lcd::bmp565(&px, w, h), v))
}

/// The 7" tile grid off-screen (board "p4_7"), with the live picture in the camera tile.
fn preview_grid() -> Vec<u8> {
    let (w, h) = (crate::grid::SW, crate::grid::SH);
    let zoom = crate::grid::zoomed();
    let frame = crate::grid::cam_rect(zoom).and_then(|(_, _, cw, ch)| cam::frame_for(cw, ch));
    let mut px = vec![BG; (w * h) as usize]; // PSRAM
    with_sim(w, h, View::Info, || crate::grid::paint(&mut Canvas { px: &mut px, w, h }, frame.as_deref(), zoom));
    lcd::bmp565(&px, w, h)
}

/// A touch on the preview: same handling as the touch panel ("tap", "long" at x, y; "swipe"
/// with `dir` +1 next / -1 previous). The command really runs.
pub fn sim_touch(board: &str, view_req: Option<View>, ev: &str, x: i32, y: i32, dir: i32) -> Result<(), &'static str> {
    let (w, h) = if board == "p4_7" {
        (crate::grid::SW, crate::grid::SH)
    } else {
        crate::board::Hw::any_preset(board).ok_or("Loại bo không hợp lệ")?.size()
    };
    if !(0..w).contains(&x) || !(0..h).contains(&y) {
        return Err("Toạ độ nằm ngoài màn hình");
    }
    let v = view_req.unwrap_or_else(view);
    log::info!("touch sim {ev} ({x}, {y}) on {board} {v:?}");
    with_sim(w, h, v, || match ev {
        "tap" => Ok(tap(x, y)),
        "long" => Ok(long_press(x, y)),
        "swipe" => Ok(swipe(dir)),
        _ => Err("Thao tác không hợp lệ"),
    })
}
