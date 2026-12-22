//! Icon of a widget: which picture and colour, from what the widget measures or switches (gateway
//! thing, Apple Home type, unit) and else from words of its name. Drawn from the icon fonts
//! (tools/genicons.sh), so an icon costs as much as one letter.

use crate::font::{Font, ICON_20, ICON_26, ICON_40};
use crate::gfx::*;
use crate::widgets::{self, Kind, Widget};

/// Code points of the icon fonts.
mod ph {
    pub const BATTERY_FULL: char = '\u{e0c0}';
    pub const BATTERY_LOW: char = '\u{e0c4}';
    pub const BELL_RINGING: char = '\u{e5e8}';
    pub const CHART_LINE: char = '\u{e154}';
    pub const DOOR: char = '\u{e61c}';
    pub const DOOR_OPEN: char = '\u{e7e6}';
    pub const DROP: char = '\u{e210}';
    pub const DROP_HALF: char = '\u{e566}';
    pub const FAN: char = '\u{e9f2}';
    pub const FIRE: char = '\u{e242}';
    pub const FLASK: char = '\u{e79e}';
    pub const GARAGE: char = '\u{ecd6}';
    pub const GAUGE: char = '\u{e628}';
    pub const LAMP: char = '\u{e638}';
    pub const LEAF: char = '\u{e2da}';
    pub const LIGHTBULB: char = '\u{e2dc}';
    pub const LIGHTNING: char = '\u{e2de}';
    pub const LOCK_KEY: char = '\u{e2fe}';
    pub const LOCK_KEY_OPEN: char = '\u{e300}';
    pub const OVEN: char = '\u{ed8c}';
    pub const PERSON: char = '\u{e3a8}';
    pub const PERSON_RUN: char = '\u{e730}';
    pub const PLUG: char = '\u{e946}';
    pub const POWER: char = '\u{e3da}';
    pub const SHOWER: char = '\u{e776}';
    pub const SNOWFLAKE: char = '\u{e5aa}';
    pub const SPEAKER: char = '\u{e44a}';
    pub const SUN: char = '\u{e472}';
    pub const TELEVISION: char = '\u{e754}';
    pub const THERMOMETER: char = '\u{e5c6}';
    pub const THERMOMETER_COLD: char = '\u{e5c8}';
    pub const THERMOMETER_HOT: char = '\u{e5ca}';
    pub const WARNING: char = '\u{e4e0}';
    pub const WASHING_MACHINE: char = '\u{ede8}';
}

const ORANGE: u16 = rgb(255, 140, 50);
const YELLOW: u16 = rgb(255, 208, 60);
const BLUE: u16 = rgb(84, 172, 255);
const CYAN: u16 = rgb(80, 210, 230);
const VIOLET: u16 = rgb(178, 140, 255);

/// Picture and its colour on a dark tile.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Icon {
    pub ch: char,
    pub col: u16,
}

const fn ic(ch: char, col: u16) -> Icon {
    Icon { ch, col }
}

/// Icon of `w` in its present state.
pub fn of(w: &Widget) -> Icon {
    // whole words only: "đèn" must not be found inside another word
    let name = format!(" {} ", w.name.to_lowercase().replace(['-', '_', ',', '.', '/', '(', ')'], " "));
    let has = |words: &[&str]| words.iter().any(|x| name.contains(&format!(" {x} ")));
    match w.kind {
        Kind::Sensor => sensor(w, &has),
        Kind::Contact => contact(w, &has),
        Kind::Switch => switch(w, &has),
        Kind::Shutter if has(&["rèm", "mành"]) => ic(ph::SUN, YELLOW),
        Kind::Shutter => ic(ph::GARAGE, BLUE),
    }
}

fn sensor(w: &Widget, has: &dyn Fn(&[&str]) -> bool) -> Icon {
    let n = widgets::number(w);
    let temp = || match n {
        Some(t) if t >= 32.0 => ic(ph::THERMOMETER_HOT, RED),
        Some(t) if t < 18.0 => ic(ph::THERMOMETER_COLD, BLUE),
        _ => ic(ph::THERMOMETER, ORANGE),
    };
    let battery = || match n {
        Some(p) if p <= 20.0 => ic(ph::BATTERY_LOW, RED),
        _ => ic(ph::BATTERY_FULL, GREEN),
    };
    match (w.is_zgw(), w.field.as_str()) {
        (true, "temperature") => return temp(),
        (true, "humidity") => return ic(ph::DROP_HALF, BLUE),
        (true, "battery") => return battery(),
        (true, "power" | "voltage" | "current" | "energy") => return ic(ph::LIGHTNING, YELLOW),
        _ => {}
    }
    match (w.hk.as_str(), widgets::unit(w).trim()) {
        ("temp", _) | (_, "°C" | "°" | "oC" | "C") => temp(),
        ("humid", _) => ic(ph::DROP_HALF, BLUE),
        (_, "W" | "kW" | "V" | "A" | "mA" | "kWh" | "Wh") => ic(ph::LIGHTNING, YELLOW),
        (_, "lx" | "lux" | "Lux") => ic(ph::SUN, YELLOW),
        (_, "ppm" | "ppb" | "µg/m³" | "ug/m3" | "μg/m³") => ic(ph::LEAF, GREEN),
        (_, "bar" | "Pa" | "kPa" | "hPa" | "psi") => ic(ph::GAUGE, VIOLET),
        (_, "L" | "l" | "lít" | "m³" | "m3") => ic(ph::DROP, BLUE),
        _ if has(&["pin"]) => battery(),
        _ if has(&["độ ẩm", "ẩm"]) => ic(ph::DROP_HALF, BLUE),
        _ if has(&["nhiệt độ", "nhiệt"]) => temp(),
        _ if has(&["nước"]) => ic(ph::DROP, BLUE),
        _ if has(&["ánh sáng"]) => ic(ph::SUN, YELLOW),
        _ if has(&["bụi", "không khí", "co2", "pm2"]) => ic(ph::LEAF, GREEN),
        _ if has(&["điện", "công suất"]) => ic(ph::LIGHTNING, YELLOW),
        _ => ic(ph::CHART_LINE, VIOLET),
    }
}

