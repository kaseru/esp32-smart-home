//! On-screen UI: status screen (no video), button bar, toast + door overlay.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::board::*;
use crate::buttons::BTN_COUNT;
use crate::cam::{self, CamState, CAM_VIEW_H};
use crate::font::{FONT_16, FONT_22};
use crate::gfx::*;
use crate::tuya::{self, Door};
use crate::{battery, config, lcd, net, sysmon, web};

struct Toast {
    msg: String,
    col: u16,
    until: Instant,
}

static TOAST: Mutex<Option<Toast>> = Mutex::new(None);
static SHOW_STATS: AtomicBool = AtomicBool::new(false);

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
    if !b.present {
        return;
    }
    let low = !b.charging && b.level <= battery::LOW_LEVEL;
    let col = if b.charging { GREEN } else if low { RED } else { WHITE };
    battery_icon_text(c, right, y, &b, col, BG);
}

fn battery_text(b: &battery::Battery) -> String {
    if b.charging {
        format!("Sạc {}%", b.level)
    } else {
        format!("{}%", b.level)
    }
}

/// Width of icon + gap + text, as drawn by `battery_icon_text`.
fn battery_width(b: &battery::Battery) -> i32 {
    24 + 6 + FONT_16.text_width(&battery_text(b))
}

/// Always-visible battery pill over the video (top-right): dark normally, red when low.
fn battery_pill(c: &mut Canvas) {
    let b = battery::get();
    if !b.present {
        return;
    }
    let low = !b.charging && b.level <= battery::LOW_LEVEL;
    let (bg, fg) = if low { (RED, WHITE) } else { (PANEL, if b.charging { GREEN } else { WHITE }) };
    let w = battery_width(&b) + 16;
    let x = LCD_W - 6 - w;
    c.round_rect(x, 6, w, 24, 12, bg);
    battery_icon_text(c, x + w - 8, 6 + 3, &b, fg, bg);
}

/// Text then a 24 px battery icon, right-aligned to `right`, line top at `y`.
fn battery_icon_text(c: &mut Canvas, right: i32, y: i32, b: &battery::Battery, col: u16, bg: u16) {
    // body 22x12 with a 1 px outline, 2x6 terminal
    let (bw, bh) = (22, 12);
    let bx = right - bw - 2;
    let by = y + 4;
    c.fill(bx, by, bw, bh, col);
    c.fill(bx + 1, by + 1, bw - 2, bh - 2, bg);
    c.fill(bx + bw, by + 3, 2, bh - 6, col);
    let fill = ((bw - 4) * b.level as i32 / 100).max(if b.level > 0 { 1 } else { 0 });
    c.fill(bx + 2, by + 2, fill, bh - 4, col);
    let t = battery_text(b);
    c.text(&FONT_16, bx - 6 - FONT_16.text_width(&t), y, &t, col);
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
        if !tuya::connected() {
            c.pill(&FONT_16, 6, 6, "Cửa: mất kết nối", RED, WHITE);
        } else if tuya::door() == Door::Open {
            c.pill(&FONT_16, 6, 6, "Cửa đang mở", AMBER, BLACK);
        } else if tuya::door() == Door::Closed {
            c.pill(&FONT_16, 6, 6, "Cửa đóng", PANEL, WHITE);
        }
    }
    if let Some(t) = TOAST.lock().unwrap().as_ref() {
        if Instant::now() < t.until {
            c.pill(&FONT_16, -1, CAM_VIEW_H - 32, &t.msg, t.col, BLACK);
        }
    }
}

pub fn do_action(a: tuya::Action) {
    let (msg, col) = match a {
        tuya::Action::Open => ("Đang mở cửa…", GREEN),
        tuya::Action::Stop => ("Dừng", AMBER),
        tuya::Action::Close => ("Đang đóng cửa…", RED),
    };
    if !tuya::configured() {
        return toast("Chưa cài công tắc cửa", RED, 2500);
    }
    if !tuya::send(a) {
        return toast("Chưa kết nối công tắc", RED, 2500);
    }
    toast(msg, col, 3000);
}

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

pub fn draw_bar(down: &[bool; BTN_COUNT]) {
    lcd::with(|s| {
        let mut c = s.canvas();
        c.fill(0, CAM_VIEW_H, LCD_W, LCD_H - CAM_VIEW_H, BG);
        draw_button(&mut c, 0, "Mở", GREEN, down[0]);
        draw_button(&mut c, 1, "Dừng", AMBER, down[1]);
        draw_button(&mut c, 2, "Đóng", RED, down[2]);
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

/// Top area (0..CAM_VIEW_H) when there is no video: status text.
pub fn draw_info() {
    let cfg = config::get();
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
            let d = if !tuya::connected() {
                "Cửa: chưa kết nối"
            } else {
                match tuya::door() {
                    Door::Open => "Cửa: đang mở",
                    Door::Closed => "Cửa: đóng",
                    Door::Unknown => "Cửa: đã kết nối",
                }
            };
            line(&mut c, &mut y, d, if tuya::connected() { WHITE } else { AMBER }, 22);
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
