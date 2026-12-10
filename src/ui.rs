//! On-screen UI: status screen (no video), widget button bar, toast + sensor overlay.

use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::board::*;
use crate::buttons::BTN_COUNT;
use crate::cam::{self, CamState, CAM_VIEW_H};
use crate::font::{FONT_16, FONT_22};
use crate::gfx::*;
use crate::tuya;
use crate::widgets::{self, Act, Kind, Widget};
use crate::{battery, config, lcd, net, sysmon, web};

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

/// Long press on the middle button: show / hide the CPU / RAM / temperature panel.
pub fn toggle_stats() {
    SHOW_STATS.fetch_xor(true, Ordering::Relaxed);
}

fn draw_stats(c: &mut Canvas) {
    let m = sysmon::get();
    let mut lines = vec![
        format!("CPU {}% · {}%", m.cpu[0], m.cpu[1]),
        format!("RAM {}K/{}K", m.ram_free >> 10, m.ram_total >> 10),
        format!("PSRAM {:.1}M trống", m.psram_free as f32 / 1_048_576.0),
        if m.temp_c.is_nan() { "Nhiệt độ –".to_string() } else { format!("Nhiệt độ {:.0}°C", m.temp_c) },
        format!("Wi-Fi {} dBm", net::rssi()),
        format!("Video {:.1} fps", cam::fps()),
    ];
    let b = battery::get();
    if b.present {
        lines.push(match b.mv {
            mv if mv > 0 => format!("Pin {}% · {:.2} V", b.level, mv as f32 / 1000.0),
            _ => format!("Pin {}%", b.level),
        });
    }
    let w = lines.iter().map(|l| FONT_16.text_width(l)).max().unwrap_or(0) + 16;
    let (x, y, h) = (LCD_W - w - 6, 6, lines.len() as i32 * 19 + 10);
    c.round_rect(x, y, w, h, 8, BG);
    for (i, l) in lines.iter().enumerate() {
        let col = match i {
            0 if m.cpu[0] > 90 || m.cpu[1] > 90 => AMBER,
            1 if m.ram_free < 20 * 1024 => RED,
            3 if !m.temp_c.is_nan() && m.temp_c > 70.0 => RED,
            6 if !b.charging && b.level <= battery::LOW_LEVEL => RED,
            _ => WHITE,
        };
        c.text(&FONT_16, x + 8, y + 5 + i as i32 * 19, l, col);
    }
}

pub fn toast(msg: &str, col: u16, ms: u64) {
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
    draw_battery(c, LCD_W - 6, 7);
}

