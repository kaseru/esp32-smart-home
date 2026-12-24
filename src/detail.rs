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

use crate::gfx::*;
use crate::grid::{self, clock_text, deg, fit, hhmm, inside, sky_icon, wrap, SH, SW, WEEKDAY};
use crate::lunar::{self, Lunar};
use crate::theme::{with_skin, Skin};
use crate::{air, lcd, market, quotes, rules, weather};

type Rect = (i32, i32, i32, i32);

/// Nobody touches the page for this long: back to the grid and the camera.
const IDLE: Duration = Duration::from_secs(120);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Page {
    Calendar,
    Weather,
    /// Stock prices, exchange rates, gold and silver, crypto (quotes.rs).
    Shares,
    Rates,
    Metals,
    Coins,
}

#[derive(Clone, Copy)]
struct State {
    page: Page,
    /// Month on the calendar.
    year: i32,
    month: u32,
    /// Chosen day (Julian day number); on the page of the shares the place in the list.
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

/// The open page and what is chosen on it, for the checks of tools/gridsim.
#[allow(dead_code)]
pub fn shown() -> Option<(Page, i64)> {
    is_open().then(|| STATE.lock().unwrap().as_ref().map(|s| (s.page, s.sel)))?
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
    let sel = if page == Page::Shares { 0 } else { sel };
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
fn button(c: &mut Canvas, k: &Skin, r: Rect, t: &str) {
    c.round_rect(r.0, r.1, r.2, r.3, k.radius * 5 / 7, k.btn);
    c.text_center(&k.text, r.0 + r.2 / 2, r.1 + (r.3 - k.text.line_height as i32) / 2, t, k.fg);
}

/// Button with an arrow to the left (`dir` -1) or right (1).
fn arrow(c: &mut Canvas, k: &Skin, r: Rect, dir: i32) {
    c.round_rect(r.0, r.1, r.2, r.3, k.radius * 5 / 7, k.btn);
    c.triangle_side(r.0 + r.2 / 2, r.1 + r.3 / 2, 11, dir, k.fg);
}

/// The running clock in the header; `c` has its top left corner at (ox, oy) of the screen.
fn paint_header_clock(c: &mut Canvas, k: &Skin, ox: i32, oy: i32) {
    let (x, y, w, h) = CLOCK;
    let (x, y) = (x - ox, y - oy);
    c.fill(x, y, w, h, k.bg);
    let Some(now) = rules::local_now() else { return };
    clock_text(c, &k.title, x, y + 4, &format!("{}:{:02}", hhmm(now), now.rem_euclid(60)), k.fg);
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

fn paint_calendar(c: &mut Canvas, k: &Skin, s: &State) {
    let now = today().unwrap_or(s.sel);
    arrow(c, k, PREV, -1);
    arrow(c, k, NEXT, 1);
    c.text_center(&k.title, (PREV.0 + PREV.2 + NEXT.0) / 2, 13, &format!("Tháng {}/{}", s.month, s.year), k.fg);
    button(c, k, TODAY, "Hôm nay");

    for (i, t) in ["T2", "T3", "T4", "T5", "T6", "T7", "CN"].iter().enumerate() {
        c.text_center(&k.small, CAL_X + i as i32 * COL_W + COL_W / 2, TOP + 4, t, if i == 6 { k.red } else { k.muted });
    }
    let cr = k.radius * 5 / 7;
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
        let bg = if is_today { k.today[0] } else { k.card };
        if jdn == s.sel {
            c.round_rect(x, y, w, h, cr, k.fg);
            if k.theme.is_some() {
                // today is as light as the ring: a gap between them
                c.round_rect(x + 2, y + 2, w - 4, h - 4, cr - 2, k.bg);
                c.round_rect(x + 4, y + 4, w - 8, h - 8, cr - 4, bg);
            } else {
                c.round_rect(x + 3, y + 3, w - 6, h - 6, cr - 2, bg);
            }
        } else {
            c.round_rect(x, y, w, h, cr, bg);
        }
        let red = jdn.rem_euclid(7) == 6 || ev.iter().any(|e| e.off);
        c.text(&k.title, x + 10, y + 4, &(i + 1).to_string(), if is_today { k.today[1] } else if red { k.red } else { k.fg });
        if !ev.is_empty() {
            c.disc(x + w - 14, y + 16, 5, if is_today { k.today[1] } else if ev.iter().any(|e| e.off) { k.red } else { k.event });
        }
        // lunar day; with its month where a lunar month (or the page) starts
        let t = if lu.day == 1 || i == 0 { format!("{}/{}", lu.day, lu.month) } else { lu.day.to_string() };
        let col = if is_today { k.today[2] } else if lu.day == 1 || lu.day == 15 { k.lunar } else { k.muted };
        c.text(&k.small, x + w - 10 - k.small.text_width(&t), y + h - 6 - k.small.line_height as i32, &t, col);
    }
    paint_day(c, k, s.sel, now);
}

/// The chosen day, right of the month.
fn paint_day(c: &mut Canvas, k: &Skin, sel: i64, now: i64) {
    let (x, y, w, h) = (672, TOP, SW - 672 - 16, BOTTOM - TOP);
    c.round_rect(x, y, w, h, k.radius, k.card);
    let (x, w) = (x + 18, w - 36);
    let (yy, m, d, wd) = lunar::from_jd(sel);
    let lu = lunar_of(sel);
    let mut ty = y + 12;
    c.text(&k.text, x, ty, WEEKDAY[wd as usize], k.fg);
    let dist = distance(sel - now);
    c.text(&k.small, x + w - k.small.text_width(&dist), ty + 6, &dist, k.muted);
    ty += 26;
    let dw = c.text(&k.huge, x, ty, &d.to_string(), k.fg);
    c.text(&k.text, x + dw + 14, ty + 22, &format!("Tháng {m}"), k.fg);
    c.text(&k.text, x + dw + 14, ty + 50, &yy.to_string(), k.muted);
    ty += 96;
    let special = match lu.day {
        1 => ", mùng 1",
        15 => ", ngày rằm",
        _ => "",
    };
    let t = format!("Âm lịch {}/{}{}{special}", lu.day, lu.month, if lu.leap { " nhuận" } else { "" });
    c.text(&k.text, x, ty, &fit(&k.text, &t, w), k.lunar);
    ty += 32;
    for t in [format!("Ngày {}, tháng {}", lunar::day_name(sel), lu.month_name()), format!("Năm {}", lu.year_name())] {
        c.text(&k.small, x, ty, &fit(&k.small, &t, w), k.muted);
        ty += 22;
    }
    ty += 8;
    c.fill(x, ty, w, 1, k.btn);
    ty += 10;
    let ev = events(sel, lu);
    if ev.is_empty() {
        c.text(&k.small, x, ty, "Không có ngày lễ, sự kiện", k.muted);
        ty += 24;
    }
    for e in &ev {
        for l in wrap(&k.text, e.name, w, 2) {
            c.text(&k.text, x, ty, &l, if e.off { k.red } else { k.fg });
            ty += 28;
        }
        if e.off {
            c.text(&k.small, x, ty, "Ngày nghỉ lễ", k.muted);
            ty += 24;
        }
    }
    ty += 8;
    c.fill(x, ty, w, 1, k.btn);
    ty += 10;
    c.text(&k.small, x, ty, "Sắp tới", k.muted);
    ty += 26;
    let rows = ((y + h - 6 - ty) / 46).max(0) as usize;
    for (jdn, e) in upcoming(sel.max(now), rows.min(5)) {
        let (_, m, d, wd) = lunar::from_jd(jdn);
        c.text(&k.small, x, ty, &fit(&k.small, e.name, w), if e.off { k.red } else { k.fg });
        c.text(&k.small, x, ty + 20, &format!("{}, {d}/{m}, {}", WEEKDAY[wd as usize], distance(jdn - now)), k.muted);
        ty += 46;
    }
}

// ---------------------------------------------------------------- weather

const LIST: Rect = (600, TOP, SW - 600 - 16, BOTTOM - TOP);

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

fn paint_weather(c: &mut Canvas, k: &Skin, s: &State) {
    c.text(&k.title, 24, 13, "Thời tiết", k.fg);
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
        for (i, l) in wrap(&k.text, &msg, SW - 160, 6).iter().enumerate() {
            c.text_center(&k.text, SW / 2, 240 + i as i32 * 32, l, k.muted);
        }
        return;
    };
    c.text(&k.small, 180, 25, &format!("Cập nhật {}, nguồn Open-Meteo{}", weather::taken(&w), if air::now().is_some() { ". AQI: dự báo CAMS" } else { "" }), if err.is_empty() && !w.old { k.muted } else { k.stale });
    let start = first_day(&w, now);
    let sel = w.days.iter().position(|d| jdn_of(d) == s.sel).unwrap_or(start);
    paint_forecast_day(c, k, &w, sel, now);

    // the days
    c.round_rect(LIST.0, LIST.1, LIST.2, LIST.3, k.radius, k.card);
    let shown = &w.days[start..];
    let lo = shown.iter().map(|d| d.lo).fold(f32::MAX, f32::min);
    let hi = shown.iter().map(|d| d.hi).fold(f32::MIN, f32::max);
    let span = (hi - lo).max(1.0);
    for (i, d) in shown.iter().enumerate() {
        let (x, y, rw, h) = list_row(i);
        let on = start + i == sel;
        let bg = if on { k.btn } else { k.card };
        if on {
            c.round_rect(x, y, rw, h, k.radius * 5 / 7, bg);
        }
        let jdn = jdn_of(d);
        let wd = lunar::from_jd(jdn).3;
        c.text(&k.text, x + 12, y + 6, if jdn == now { "Hôm nay" } else { WEEKDAY[wd as usize] }, k.fg);
        c.text(&k.small, x + 12, y + 34, &format!("{}/{}", d.date.2, d.date.1), k.muted);
        sky_icon(c, k, x + 146, y + h / 2, 44, d.code, true, bg);
        let mid = y + (h - k.small.line_height as i32) / 2;
        c.text(&k.small, x + 176, mid, &format!("{}%", d.rain), if d.rain > 0 { k.rain } else { k.muted });
        let ty = y + (h - k.text.line_height as i32) / 2;
        let lt = deg(d.lo);
        c.text(&k.text, x + 260 - k.text.text_width(&lt), ty, &lt, k.muted);
        c.text(&k.text, x + rw - 8 - k.text.text_width(&deg(d.hi)), ty, &deg(d.hi), k.fg);
        // low to high, on the scale of all the days
        let (bx, bw) = (x + 268, rw - 268 - 56);
        let (a, b) = (((d.lo - lo) / span * bw as f32) as i32, ((d.hi - lo) / span * bw as f32) as i32);
        c.round_rect(bx, y + h / 2 - 3, bw, 6, 3, k.bg);
        c.round_rect(bx + a, y + h / 2 - 3, (b - a).max(6), 6, 3, k.range);
    }
}

/// Day `i` of the forecast in the left card: the sky, the figures, the hours.
fn paint_forecast_day(c: &mut Canvas, k: &Skin, w: &weather::Wx, i: usize, now: i64) {
    let d = &w.days[i];
    let jdn = jdn_of(d);
    let is_today = jdn == now;
    let (x, y, cw, h) = (16, TOP, LIST.0 - 12 - 16, BOTTOM - TOP);
    c.round_rect(x, y, cw, h, k.radius, k.card);
    let (x, cw) = (x + 18, cw - 36);
    let wd = WEEKDAY[lunar::from_jd(jdn).3 as usize];
    let date = format!("{}/{}", d.date.2, d.date.1);
    let title = if now == 0 {
        format!("{wd} {date}")
    } else if is_today { format!("Bây giờ, {wd} {date}") } else { format!("{wd} {date}, {}", distance(jdn - now)) };
    c.text(&k.text, x, y + 12, &title, k.muted);

    // today: the sky now; another day: its worst sky and its high
    let (code, day, temp) = if is_today { (w.code, w.day, w.temp) } else { (d.code, true, d.hi) };
    sky_icon(c, k, x + 56, y + 104, 112, code, day, k.card);
    let tw = c.text(&k.huge, x + 128, y + 46, &deg(temp), k.fg);
    let tx = x + 128 + tw + 18;
    c.text(&k.title, tx, y + 58, &fit(&k.title, weather::describe(code), x + cw - tx), k.fg);
    let sub = if is_today && w.old {
        ["Theo dự báo, chưa có".to_string(), "số đo mới".to_string()]
    } else if is_today {
        [format!("Cảm giác {}, độ ẩm {}%", deg(w.feels), w.hum), format!("Gió {} km/h", w.wind.round() as i32)]
    } else {
        [format!("Thấp nhất {}", deg(d.lo)), String::new()]
    };
    for (i, l) in sub.iter().enumerate() {
        c.text(&k.small, tx, y + 100 + i as i32 * 21, &fit(&k.small, l, x + cw - tx), k.muted);
    }
    if let Some(q) = air::now().filter(|_| is_today) {
        let t = q.fitting(|t| k.small.text_width(t) <= x + cw - tx - quotes::FACE);
        quotes::air(c, &k.small, tx, y + 146 + k.small.ascent as i32, q.level(), &t, k.air[q.level()]);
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
    for (i, (label, v)) in cells.iter().enumerate() {
        let (cx, cy) = (x + (i as i32 % 3) * (cw / 3), y + 182 + (i as i32 / 3) * 64);
        c.text(&k.small, cx, cy, label, k.muted);
        c.text(&k.text, cx, cy + 21, &fit(&k.text, v, cw / 3 - 8), k.fg);
    }

    // every other hour of the day; the current one is lit
    let hy = y + 318;
    c.fill(x, hy, cw, 1, k.btn);
    // with the air quality the parts of an hour move closer: label, sky, temperature, rain bar and figure
    let air = air::day((jdn - 2_440_588) * 86_400);
    let (dy, bar) = if air.is_some() { ([40, 78, 97, 143, 145], 24) } else { ([44, 86, 112, 168, 172], 28) };
    c.text(&k.small, x, hy + 10, if air.is_some() { "Theo giờ (nhiệt độ, khả năng mưa, AQI)" } else { "Theo giờ (nhiệt độ, khả năng mưa)" }, k.muted);
    let hours = w.hours.get(i * 24..(i + 1) * 24).unwrap_or(&[]);
    if hours.is_empty() {
        return;
    }
    let cur = rules::local_now().filter(|_| is_today).map(|t| (t.rem_euclid(86_400) / 7200) as usize);
    let colw = cw / 12;
    for two in 0..12 {
        let o = &hours[two * 2];
        let hx = x + two as i32 * colw;
        let bg = if cur == Some(two) { k.btn } else { k.card };
        c.round_rect(hx + 1, hy + 38, colw - 2, y + h - 10 - hy - 38, 8, bg);
        let cx = hx + colw / 2;
        let min = two as u16 * 120;
        c.text_center(&k.small, cx, hy + dy[0], &format!("{}h", two * 2), k.muted);
        sky_icon(c, k, cx, hy + dy[1], 36, o.code, (d.sun.0..d.sun.1).contains(&min), bg);
        c.text_center(&k.small, cx + 2, hy + dy[2], &deg(o.temp), k.fg);
        // rain chance: a bar over its figure
        let bh = bar * o.rain as i32 / 100;
        c.round_rect(cx - 7, hy + dy[3] - bh, 14, bh, if k.theme.is_some() { 5 } else { 0 }, k.bar);
        c.text_center(&k.small, cx, hy + dy[4], &format!("{}%", o.rain), if o.rain > 0 { k.rain } else { k.muted });
        if let Some(q) = air.and_then(|a| a[two * 2]) {
            c.text_center(&k.small, cx, hy + 167, &q.aqi.to_string(), k.air[q.level()]);
        }
    }
}

// ---------------------------------------------------------------- screen

/// The open page (web preview, and off-screen for the real one).
pub fn paint(c: &mut Canvas) {
    let Some(s) = *STATE.lock().unwrap() else { return };
    let (w, h) = (c.w, c.h);
    with_skin(|k| {
        c.fill(0, 0, w, h, k.bg);
        match s.page {
            Page::Calendar => paint_calendar(c, k, &s),
            Page::Weather => paint_weather(c, k, &s),
            Page::Shares => quotes::paint_shares(c, k, &grid::codes("stk"), s.sel as usize),
            Page::Rates => quotes::paint_rates(c, k, &grid::codes("fx")),
            Page::Metals => quotes::paint_metals(c, k, &grid::codes("fx")),
            Page::Coins => quotes::paint_coins(c, k, &grid::codes("fx")),
        }
        paint_header_clock(c, k, 0, 0);
        button(c, k, CLOSE, "Đóng");
    });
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
    (s.page, s.year, s.month, s.sel, today(), grid::gen()).hash(&mut h);
    if s.page == Page::Weather {
        // the lit hour moves every two hours
        (air::key(), weather::gen(), grid::coords().is_some(), now / 3600).hash(&mut h);
    }
    match s.page {
        Page::Shares => market::key("stk").hash(&mut h),
        Page::Rates | Page::Metals | Page::Coins => market::key("fx").hash(&mut h),
        _ => {}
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
        with_skin(|k| paint_header_clock(&mut Canvas { px: &mut px, w, h }, k, x, y));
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
        Page::Shares | Page::Rates | Page::Metals | Page::Coins => {
            if hit(quotes::TABS[0]) {
                (s.page, s.sel) = (Page::Shares, 0);
            } else if hit(quotes::TABS[1]) {
                s.page = Page::Rates;
            } else if hit(quotes::TABS[2]) {
                s.page = Page::Metals;
            } else if hit(quotes::TABS[3]) {
                s.page = Page::Coins;
            } else if s.page == Page::Shares {
                if let Some(i) = (0..grid::codes("stk").len()).find(|i| inside(x, y, quotes::share_row(*i))) {
                    s.sel = i as i64;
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
