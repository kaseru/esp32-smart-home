//! Full-screen pages of the 7" grid, opened by a tap on a tile: the month calendar with the lunar
//! dates, holidays and events (clock tile) and the forecast for today + the next 7 days (weather
//! tile). While one is open it covers the grid and the camera is not drawn; it closes with its
//! button, or by itself after `IDLE`.
//!
//! Everything is painted off-screen and copied in one go: the 7" panel shows the framebuffer
//! itself, so painting there would be seen. Holidays are computed on the device (lunar.rs).

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::font::{FONT_16, FONT_22, FONT_30, FONT_72};
use crate::gfx::*;
use crate::grid::{self, clock_text, deg, fit, hhmm, inside, wrap, wx_icon, PANEL2, SH, SW, WEEKDAY};
use crate::lunar::{self, Lunar};
use crate::{lcd, rules, weather};

type Rect = (i32, i32, i32, i32);

/// Nobody touches the page for this long: back to the grid and the camera.
const IDLE: Duration = Duration::from_secs(120);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Page {
    Calendar,
    Weather,
}

#[derive(Clone, Copy)]
struct State {
    page: Page,
    /// Month on the calendar.
    year: i32,
    month: u32,
    /// Chosen day (Julian day number), on both pages.
    sel: i64,
    touched: Instant,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
/// `STATE` is set, readable without the lock (camera task, every frame).
static OPEN: AtomicBool = AtomicBool::new(false);
/// What the real screen shows: content of the page, second in its header.
static SHOWN: Mutex<Option<(u64, i64)>> = Mutex::new(None);

pub fn is_open() -> bool {
    OPEN.load(Ordering::Acquire)
}

pub fn invalidate() {
    *SHOWN.lock().unwrap() = None;
}

fn today() -> Option<i64> {
    rules::local_now().map(|t| t.div_euclid(86_400) + 2_440_588)
}

pub fn open(page: Page) {
    let sel = match today() {
        Some(t) => t,
        None if page == Page::Weather => 0, // restarted without Internet: the forecast from the flash
        None => return,                     // the tile says that there is no clock yet
    };
    let (year, month, ..) = lunar::from_jd(sel);
    *STATE.lock().unwrap() = Some(State { page, year, month, sel, touched: Instant::now() });
    invalidate();
    OPEN.store(true, Ordering::Release);
}

fn close() {
    OPEN.store(false, Ordering::Release);
    *STATE.lock().unwrap() = None;
    grid::invalidate();
}

// ---------------------------------------------------------------- holidays and events

struct Event {
    name: &'static str,
    /// Public holiday.
    off: bool,
}

/// (day, month, name, public holiday since this year, 0 = working day), Gregorian. 24/11: resolution
/// 28/2026/QH16; 27/7: the 2026 change of the Labour Code, in force from 1 March 2027.
const SOLAR: [(u32, u32, &str, i32); 25] = [
    (1, 1, "Tết Dương lịch", 1),
    (3, 2, "Ngày thành lập Đảng", 0),
    (14, 2, "Lễ Tình nhân", 0),
    (27, 2, "Ngày Thầy thuốc Việt Nam", 0),
    (8, 3, "Quốc tế Phụ nữ", 0),
    (26, 3, "Ngày thành lập Đoàn", 0),
    (30, 4, "Ngày Giải phóng miền Nam", 1),
    (1, 5, "Quốc tế Lao động", 1),
    (7, 5, "Chiến thắng Điện Biên Phủ", 0),
    (19, 5, "Ngày sinh Bác Hồ", 0),
    (1, 6, "Quốc tế Thiếu nhi", 0),
    (21, 6, "Ngày Báo chí Việt Nam", 0),
    (28, 6, "Ngày Gia đình Việt Nam", 0),
    (27, 7, "Ngày Thương binh Liệt sĩ", 2027),
    (19, 8, "Cách mạng tháng Tám", 0),
    (2, 9, "Quốc khánh", 1),
    (10, 10, "Giải phóng Thủ đô", 0),
    (13, 10, "Ngày Doanh nhân Việt Nam", 0),
    (20, 10, "Ngày Phụ nữ Việt Nam", 0),
    (31, 10, "Halloween", 0),
    (20, 11, "Ngày Nhà giáo Việt Nam", 0),
    (24, 11, "Ngày Văn hóa Việt Nam", 2026),
    (22, 12, "Ngày thành lập Quân đội", 0),
    (24, 12, "Đêm Giáng sinh", 0),
    (25, 12, "Giáng sinh", 0),
];

/// (day, month, name, public holiday), lunar.
const LUNAR: [(u8, u8, &str, bool); 12] = [
    (1, 1, "Mùng 1 Tết Nguyên đán", true),
    (2, 1, "Mùng 2 Tết", true),
    (3, 1, "Mùng 3 Tết", true),
    (15, 1, "Rằm tháng Giêng", false),
    (3, 3, "Tết Hàn thực", false),
    (10, 3, "Giỗ Tổ Hùng Vương", true),
    (15, 4, "Lễ Phật đản", false),
    (5, 5, "Tết Đoan ngọ", false),
    (7, 7, "Lễ Thất tịch", false),
    (15, 7, "Lễ Vu Lan", false),
    (15, 8, "Tết Trung thu", false),
    (23, 12, "Ông Công Ông Táo", false),
];

/// Holidays and events of day `jdn`, whose lunar date is `lu`.
fn events(jdn: i64, lu: Lunar) -> Vec<Event> {
    let (y, m, d, _) = lunar::from_jd(jdn);
    let mut out: Vec<Event> = SOLAR.iter().filter(|e| (e.0, e.1) == (d, m)).map(|e| Event { name: e.2, off: e.3 != 0 && y >= e.3 }).collect();
    if !lu.leap {
        out.extend(LUNAR.iter().filter(|e| (e.0, e.1) == (lu.day, lu.month)).map(|e| Event { name: e.2, off: e.3 }));
    }
    // the 12th month has 29 or 30 days: its last day is the one before Tết
    if lu.month == 12 && lu.day >= 29 {
        let n = lu.next(jdn + 1);
        if (n.day, n.month) == (1, 1) {
            out.push(Event { name: "Giao thừa", off: true });
        }
    }
    out
}

fn lunar_of(jdn: i64) -> Lunar {
    let (y, m, d, _) = lunar::from_jd(jdn);
    lunar::from_solar(d, m, y)
}

/// The next `n` events after day `from`.
fn upcoming(from: i64, n: usize) -> Vec<(i64, Event)> {
    let mut out = Vec::new();
    let (mut jdn, mut lu) = (from, lunar_of(from));
    while out.len() < n && jdn < from + 200 {
        jdn += 1;
        lu = lu.next(jdn);
        out.extend(events(jdn, lu).into_iter().map(|e| (jdn, e)));
    }
    out.truncate(n);
    out
}

/// "hôm nay", "ngày mai", "còn 12 ngày", "3 ngày trước".
fn distance(days: i64) -> String {
    match days {
        0 => "hôm nay".into(),
        1 => "ngày mai".into(),
        -1 => "hôm qua".into(),
        d if d > 0 => format!("còn {d} ngày"),
        d => format!("{} ngày trước", -d),
    }
}

// ---------------------------------------------------------------- header

const CLOSE: Rect = (888, 10, 120, 44);
const CLOCK: Rect = (712, 8, 164, 48);
const PREV: Rect = (16, 10, 56, 44);
const NEXT: Rect = (336, 10, 56, 44);
const TODAY: Rect = (404, 10, 130, 44);
/// Below the header.
const TOP: i32 = 66;
const BOTTOM: i32 = SH - 8;

/// `t` in the middle of button `r`.
fn button(c: &mut Canvas, r: Rect, t: &str) {
    c.round_rect(r.0, r.1, r.2, r.3, 10, PANEL2);
    c.text_center(&FONT_22, r.0 + r.2 / 2, r.1 + (r.3 - FONT_22.line_height as i32) / 2, t, WHITE);
}

/// Button with an arrow to the left (`dir` -1) or right (1).
fn arrow(c: &mut Canvas, r: Rect, dir: i32) {
    c.round_rect(r.0, r.1, r.2, r.3, 10, PANEL2);
    let (cx, cy, s) = (r.0 + r.2 / 2, r.1 + r.3 / 2, 11);
    for i in 0..s {
        c.fill(cx + dir * (s / 2 - i), cy - i, 1, 2 * i + 1, WHITE);
    }
}

/// The running clock in the header; `c` has its top left corner at (ox, oy) of the screen.
fn paint_header_clock(c: &mut Canvas, ox: i32, oy: i32) {
    let (x, y, w, h) = CLOCK;
    let (x, y) = (x - ox, y - oy);
    c.fill(x, y, w, h, BG);
    let Some(now) = rules::local_now() else { return };
    clock_text(c, &FONT_30, x, y + 4, &format!("{}:{:02}", hhmm(now), now.rem_euclid(60)), WHITE);
}

// ---------------------------------------------------------------- calendar

const CAL_X: i32 = 16;
const COL_W: i32 = 92;
/// First row of days, under the weekday names.
const CAL_Y: i32 = TOP + 30;

/// First day of the month (Julian day number), its weekday (0 = Monday) and the number of days.
fn month_span(y: i32, m: u32) -> (i64, i64, i64) {
    let first = lunar::jd(1, m as i64, y as i64);
    let next = if m == 12 { lunar::jd(1, 1, y as i64 + 1) } else { lunar::jd(1, m as i64 + 1, y as i64) };
    (first, first.rem_euclid(7), next - first)
}

/// Cell of day `i` (0 = the 1st) of a month starting on weekday `wd` with `n` days.
fn day_cell(i: i64, wd: i64, n: i64) -> Rect {
    let rows = (wd + n + 6) / 7;
    let h = (BOTTOM - CAL_Y) / rows as i32;
    let k = (i + wd) as i32;
    (CAL_X + k % 7 * COL_W, CAL_Y + k / 7 * h, COL_W, h)
}

fn paint_calendar(c: &mut Canvas, s: &State) {
    let now = today().unwrap_or(s.sel);
    arrow(c, PREV, -1);
    arrow(c, NEXT, 1);
    c.text_center(&FONT_30, (PREV.0 + PREV.2 + NEXT.0) / 2, 13, &format!("Tháng {}/{}", s.month, s.year), WHITE);
    button(c, TODAY, "Hôm nay");

    for (i, t) in ["T2", "T3", "T4", "T5", "T6", "T7", "CN"].iter().enumerate() {
        c.text_center(&FONT_16, CAL_X + i as i32 * COL_W + COL_W / 2, TOP + 4, t, if i == 6 { RED } else { MUTED });
    }
    let (first, wd, n) = month_span(s.year, s.month);
    let mut lu = lunar_of(first);
    for i in 0..n {
        let jdn = first + i;
        if i > 0 {
            lu = lu.next(jdn);
        }
        let (x, y, w, h) = day_cell(i, wd, n);
        let (x, y, w, h) = (x + 2, y + 2, w - 4, h - 4);
        let ev = events(jdn, lu);
        let is_today = jdn == now;
        let bg = if is_today { ACCENT } else { PANEL };
        if jdn == s.sel {
            c.round_rect(x, y, w, h, 10, WHITE);
            c.round_rect(x + 3, y + 3, w - 6, h - 6, 8, bg);
        } else {
            c.round_rect(x, y, w, h, 10, bg);
        }
        let red = jdn.rem_euclid(7) == 6 || ev.iter().any(|e| e.off);
        c.text(&FONT_30, x + 10, y + 4, &(i + 1).to_string(), if is_today { BLACK } else if red { RED } else { WHITE });
        if !ev.is_empty() {
            c.disc(x + w - 14, y + 16, 5, if is_today { BLACK } else if ev.iter().any(|e| e.off) { RED } else { AMBER });
        }
        // lunar day; with its month where a lunar month (or the page) starts
        let t = if lu.day == 1 || i == 0 { format!("{}/{}", lu.day, lu.month) } else { lu.day.to_string() };
        let col = if is_today { BLACK } else if lu.day == 1 || lu.day == 15 { AMBER } else { MUTED };
        c.text(&FONT_16, x + w - 10 - FONT_16.text_width(&t), y + h - 6 - FONT_16.line_height as i32, &t, col);
    }
    paint_day(c, s.sel, now);
}

/// The chosen day, right of the month.
fn paint_day(c: &mut Canvas, sel: i64, now: i64) {
    let (x, y, w, h) = (672, TOP, SW - 672 - 16, BOTTOM - TOP);
    c.round_rect(x, y, w, h, 14, PANEL);
    let (x, w) = (x + 18, w - 36);
    let (yy, m, d, wd) = lunar::from_jd(sel);
    let lu = lunar_of(sel);
    let mut ty = y + 12;
    c.text(&FONT_22, x, ty, WEEKDAY[wd as usize], WHITE);
    let dist = distance(sel - now);
    c.text(&FONT_16, x + w - FONT_16.text_width(&dist), ty + 6, &dist, MUTED);
    ty += 26;
    let dw = c.text(&FONT_72, x, ty, &d.to_string(), WHITE);
    c.text(&FONT_22, x + dw + 14, ty + 22, &format!("Tháng {m}"), WHITE);
    c.text(&FONT_22, x + dw + 14, ty + 50, &yy.to_string(), MUTED);
    ty += 96;
    let special = match lu.day {
        1 => ", mùng 1",
        15 => ", ngày rằm",
        _ => "",
    };
    let t = format!("Âm lịch {}/{}{}{special}", lu.day, lu.month, if lu.leap { " nhuận" } else { "" });
    c.text(&FONT_22, x, ty, &fit(&FONT_22, &t, w), AMBER);
    ty += 32;
    for t in [format!("Ngày {}, tháng {}", lunar::day_name(sel), lu.month_name()), format!("Năm {}", lu.year_name())] {
        c.text(&FONT_16, x, ty, &fit(&FONT_16, &t, w), MUTED);
        ty += 22;
    }
    ty += 8;
    c.fill(x, ty, w, 1, PANEL2);
    ty += 10;
    let ev = events(sel, lu);
    if ev.is_empty() {
        c.text(&FONT_16, x, ty, "Không có ngày lễ, sự kiện", MUTED);
        ty += 24;
    }
    for e in &ev {
        for l in wrap(&FONT_22, e.name, w, 2) {
            c.text(&FONT_22, x, ty, &l, if e.off { RED } else { WHITE });
            ty += 28;
        }
        if e.off {
            c.text(&FONT_16, x, ty, "Ngày nghỉ lễ", MUTED);
            ty += 24;
        }
    }
    ty += 8;
    c.fill(x, ty, w, 1, PANEL2);
    ty += 10;
    c.text(&FONT_16, x, ty, "Sắp tới", MUTED);
    ty += 26;
    let rows = ((y + h - 6 - ty) / 46).max(0) as usize;
    for (jdn, e) in upcoming(sel.max(now), rows.min(5)) {
        let (_, m, d, wd) = lunar::from_jd(jdn);
        c.text(&FONT_16, x, ty, &fit(&FONT_16, e.name, w), if e.off { RED } else { WHITE });
        c.text(&FONT_16, x, ty + 20, &format!("{}, {d}/{m}, {}", WEEKDAY[wd as usize], distance(jdn - now)), MUTED);
        ty += 46;
    }
}

// ---------------------------------------------------------------- weather

const LIST: Rect = (600, TOP, SW - 600 - 16, BOTTOM - TOP);
const RAIN: u16 = rgb(90, 170, 255);

fn list_row(i: usize) -> Rect {
    let h = (LIST.3 - 12) / weather::DAYS as i32;
    (LIST.0 + 6, LIST.1 + 6 + i as i32 * h, LIST.2 - 12, h)
}

fn jdn_of(d: &weather::Day) -> i64 {
    lunar::jd(d.date.2 as i64, d.date.1 as i64, d.date.0 as i64)
}

/// Index in `w.days` of the first day still to show: after midnight, until the next answer, the
/// first one is yesterday.
fn first_day(w: &weather::Wx, now: i64) -> usize {
    w.days.iter().position(|d| jdn_of(d) >= now).unwrap_or(0)
}

fn paint_weather(c: &mut Canvas, s: &State) {
    c.text(&FONT_30, 24, 13, "Thời tiết", WHITE);
    let now = today().unwrap_or(0);
    let err = weather::error();
    let w = weather::get().filter(|w| !w.days.is_empty());
    let Some(w) = w else {
        let msg = if grid::coords().is_none() {
            "Chưa đặt vị trí. Nhập toạ độ nhà trên trang web.".to_string()
        } else if err.is_empty() {
            "Đang lấy thời tiết…".to_string()
        } else {
            err
        };
        for (i, l) in wrap(&FONT_22, &msg, SW - 160, 6).iter().enumerate() {
            c.text_center(&FONT_22, SW / 2, 240 + i as i32 * 32, l, MUTED);
        }
        return;
    };
    c.text(&FONT_16, 180, 25, &format!("Cập nhật {}, nguồn Open-Meteo", weather::taken(&w)), if err.is_empty() && !w.old { MUTED } else { AMBER });
    let start = first_day(&w, now);
    let sel = w.days.iter().position(|d| jdn_of(d) == s.sel).unwrap_or(start);
    paint_forecast_day(c, &w, sel, now);

    // the days
    c.round_rect(LIST.0, LIST.1, LIST.2, LIST.3, 14, PANEL);
    let shown = &w.days[start..];
    let lo = shown.iter().map(|d| d.lo).fold(f32::MAX, f32::min);
    let hi = shown.iter().map(|d| d.hi).fold(f32::MIN, f32::max);
    let span = (hi - lo).max(1.0);
    for (i, d) in shown.iter().enumerate() {
        let (x, y, rw, h) = list_row(i);
        let on = start + i == sel;
        let bg = if on { PANEL2 } else { PANEL };
        if on {
            c.round_rect(x, y, rw, h, 10, bg);
        }
        let jdn = jdn_of(d);
        let wd = lunar::from_jd(jdn).3;
        c.text(&FONT_22, x + 12, y + 6, if jdn == now { "Hôm nay" } else { WEEKDAY[wd as usize] }, WHITE);
        c.text(&FONT_16, x + 12, y + 34, &format!("{}/{}", d.date.2, d.date.1), MUTED);
        wx_icon(c, x + 146, y + h / 2, 44, d.code, true, bg);
        let mid = y + (h - FONT_16.line_height as i32) / 2;
        c.text(&FONT_16, x + 176, mid, &format!("{}%", d.rain), if d.rain > 0 { RAIN } else { MUTED });
        let ty = y + (h - FONT_22.line_height as i32) / 2;
        let lt = deg(d.lo);
        c.text(&FONT_22, x + 260 - FONT_22.text_width(&lt), ty, &lt, MUTED);
        c.text(&FONT_22, x + rw - 8 - FONT_22.text_width(&deg(d.hi)), ty, &deg(d.hi), WHITE);
        // low to high, on the scale of all the days
        let (bx, bw) = (x + 268, rw - 268 - 56);
        let (a, b) = (((d.lo - lo) / span * bw as f32) as i32, ((d.hi - lo) / span * bw as f32) as i32);
        c.round_rect(bx, y + h / 2 - 3, bw, 6, 3, BG);
        c.round_rect(bx + a, y + h / 2 - 3, (b - a).max(6), 6, 3, AMBER);
    }
}

/// Day `i` of the forecast in the left card: the sky, the figures, the hours.
fn paint_forecast_day(c: &mut Canvas, w: &weather::Wx, i: usize, now: i64) {
    let d = &w.days[i];
    let jdn = jdn_of(d);
    let is_today = jdn == now;
    let (x, y, cw, h) = (16, TOP, LIST.0 - 12 - 16, BOTTOM - TOP);
    c.round_rect(x, y, cw, h, 14, PANEL);
    let (x, cw) = (x + 18, cw - 36);
    let wd = WEEKDAY[lunar::from_jd(jdn).3 as usize];
    let date = format!("{}/{}", d.date.2, d.date.1);
    let title = if now == 0 {
        format!("{wd} {date}")
    } else if is_today { format!("Bây giờ, {wd} {date}") } else { format!("{wd} {date}, {}", distance(jdn - now)) };
    c.text(&FONT_22, x, y + 12, &title, MUTED);

    // today: the sky now; another day: its worst sky and its high
    let (code, day, temp) = if is_today { (w.code, w.day, w.temp) } else { (d.code, true, d.hi) };
    wx_icon(c, x + 56, y + 104, 112, code, day, PANEL);
    let tw = c.text(&FONT_72, x + 128, y + 46, &deg(temp), WHITE);
    let tx = x + 128 + tw + 18;
    c.text(&FONT_30, tx, y + 58, &fit(&FONT_30, weather::describe(code), x + cw - tx), WHITE);
    let sub = if is_today && w.old {
        ["Theo dự báo, chưa có".to_string(), "số đo mới".to_string()]
    } else if is_today {
        [format!("Cảm giác {}, độ ẩm {}%", deg(w.feels), w.hum), format!("Gió {} km/h", w.wind.round() as i32)]
    } else {
        [format!("Thấp nhất {}", deg(d.lo)), String::new()]
    };
    for (k, l) in sub.iter().enumerate() {
        c.text(&FONT_16, tx, y + 100 + k as i32 * 21, &fit(&FONT_16, l, x + cw - tx), MUTED);
    }

    let hm = |m: u16| format!("{:02}:{:02}", m / 60, m % 60);
    let uv = match d.uv.round() as i32 {
        ..=2 => "thấp",
        3..=5 => "vừa",
        6..=7 => "cao",
        8..=10 => "rất cao",
        _ => "cực cao",
    };
    let mm = if d.mm >= 0.05 { format!(", {:.1} mm", d.mm).replace('.', ",") } else { String::new() };
    let cells = [
        ("Cao, thấp", format!("{}, {}", deg(d.hi), deg(d.lo))),
        ("Khả năng mưa", format!("{}%{mm}", d.rain)),
        ("Gió mạnh nhất", format!("{} km/h", d.wind.round() as i32)),
        ("Tia UV", format!("{}, {uv}", d.uv.round() as i32)),
        ("Mặt trời mọc", hm(d.sun.0)),
        ("Mặt trời lặn", hm(d.sun.1)),
    ];
    for (k, (label, v)) in cells.iter().enumerate() {
        let (cx, cy) = (x + (k as i32 % 3) * (cw / 3), y + 182 + (k as i32 / 3) * 64);
        c.text(&FONT_16, cx, cy, label, MUTED);
        c.text(&FONT_22, cx, cy + 21, &fit(&FONT_22, v, cw / 3 - 8), WHITE);
    }

    // every other hour of the day; the current one is lit
    let hy = y + 318;
    c.fill(x, hy, cw, 1, PANEL2);
    c.text(&FONT_16, x, hy + 10, "Theo giờ (nhiệt độ, khả năng mưa)", MUTED);
    let hours = w.hours.get(i * 24..(i + 1) * 24).unwrap_or(&[]);
    if hours.is_empty() {
        return;
    }
    let cur = rules::local_now().filter(|_| is_today).map(|t| (t.rem_euclid(86_400) / 7200) as usize);
    let colw = cw / 12;
    for k in 0..12 {
        let o = &hours[k * 2];
        let hx = x + k as i32 * colw;
        let bg = if cur == Some(k) { PANEL2 } else { PANEL };
        c.round_rect(hx + 1, hy + 38, colw - 2, y + h - 10 - hy - 38, 8, bg);
        let cx = hx + colw / 2;
        let min = k as u16 * 120;
        c.text_center(&FONT_16, cx, hy + 44, &format!("{}h", k * 2), MUTED);
        wx_icon(c, cx, hy + 86, 36, o.code, (d.sun.0..d.sun.1).contains(&min), bg);
        c.text_center(&FONT_16, cx + 2, hy + 112, &deg(o.temp), WHITE);
        // rain chance: a bar over its figure
        let bh = 28 * o.rain as i32 / 100;
        c.fill(cx - 7, hy + 168 - bh, 14, bh, RAIN);
        c.text_center(&FONT_16, cx, hy + 172, &format!("{}%", o.rain), if o.rain > 0 { RAIN } else { MUTED });
    }
}

// ---------------------------------------------------------------- screen

/// The open page (web preview, and off-screen for the real one).
pub fn paint(c: &mut Canvas) {
    let Some(s) = *STATE.lock().unwrap() else { return };
    let (w, h) = (c.w, c.h);
    c.fill(0, 0, w, h, BG);
    match s.page {
        Page::Calendar => paint_calendar(c, &s),
        Page::Weather => paint_weather(c, &s),
    }
    paint_header_clock(c, 0, 0);
    button(c, CLOSE, "Đóng");
}

fn blit(r: Rect, px: &[u16]) {
    lcd::with(|s| {
        s.canvas().blit(r.0, r.1, r.2, r.3, px);
        s.flush(r.0, r.1, r.2, r.3);
    });
}

/// Main loop: draw what changed. False = no page is open, the grid draws.
pub fn draw() -> bool {
    let Some(s) = *STATE.lock().unwrap() else { return false };
    if s.touched.elapsed() > IDLE {
        close();
        return false;
    }
    let now = rules::local_now().unwrap_or(0);
    let mut h = DefaultHasher::new();
    (s.page, s.year, s.month, s.sel, today()).hash(&mut h);
    if s.page == Page::Weather {
        // the lit hour moves every two hours
        (weather::gen(), grid::coords().is_some(), now / 3600).hash(&mut h);
    }
    let key = h.finish();
    let shown = SHOWN.lock().unwrap().replace((key, now));
    if shown.map(|s| s.0) != Some(key) {
        let mut px = vec![BG; (SW * SH) as usize]; // PSRAM
        paint(&mut Canvas { px: &mut px, w: SW, h: SH });
        blit((0, 0, SW, SH), &px);
    } else if shown != Some((key, now)) {
        let (x, y, w, h) = CLOCK;
        let mut px = vec![BG; (w * h) as usize];
        paint_header_clock(&mut Canvas { px: &mut px, w, h }, x, y);
        blit(CLOCK, &px);
    }
    true
}

// ---------------------------------------------------------------- touch

fn turn(s: &mut State, dir: i32) {
    let k = s.year * 12 + s.month as i32 - 1 + dir;
    // the lunar algorithm is made for these years
    if !(1900 * 12..2100 * 12).contains(&k) {
        return;
    }
    (s.year, s.month) = (k.div_euclid(12), k.rem_euclid(12) as u32 + 1);
}

/// Tap at (x, y). False = no page is open, the tap is for the grid.
pub fn tap(x: i32, y: i32) -> bool {
    let mut g = STATE.lock().unwrap();
    let Some(s) = g.as_mut() else { return false };
    s.touched = Instant::now();
    // the buttons reach up to the screen edge
    let hit = |r: Rect| inside(x, y, (r.0 - 8, 0, r.2 + 16, TOP));
    if hit(CLOSE) {
        drop(g);
        close();
        return true;
    }
    match s.page {
        Page::Calendar => {
            if hit(PREV) {
                turn(s, -1);
            } else if hit(NEXT) {
                turn(s, 1);
            } else if hit(TODAY) {
                if let Some(t) = today() {
                    s.sel = t;
                    (s.year, s.month, ..) = lunar::from_jd(t);
                }
            } else {
                let (first, wd, n) = month_span(s.year, s.month);
                if let Some(i) = (0..n).find(|&i| inside(x, y, day_cell(i, wd, n))) {
                    s.sel = first + i;
                }
            }
        }
        Page::Weather => {
            if let Some(w) = weather::get() {
                let start = first_day(&w, today().unwrap_or(0));
                if let Some(d) = w.days.iter().skip(start).enumerate().find(|(i, _)| inside(x, y, list_row(*i))).map(|(_, d)| d) {
                    s.sel = jdn_of(d);
                }
            }
        }
    }
    true
}

/// Horizontal swipe: next (`dir` > 0) or previous month.
pub fn swipe(dir: i32) {
    if let Some(s) = STATE.lock().unwrap().as_mut() {
        s.touched = Instant::now();
        if s.page == Page::Calendar {
            turn(s, dir);
        }
    }
}