/// iOS-style battery: 44x20 body with the % inside (and a bolt while charging), right-aligned
/// to `right`, vertically centred on the 24 px line starting at `y`.
fn battery_icon_text(c: &mut Canvas, right: i32, y: i32, b: &battery::Battery, col: u16, bg: u16) {
    let (bw, bh) = (BAT_W, 20);
    let bx = right - bw - 2;
    let by = y - 1;
    c.round_rect(bx, by, bw, bh, 6, col);
    c.round_rect(bx + 1, by + 1, bw - 2, bh - 2, 5, bg);
    c.fill(bx + bw, by + 6, 2, bh - 12, col);
    let fill = ((bw - 4) * b.level as i32 / 100).max(if b.level > 0 { 1 } else { 0 });
    c.round_rect(bx + 2, by + 2, fill, bh - 4, 4, col);
    let fg = if b.level >= 50 { bg } else { WHITE };
    let t = b.level.to_string();
    let tw = FONT_16.text_width(&t);
    let bolt_w = if b.charging { 9 } else { 0 };
    let tx = bx + (bw - tw - bolt_w) / 2 + bolt_w;
    c.text(&FONT_16, tx, by + 1, &t, fg);
    if b.charging {
        // lightning bolt 7x12, rows of (x offset, width)
        const BOLT: [(i32, i32); 12] = [(4, 3), (3, 3), (3, 3), (2, 3), (2, 3), (1, 5), (1, 5), (3, 3), (2, 3), (2, 2), (1, 2), (1, 2)];
        let (x0, y0) = (tx - 9, by + 4);
        for (j, (dx, w)) in BOLT.iter().enumerate() {
            c.fill(x0 + dx, y0 + j as i32, *w, 1, fg);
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
    c.fill(x, y + 17, 16, 2, fg); // floor
    c.fill(x + 1, y, 14, 17, fg); // frame
    c.fill(x + 3, y + 2, 10, 15, bg); // doorway
    if open {
        c.fill(x + 3, y + 3, 4, 14, fg); // leaf swung inward
        c.fill(x + 7, y + 5, 1, 10, fg);
    } else {
        c.fill(x + 4, y + 3, 8, 14, fg);
        c.fill(x + 10, y + 10, 1, 2, bg); // knob
    }
}

/// Drawn over the video by the cam task, and over the info screen.
pub fn overlay(c: &mut Canvas, video: bool) {
    let stats = SHOW_STATS.load(Ordering::Relaxed);
    if stats {
        draw_stats(c);
    }
    if video && !stats {
        battery_pill(c);
    }
    if video && tuya::configured() {
        draw_sensor_pills(c);
    }
    if video {
        draw_video_buttons(c);
        clock_pill(c);
    }
    if let Some(t) = TOAST.lock().unwrap().as_ref() {
        if Instant::now() < t.until {
            c.pill(&FONT_16, -1, if video { LCD_H - 32 } else { CAM_VIEW_H - 32 }, &t.msg, t.col, BLACK);
        }
    }
}

/// Clock in the bottom-left corner of the video. It is drawn by the cam task with every frame,
/// so when the picture hangs the clock stops too: easy to tell a frozen screen from a still
/// scene on the small panel.
fn clock_pill(c: &mut Canvas) {
    let t = crate::weblog::hms();
    let w = FONT_16.text_width(&t) + 14;
    let (x, y) = (6, LCD_H - 30);
    c.round_rect_a(x, y, w, 24, 12, BLACK, 9);
    c.text(&FONT_16, x + 7, y + 3, &t, WHITE);
}

/// `t` cut with "…" so it fits in `max` px.
fn fit(t: &str, max: i32) -> String {
    if FONT_16.text_width(t) <= max {
        return t.to_string();
    }
    let mut s = String::new();
    for ch in t.chars() {
        s.push(ch);
        if FONT_16.text_width(&s) + FONT_16.text_width("…") > max {
            s.pop();
            break;
        }
    }
    s.trim_end().to_string() + "…"
}

/// Sensors marked "hiện nổi": value pills down the top-left corner of the video.
fn draw_sensor_pills(c: &mut Canvas) {
    if !tuya::connected() {
        return c.pill(&FONT_16, 6, 6, "Tuya: mất kết nối", RED, WHITE);
    }
    // keep clear of the battery pill (top-right) and the toast (bottom)
    let max = if battery::get().present { 120 } else { LCD_W - 28 };
    let mut y = 6;
    for w in widgets::get().iter().filter(|w| w.overlay && matches!(w.kind, Kind::Sensor | Kind::Contact)) {
        if y + 24 > CAM_VIEW_H - 36 {
            break;
        }
        let t = widgets::text(w);
        if t == "–" {
            continue; // not reported yet
        }
        let (bg, fg) = if widgets::is_on(w) == Some(true) && w.kind == Kind::Contact { (DOOR_OPEN, WHITE) } else { (PANEL, WHITE) };
        if w.kind == Kind::Contact {
            let t = fit(&short_state(&t), max - 22);
            let pw = FONT_16.text_width(&t) + 16 + 22;
            c.round_rect(6, y, pw, 24, 12, bg);
            door_icon(c, 6 + 8, y + 3, widgets::is_on(w) == Some(true), fg, bg);
            c.text(&FONT_16, 6 + 8 + 22, y + 3, &t, fg);
        } else {
            c.pill(&FONT_16, 6, y, &fit(&t, max), bg, fg);
        }
        y += 28;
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
    (widgets::gen(), tuya::values_gen(), PAGE.load(Ordering::Relaxed))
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
            run(i, Act::Toggle, fit(&format!("{verb} {}", list[i].name), 200), if on { AMBER } else { GREEN });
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

/// Shutter page: the three open / stop / close buttons.
fn draw_button(c: &mut Canvas, i: usize, label: &str, accent: u16, on: bool) {
    let w = 74;
    let x = 6 + i as i32 * (w + 4);
    let y = CAM_VIEW_H + 6;
    c.round_rect(x, y, w, 48, 10, if on { accent } else { PANEL });
    let fg = if on { BLACK } else { WHITE };
    let cx = x + w / 2;
    match i {
        0 => c.triangle_up(cx, y + 14, 9, fg),
        1 => c.fill(cx - 5, y + 9, 10, 10, fg),
        _ => c.triangle_down(cx, y + 14, 9, fg),
    }
    c.text_center(&FONT_16, cx, y + 23, label, fg);
}

/// Switch button: name on top, Bật / Tắt below; green while on.
fn draw_switch(c: &mut Canvas, i: usize, w: &Widget, pressed: bool) {
    let bw = 74;
    let x = 6 + i as i32 * (bw + 4);
    let y = CAM_VIEW_H + 6;
    let on = widgets::is_on(w);
    let bg = if pressed { ACCENT } else if on == Some(true) { GREEN } else { PANEL };
    let fg = if bg == PANEL { WHITE } else { BLACK };
    c.round_rect(x, y, bw, 48, 10, bg);
    let cx = x + bw / 2;
    c.text_center(&FONT_16, cx, y + 4, &fit(&w.name, bw - 8), fg);
    let st = match on {
        Some(true) => "Bật",
        Some(false) => "Tắt",
        None => "–",
    };
    c.text_center(&FONT_16, cx, y + 24, st, if bg == PANEL { MUTED } else { fg });
}

/// Buttons drawn over the video: translucent so the picture stays visible, stacked down the right
/// edge. A shutter page is three small icons (no text); a switch page shows each switch name, tinted green while on.
fn draw_video_buttons(c: &mut Canvas) {
    let list = widgets::get();
    let pages = pages(&list);
    let p = page_index(pages.len());
    let Some(page) = pages.get(p) else { return };
    let down = DOWN.load(Ordering::Relaxed);
    // vertical stack on the right edge, vertically centred: slot 0 on top
    let (bw, bh, gap) = if matches!(page, Page::Shutter(_)) { (32, 32, 6) } else { (64, 30, 6) };
    let x = LCD_W - 6 - bw;
    let y0 = (LCD_H - (3 * bh + 2 * gap)) / 2;
    for slot in 0..3usize {
        let y = y0 + slot as i32 * (bh + gap);
        let pressed = down & (1 << slot) != 0;
        let cx = x + bw / 2;
        match page {
            Page::Shutter(_) => {
                let accent = [GREEN, AMBER, RED][slot];
                if pressed {
                    c.round_rect_a(x, y, bw, bh, 10, accent, 12);
                } else {
                    c.round_rect_a(x, y, bw, bh, 10, BLACK, 8);
                }
                match slot {
                    0 => c.triangle_up(cx, y + bh / 2, 8, WHITE),
                    1 => c.fill(cx - 4, y + bh / 2 - 4, 8, 8, WHITE),
                    _ => c.triangle_down(cx, y + bh / 2, 8, WHITE),
                }
            }
            Page::Switches(v) => {
                let Some(&i) = v.get(slot) else { continue };
                let on = widgets::is_on(&list[i]) == Some(true);
                if pressed {
                    c.round_rect_a(x, y, bw, bh, 10, ACCENT, 12);
                } else if on {
                    c.round_rect_a(x, y, bw, bh, 10, GREEN, 10);
                } else {
                    c.round_rect_a(x, y, bw, bh, 10, BLACK, 8);
                }
                c.text_center(&FONT_16, cx, y + 6, &fit(&list[i].name, bw - 6), WHITE);
            }
        }
    }
    if pages.len() > 1 {
        let y1 = y0 + 3 * bh + 2 * gap + 6;
        let x0 = x + bw / 2 - (pages.len() as i32 * 8 - 4) / 2;
        for k in 0..pages.len() {
            c.fill(x0 + k as i32 * 8, y1, 4, 3, if k == p { WHITE } else { MUTED });
        }
    }
}

fn video_on() -> bool {
    cam::state() == CamState::Playing && web::ota_progress() < 0
}

pub fn draw_bar(down: &[bool; BTN_COUNT]) {
    DOWN.store(down.iter().enumerate().fold(0u8, |m, (i, &d)| if d { m | 1 << i } else { m }), Ordering::Relaxed);
    if video_on() {
        return; // the buttons are part of the video overlay now
    }
    let list = widgets::get();
    let pages = pages(&list);
    let p = page_index(pages.len());
    lcd::with(|s| {
        let mut c = s.canvas();
        c.fill(0, CAM_VIEW_H, LCD_W, LCD_H - CAM_VIEW_H, BG);
        match pages.get(p) {
            None => c.text_center(&FONT_16, LCD_W / 2, CAM_VIEW_H + 20, "Thêm widget trên trang web", MUTED),
            Some(Page::Shutter(_)) => {
                draw_button(&mut c, 0, "Mở", GREEN, down[0]);
                draw_button(&mut c, 1, "Dừng", AMBER, down[1]);
                draw_button(&mut c, 2, "Đóng", RED, down[2]);
            }
            Some(Page::Switches(v)) => {
                for (slot, &i) in v.iter().enumerate() {
                    draw_switch(&mut c, slot, &list[i], down[slot]);
                }
            }
        }
        // page dots under the buttons
        if pages.len() > 1 {
            let x0 = LCD_W / 2 - (pages.len() as i32 * 8 - 4) / 2;
            for k in 0..pages.len() {
                c.fill(x0 + k as i32 * 8, LCD_H - 4, 4, 3, if k == p { WHITE } else { PANEL });
            }
        }
        s.flush(0, CAM_VIEW_H, LCD_W, LCD_H - CAM_VIEW_H);
    });
}

/// Split `m` at the last space that keeps the first line within `max` px.
fn wrap2(m: &str, max: i32) -> Option<(&str, &str)> {
    m.match_indices(' ')
        .map(|(i, _)| i)
        .filter(|&i| FONT_16.text_width(&m[..i]) <= max)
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

/// Camera hidden: the top area becomes a 2 x 3 grid of widget tiles (name + state).
fn draw_board(c: &mut Canvas) {
    let list = widgets::get();
    let mine = on_page(&pages(&list));
    c.fill(0, 0, LCD_W, CAM_VIEW_H, BG);
    let (head, col) = if !tuya::configured() {
        ("Chưa cài Tuya", AMBER)
    } else if !tuya::connected() {
        ("Tuya: mất kết nối", AMBER)
    } else {
        ("Thiết bị", WHITE)
    };
    c.text(&FONT_16, 8, 4, head, col);
    draw_battery(c, LCD_W - 8, 4);
    if list.is_empty() {
        c.text_center(&FONT_16, LCD_W / 2, 80, "Chưa có widget", WHITE);
        c.text_center(&FONT_16, LCD_W / 2, 102, "Thêm trên trang web", MUTED);
        return;
    }
    let (tw, th) = (114, 48);
    for (k, w) in list.iter().enumerate().take(6) {
        let x = 4 + (k as i32 % 2) * (tw + 4);
        let y = 30 + (k as i32 / 2) * (th + 2);
        let on = widgets::is_on(w) == Some(true);
        let bg = match w.kind {
            Kind::Switch if on => GREEN,
            Kind::Contact if on => AMBER,
            _ => PANEL,
        };
        let (fg, sub) = if bg == PANEL { (WHITE, MUTED) } else { (BLACK, BLACK) };
        if mine.contains(&k) {
            c.round_rect(x, y, tw, th, 10, ACCENT); // controlled by the buttons right now
            c.round_rect(x + 2, y + 2, tw - 4, th - 4, 8, bg);
        } else {
            c.round_rect(x, y, tw, th, 10, bg);
        }
        c.text(&FONT_16, x + 8, y + 3, &fit(&w.name, tw - 16), sub);
        let t = widgets::text(w);
        if FONT_22.text_width(&t) <= tw - 16 {
            c.text(&FONT_22, x + 8, y + 19, &t, fg);
        } else {
            c.text(&FONT_16, x + 8, y + 24, &fit(&t, tw - 16), fg);
        }
    }
}

/// Top area (0..CAM_VIEW_H) when there is no video: widget board when the camera is hidden,
/// otherwise status text.
pub fn draw_info() {
    let cfg = config::get();
    if cfg.show_cam == 0 && net::sta_state() == net::StaState::Connected && !net::ap_active() && web::ota_progress() < 0 {
        return lcd::with(|s| {
            let mut c = s.canvas();
            draw_board(&mut c);
            overlay(&mut c, false);
            s.flush(0, 0, LCD_W, CAM_VIEW_H);
        });
    }
    let cam_msg = cam::message();
    lcd::with(|s| {
        let mut c = s.canvas();
        c.fill(0, 0, LCD_W, CAM_VIEW_H, BG);
        c.text(&FONT_22, 12, 8, "NVR Panel", WHITE);
        draw_battery(&mut c, LCD_W - 12, 12);

        let mut y = 44;
        let line = |c: &mut Canvas, y: &mut i32, t: &str, col: u16, adv: i32| {
            c.text(&FONT_16, 12, *y, t, col);
            *y += adv;
        };
        match net::sta_state() {
            net::StaState::Connected => {
                line(&mut c, &mut y, &format!("IP {}  ({} dBm)", net::ip(), net::rssi()), GREEN, 22)
            }
            net::StaState::Connecting => {
                line(&mut c, &mut y, &format!("Đang nối Wi-Fi {}…", cfg.wifi_ssid), AMBER, 22)
            }
            net::StaState::Idle => {}
        }
        if net::ap_active() {
            line(&mut c, &mut y, "Cài đặt: nối Wi-Fi", ACCENT, 22);
            line(&mut c, &mut y, &net::ap_ssid(), WHITE, 22);
            line(&mut c, &mut y, &format!("Mật khẩu {}", net::AP_PASS), WHITE, 22);
            line(&mut c, &mut y, "Mở http://192.168.4.1", WHITE, 22);
        }
        let ota = web::ota_progress();
        if ota >= 0 {
            line(&mut c, &mut y, &format!("Đang cập nhật {ota}%"), AMBER, 22);
            c.fill(12, y, 216, 6, PANEL);
            c.fill(12, y, 216 * ota / 100, 6, ACCENT);
            y += 12;
        } else if !net::ap_active() {
            let col = match cam::state() {
                CamState::Error => RED,
                CamState::Connecting => AMBER,
                _ => MUTED,
            };
            // wrap long messages over two lines at a space
            match (FONT_16.text_width(&cam_msg) > 216).then(|| wrap2(&cam_msg, 216)).flatten() {
                Some((a, b)) => {
                    line(&mut c, &mut y, a, col, 20);
                    line(&mut c, &mut y, b, col, 22);
                }
                None => line(&mut c, &mut y, &cam_msg, col, 22),
            }
        }
        if tuya::configured() && y < CAM_VIEW_H - 44 {
            if !tuya::connected() {
                line(&mut c, &mut y, "Tuya: chưa kết nối", AMBER, 22);
            } else {
                for w in widgets::get().iter().filter(|w| w.overlay && !w.kind.is_control()) {
                    if y >= CAM_VIEW_H - 44 {
                        break;
                    }
                    line(&mut c, &mut y, &fit(&format!("{}: {}", w.name, widgets::text(w)), 216), WHITE, 22);
                }
            }
        }
        c.text(&FONT_16, 12, CAM_VIEW_H - 22, concat!("v", env!("CARGO_PKG_VERSION")), MUTED);
        overlay(&mut c, false);
        s.flush(0, 0, LCD_W, CAM_VIEW_H);
    });
}

pub fn splash(title: &str, sub: Option<&str>) {
    lcd::with(|s| {
        let mut c = s.canvas();
        c.fill(0, 0, LCD_W, LCD_H, BG);
        match sub {
            Some(sub) => {
                c.text_center(&FONT_22, 120, 96, title, WHITE);
                c.text_center(&FONT_16, 120, 128, sub, MUTED);
            }
            None => c.text_center(&FONT_22, 120, 106, title, WHITE),
        }
        s.flush_all();
    });
}