fn contact(w: &Widget, has: &dyn Fn(&[&str]) -> bool) -> Icon {
    let on = widgets::is_on(w) == Some(true);
    let water = ic(ph::DROP, BLUE);
    let motion = ic(if on { ph::PERSON_RUN } else { ph::PERSON }, VIOLET);
    let door = ic(if on { ph::DOOR_OPEN } else { ph::DOOR }, CYAN);
    let kind = if w.is_zgw() { crate::zgw::thing_kind(&w.thing) } else { None };
    match kind.as_deref() {
        Some("water") => return water,
        Some("smoke") => return ic(ph::FIRE, ORANGE),
        Some("gas" | "co") => return ic(ph::FLASK, ORANGE),
        Some("motion") => return motion,
        _ => {}
    }
    match w.hk.as_str() {
        "leak" => return water,
        "smoke" => return ic(ph::FIRE, ORANGE),
        "motion" | "occupancy" => return motion,
        _ => {}
    }
    let texts = format!("{} {}", w.on_text, w.off_text).to_lowercase();
    if has(&["nước", "rò", "ngập", "tràn"]) {
        water
    } else if has(&["khói", "cháy", "lửa"]) {
        ic(ph::FIRE, ORANGE)
    } else if has(&["gas", "ga", "khí"]) {
        ic(ph::FLASK, ORANGE)
    } else if has(&["chuyển động", "người", "hiện diện"]) {
        motion
    } else if has(&["khoá", "khóa"]) {
        ic(if on { ph::LOCK_KEY_OPEN } else { ph::LOCK_KEY }, CYAN)
    } else if has(&["cửa", "cổng"]) || texts.contains("mở") || texts.contains("đóng") {
        door
    } else if on {
        ic(ph::WARNING, AMBER)
    } else {
        ic(ph::BELL_RINGING, VIOLET)
    }
}

fn switch(w: &Widget, has: &dyn Fn(&[&str]) -> bool) -> Icon {
    if has(&["đèn bàn", "đèn ngủ", "đèn cây"]) {
        ic(ph::LAMP, YELLOW)
    } else if has(&["đèn", "led"]) {
        ic(ph::LIGHTBULB, YELLOW)
    } else if has(&["quạt", "hút mùi", "thông gió"]) {
        ic(ph::FAN, CYAN)
    } else if has(&["điều hoà", "điều hòa", "máy lạnh"]) {
        ic(ph::SNOWFLAKE, CYAN)
    } else if has(&["nóng lạnh", "nước nóng", "bình nóng", "tắm"]) {
        ic(ph::SHOWER, ORANGE)
    } else if has(&["giặt", "máy giặt", "sấy"]) {
        ic(ph::WASHING_MACHINE, BLUE)
    } else if has(&["bơm", "tưới", "nước"]) {
        ic(ph::DROP, BLUE)
    } else if has(&["tivi", "ti vi", "tv"]) {
        ic(ph::TELEVISION, VIOLET)
    } else if has(&["loa", "âm thanh"]) {
        ic(ph::SPEAKER, VIOLET)
    } else if has(&["bếp", "lò"]) {
        ic(ph::OVEN, ORANGE)
    } else if has(&["cổng", "cửa"]) {
        ic(ph::GARAGE, BLUE)
    } else if w.hk == "outlet" || has(&["ổ cắm", "ổ điện", "ổ", "sạc"]) {
        ic(ph::PLUG, GREEN)
    } else {
        ic(ph::POWER, ACCENT)
    }
}

/// The icon alone, `size` 20 / 26 / 40 px, centred on (cx, cy).
pub fn draw(c: &mut Canvas, cx: i32, cy: i32, size: i32, ch: char, col: u16) {
    let f: &Font = match size {
        40.. => &ICON_40,
        26.. => &ICON_26,
        _ => &ICON_20,
    };
    let Some(g) = f.glyph(ch) else { return };
    // centred by its own shape: the glyphs do not sit in the middle of the text line
    let (x, y) = (cx - g.w as i32 / 2 - g.x0 as i32, cy - g.h as i32 / 2 - g.y0 as i32);
    let mut b = [0u8; 4];
    c.text(f, x, y, ch.encode_utf8(&mut b), col);
}

/// The icon on a rounded square of side `s`, tinted with its own colour.
pub fn badge(c: &mut Canvas, x: i32, y: i32, s: i32, ch: char, col: u16) {
    c.round_rect_a(x, y, s, s, s * 3 / 10, col, 3);
    draw(c, x + s / 2, y + s / 2, if s >= 54 { 40 } else if s >= 36 { 26 } else { 20 }, ch, col);
}
