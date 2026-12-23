//! Styles of the 7" grid (plans/P4_STYLES_PLAN.md): which one is in use, its colours, and its fonts and
//! icons. The user picks a style, a dark or light ground and a tone on the web page; it is stored with
//! the grid layout (grid.rs `Look`). None picked = the look the grid always had, drawn by grid.rs
//! itself; a style is drawn by cards.rs with what its own file in src/styles/ says. The full-screen
//! pages (detail.rs) draw both through `Skin`.
//!
//! Colours: a style has one set of base colours by role. The ground and the tone are worked out from it
//! in OKLCH, and every text colour is then moved until it reads on its background (`MIN_CONTRAST`).
//! Fonts and icons: outlines in the firmware (outline.rs), drawn to bitmaps in PSRAM for the style in
//! use only. P4 only: the S3 has no 7" panel and its image leaves all this out.

use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

use crate::font::{Font, FontOf, FONT_16, FONT_22, FONT_30, FONT_72};
use crate::gfx::*;
use crate::grid::{self, cards, Look};
use crate::outline::{Outlines, Table};

// ---------------------------------------------------------------- styles

/// Base colours of a style, 0xRRGGBB.
pub struct Base {
    /// Behind the tiles, a tile, a button in it.
    pub bg: u32,
    pub card: u32,
    pub btn: u32,
    pub text: u32,
    pub label: u32,
    pub icon: u32,
    /// Hairlines, the track of a gauge, the outline of what is off.
    pub line: u32,
    /// A device that is on: tile, value, label, icon.
    pub on: [u32; 4],
    /// An open door, water, motion. No tone ever changes these.
    pub warn: [u32; 4],
    /// A shape that says "on" (switch, disc, bar, today) and what is drawn on it.
    pub fill: [u32; 2],
    /// The same for `warn`.
    pub alarm: [u32; 2],
    /// Warning text and holidays on a plain tile; no tone changes them either.
    pub alert: u32,
    pub red: u32,
    /// Styles that tell the kinds of tiles apart by colour: tile, value, label, button, what is on it, in
    /// the order of `Fam`. Empty = all alike.
    pub fam: &'static [[u32; 5]],
    /// These have hues of their own: a tone turns all of them, it does not replace them.
    pub hues: bool,
}

/// Kinds of tiles by what they are about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fam {
    Clock,
    /// The second surface of a clock.
    Date,
    Sky,
    /// Temperature and humidity of the house, then single sensors.
    Room,
    Sensor,
    Power,
    Door,
    Water,
    Shutter,
    Misc,
}
pub const FAMS: usize = 10;

/// A tile and ink of one hue: everything on it, and its buttons, in the ink.
pub const fn duo(card: u32, ink: u32) -> [u32; 5] {
    [card, ink, ink, ink, card]
}

/// Font in one size: pack, px, px more between letters in tenths.
#[derive(Clone, Copy)]
pub struct Face(pub Pack, pub u8, pub i8);

/// The size this style does without: another one stands in (`Theme::font`).
pub const NONE: Face = Face(Pack::Jakarta500, 0, 0);

macro_rules! packs {
    ($($name:ident $file:literal)*) => {
        /// The outlines in the firmware (tools/genstyle.py).
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Pack { $($name),* }
        static PACKS: &[&[u8]] = &[$(include_bytes!(concat!("styles/", $file, ".dat"))),*];
    };
}
packs! {
    Jakarta500 "jakarta500" Jakarta600 "jakarta600" Jakarta700 "jakarta700"
    Manrope200 "manrope200" Manrope400 "manrope400" Manrope500 "manrope500" Manrope600 "manrope600" Manrope700 "manrope700"
    Plex300 "plex300" Plex400 "plex400"
    BeVietnam300 "bevietnam300" BeVietnam400 "bevietnam400" BeVietnam500 "bevietnam500" BeVietnam600 "bevietnam600"
    Lexend300 "lexend300" Lexend400 "lexend400" Lexend500 "lexend500" Lexend600 "lexend600"
    Nunito600 "nunito600" Nunito700 "nunito700" Nunito800 "nunito800"
    Grotesk300 "grotesk300" Grotesk400 "grotesk400" Grotesk500 "grotesk500"
    Inter200 "inter200" Inter300 "inter300" Inter500 "inter500" Inter600 "inter600"
    Solar "solar" SolarDuo "solarduo" Lucide "lucide" Thin "thin" Phosphor "phosphor" Material "material"
}

pub struct Style {
    pub id: &'static str,
    pub name: &'static str,
    /// The base colours are those of a light ground.
    pub light: bool,
    pub base: Base,
    /// In the order of `F`.
    pub faces: [Face; 8],
    /// Of the tiles, of the sky.
    pub icons: [Pack; 2],
    /// Sizes in the order of `Icons`, px.
    pub sizes: [u8; 6],
    /// Strength of the faded layer of two-layer icons, 0..=1.
    pub fade: f32,
    /// How its tiles are drawn.
    pub draw: cards::Draw,
    /// Whose fonts and icons, for the web page (CC BY asks for it).
    pub credit: &'static str,
}

/// In the order the web page shows them.
static STYLES: [&Style; 16] = {
    use cards::{plates::*, rings::*, seams::*};
    [&A1, &A2, &A3, &A4, &A5, &B1, &B2, &B3, &B4, &B5, &C2, &C3, &D1, &D2, &E2, &E3]
};
/// (id, name, OKLCH hue; None = grey). "" = the style's own colours.
const TONES: [(&str, &str, Option<f32>); 8] = [
    ("gray", "Xám", None),
    ("blue", "Xanh dương", Some(255.0)),
    ("teal", "Xanh ngọc", Some(195.0)),
    ("green", "Xanh lá", Some(150.0)),
    ("olive", "Ô liu", Some(115.0)),
    ("sand", "Cát", Some(88.0)),
    ("pink", "Hồng", Some(350.0)),
    ("purple", "Tím", Some(295.0)),
];

fn style(id: &str) -> Option<&'static Style> {
    STYLES.iter().find(|s| s.id == id).copied()
}

/// A look sent by the web page: a style and tone that exist. The S3 has no styles.
pub fn check(l: &Look) -> Result<(), String> {
    if cfg!(esp32p4) && style(&l.s).is_none() {
        return Err("Kiểu giao diện không hợp lệ".into());
    }
    if !l.tone.is_empty() && !TONES.iter().any(|t| t.0 == l.tone) {
        return Err("Tông màu không hợp lệ".into());
    }
    Ok(())
}

/// For GET /api/grid: the styles with five colours each for a small picture, and the tones.
pub fn status_json() -> Value {
    if !cfg!(esp32p4) {
        return json!({ "list": [], "tones": [] });
    }
    let hex = |v: u32| format!("#{v:06x}");
    json!({
        "list": STYLES.iter().map(|s| {
            // ground, tile, text, on, warning
            let c = [s.base.bg, s.surface(Fam::Sky), s.base.text, s.base.fill[0], s.base.alarm[0]].map(hex);
            json!({ "id": s.id, "name": s.name, "light": s.light, "credit": s.credit, "c": c })
        }).collect::<Vec<_>>(),
        "tones": TONES.iter().map(|t| json!({ "id": t.0, "name": t.1, "h": t.2 })).collect::<Vec<_>>(),
    })
}

// ---------------------------------------------------------------- colours

/// Lightness 0..1, chroma, hue in degrees (OKLCH).
#[derive(Clone, Copy)]
struct Lch(f32, f32, f32);

#[inline(never)]
fn lch(v: u32) -> Lch {
    let lin = |s: u32| {
        let c = ((v >> s) & 255) as f32 / 255.0;
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    let (r, g, b) = (lin(16), lin(8), lin(0));
    let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    let a = 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s;
    let bb = 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s;
    Lch(0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s, a.hypot(bb), bb.atan2(a).to_degrees().rem_euclid(360.0))
}

/// Framebuffer colour; the chroma gives way when the screen cannot show it.
#[inline(never)]
fn px(Lch(l, mut c, h): Lch) -> u16 {
    let (sin, cos) = h.to_radians().sin_cos();
    let mut o = [0f32; 3];
    for _ in 0..40 {
        let (a, b) = (c * cos, c * sin);
        let p = |x: f32, y: f32| (l + x * a + y * b).powi(3);
        let (l1, m, s) = (p(0.396_337_78, 0.215_803_76), p(-0.105_561_346, -0.063_854_17), p(-0.089_484_18, -1.291_485_5));
        o = [
            4.076_741_7 * l1 - 3.307_711_6 * m + 0.230_969_94 * s,
            -1.268_438 * l1 + 2.609_757_4 * m - 0.341_319_4 * s,
            -0.004_196_086 * l1 - 0.703_418_6 * m + 1.707_614_7 * s,
        ];
        if o.iter().all(|v| (-0.002..=1.002).contains(v)) {
            break;
        }
        c *= 0.93;
    }
    let [r, g, b] = o.map(|v| {
        let v = v.clamp(0.0, 1.0);
        (255.0 * if v <= 0.003_130_8 { 12.92 * v } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }).round()
    });
    // rounded to the nearest of the 32 / 64 steps, not cut
    let q = |v: f32, n: f32| (v * n / 255.0).round() as u16;
    if r.max(g).max(b) - r.min(g).min(b) < 3.0 {
        // a grey stays grey: green on its own finer steps would tint it pink or green
        let v = q(g, 31.0);
        return fb_px(v << 11 | (v << 1 | v >> 4) << 5 | v);
    }
    fb_px(q(r, 31.0) << 11 | q(g, 63.0) << 5 | q(b, 31.0))
}

/// Relative luminance of a framebuffer colour (WCAG).
fn luminance(c: u16) -> f32 {
    let v = fb_px(c);
    let lin = |c: f32| if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
    0.2126 * lin((v >> 11) as f32 / 31.0) + 0.7152 * lin((v >> 5 & 63) as f32 / 63.0) + 0.0722 * lin((v & 31) as f32 / 31.0)
}

pub fn contrast(a: u16, b: u16) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// Smallest contrast of a text with its background, and of a shape that says something.
pub const MIN_CONTRAST: f32 = 4.5;
pub const MIN_SHAPE: f32 = 3.0;

/// `c` made lighter or darker, away from the backgrounds, until its contrast with all of them is `min`.
#[inline(never)]
fn apart(mut c: Lch, on: &[u16], min: f32) -> u16 {
    let light = on.iter().map(|b| luminance(*b)).sum::<f32>() / (on.len() as f32) < 0.18;
    loop {
        let v = px(c);
        if on.iter().all(|b| contrast(v, *b) >= min) || !(0.0..=1.0).contains(&c.0) {
            return v;
        }
        c.0 += if light { 0.01 } else { -0.01 };
    }
}

fn legible(c: Lch, on: &[u16]) -> u16 {
    apart(c, on, MIN_CONTRAST)
}

/// The colour in the other ground: dark surfaces become light ones and the texts dark, or the reverse.
/// `bg` = lightness of the style's own ground.
fn flip(Lch(l, c, h): Lch, bg: f32) -> Lch {
    let l = if bg < 0.5 {
        if l < 0.5 {
            0.965 - (l - bg).abs() * 0.5
        } else if c > 0.06 {
            (1.24 - l).min(0.5)
        } else {
            0.24 + (0.97 - l) * 0.85
        }
    } else if l > 0.6 {
        (0.19 + (l - bg).abs() + if l < 0.8 && bg - l > 0.08 { 0.1 } else { 0.0 }).min(0.42)
    } else if c > 0.06 {
        l.max(0.78)
    } else {
        0.955 - (l - 0.2).max(0.0) * 0.42
    };
    Lch(l, c, h)
}

/// The colour in a tone: greys get a breath of it, colours keep some strength.
fn tint(Lch(l, c, h): Lch, tone: Option<f32>) -> Lch {
    match tone {
        None => Lch(l, 0.0, h),
        Some(t) if c < 0.06 => Lch(l, c.max(if !(0.1..=0.9).contains(&l) { 0.016 } else { 0.032 }), t),
        Some(t) => Lch(l.min(0.82), c.max(0.10), t),
    }
}

/// Colours of one kind of tile, framebuffer pixels.
#[derive(Clone, Copy, Debug)]
pub struct Ink {
    pub card: u16,
    pub text: u16,
    pub label: u16,
    pub icon: u16,
    pub line: u16,
    /// A button and what is on it.
    pub btn: [u16; 2],
    /// See `Base::fill`.
    pub fill: [u16; 2],
    pub alarm: [u16; 2],
    pub alert: u16,
    /// Prices going up, down, ... (market.rs `Trend`) and air quality from good to hazardous: texts, the same
    /// hues in every tone.
    pub trend: [u16; 5],
    pub air: [u16; 6],
}

/// As Vietnamese price boards have them: green up, red down, yellow unchanged, purple ceiling, cyan floor.
const TREND: [u32; 5] = [0x34C759, 0xFF6961, 0xF2C230, 0xC58CFF, 0x4FC8F5];
const AIR: [u32; 6] = [0x34C759, 0xF2C230, 0xFF9A42, 0xFF6961, 0xC58CFF, 0xE8809C];

impl Ink {
    /// Ground and text of a row on the tile: the buttons', where what is on stands out from them.
    pub fn row(&self) -> [u16; 2] {
        if contrast(self.fill[0], self.btn[0]) < 1.5 {
            // away from the text, so that this one stays easy to read
            let ground = if luminance(self.text) > luminance(self.card) { 0 } else { 0xffff };
            [mix(self.card, ground, 56), self.text]
        } else {
            self.btn
        }
    }
}

/// Colours by role.
#[derive(Clone, Copy, Debug)]
pub struct Pal {
    pub bg: u16,
    pub btn: u16,
    pub red: u16,
    /// A device that is on: tile, value, label, icon.
    pub on: [u16; 4],
    pub warn: [u16; 4],
    /// For the camera tile and the full-screen pages.
    pub page: Ink,
    pub fam: [Ink; FAMS],
}

impl Style {
    /// Base colour of a kind of tile.
    fn surface(&self, f: Fam) -> u32 {
        self.base.fam.get(f as usize).map_or(if self.draw.surface.flat() { self.base.bg } else { self.base.card }, |c| c[0])
    }
}

fn palette(s: &Style, look: &Look) -> Pal {
    let b = &s.base;
    let ground = lch(b.bg).0;
    let tone = TONES.iter().find(|t| t.0 == look.tone).map(|t| t.2);
    let turn = look.light != s.light;
    // a tone of a style with several hues: how far all of them turn (None = grey)
    let spin = tone.map(|t| t.map(|t| t - lch(s.surface(Fam::Clock)).2));
    let col = |v: u32, keep: bool| {
        let c = lch(v);
        let c = if turn { flip(c, ground) } else { c };
        match (tone, spin) {
            _ if keep => c,
            (Some(_), Some(Some(by))) if b.hues => Lch(c.0, c.1, c.2 + by),
            (Some(t), _) => tint(c, t),
            _ => c,
        }
    };
    let set = |c: [u32; 4], keep: bool| {
        // the ordinary ground under a warning goes with the tone, and so does the name on it
        let ordinary = c[0] == b.bg || c[0] == b.card || b.fam.iter().any(|f| f[0] == c[0]);
        let ground = keep && !ordinary;
        let tile = px(col(c[0], ground));
        [tile, legible(col(c[1], keep), &[tile]), legible(col(c[2], ground), &[tile]), legible(col(c[3], keep), &[tile])]
    };
    let shape = |c: [u32; 2], keep: bool, on: &[u16]| {
        let f = apart(col(c[0], keep), on, MIN_SHAPE);
        [f, legible(col(c[1], keep), &[f])]
    };
    let bg = px(col(b.bg, false));
    let btn = px(col(b.btn, false));
    let signs = |c: u32, on: &[u16]| {
        let c = lch(c);
        legible(if look.light { flip(c, 0.0) } else { c }, on)
    };
    // `on` = what texts and icons lie on
    let ink = |card: u16, on: &[u16]| Ink {
        card,
        text: legible(col(b.text, false), on),
        label: legible(col(b.label, false), on),
        icon: legible(col(b.icon, false), on),
        line: px(col(b.line, false)),
        btn: [btn, legible(col(b.text, false), &[btn])],
        fill: shape(b.fill, false, &[card]),
        alarm: shape(b.alarm, true, &[card]),
        alert: legible(col(b.alert, true), on),
        trend: TREND.map(|c| signs(c, on)),
        air: AIR.map(|c| signs(c, on)),
    };
    let card = px(col(b.card, false));
    let page = ink(card, &[bg, card, btn]);
    let tile = if s.draw.surface.flat() { bg } else { card };
    let mut fam = [ink(tile, &[tile]); FAMS];
    for (ink, c) in fam.iter_mut().zip(b.fam) {
        let [card, text, label, btn, on_btn] = c.map(|c| col(c, false));
        let card = px(card);
        let text = legible(text, &[card]);
        *ink = Ink {
            card,
            text,
            label: legible(label, &[card]),
            icon: text,
            line: mix(card, text, 44),
            btn: [px(btn), legible(on_btn, &[px(btn)])],
            fill: [text, card],
            alarm: shape(b.alarm, true, &[card]),
            alert: legible(col(b.alert, true), &[card]),
            trend: TREND.map(|c| signs(c, &[card])),
            air: AIR.map(|c| signs(c, &[card])),
        };
    }
    Pal { bg, btn, red: legible(col(b.red, true), &[bg, page.card, btn]), on: set(b.on, false), warn: set(b.warn, true), page, fam }
}

// ---------------------------------------------------------------- fonts and icons

/// Fonts of a style by use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum F {
    /// Names and small text.
    Label,
    /// Texts of the full-screen pages, words beside a value.
    Text,
    /// Values ("Bật", "21,7°").
    Value,
    /// Numbers only: big, huge (at most about 76 px), and the time on the clock tile of 2 x 2 cells
    /// (else `Huge`).
    Big,
    Huge,
    Clock,
    /// One more size a style wants (else `Value`).
    Alt,
    /// A second weight of `Clock`, numbers only (else `Huge`).
    Clock2,
}

/// Sizes of the icons of a style: beside small text, on a tile, on a big one, on a button; the sky in a
/// row of days, and alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icons {
    Small,
    Tile,
    Large,
    Button,
    Sky,
    SkyBig,
}

/// A style ready to draw: its colours, fonts and icons.
pub struct Theme {
    pub style: &'static Style,
    pub pal: Pal,
    fonts: Vec<Option<Table>>,
    icons: Vec<Table>,
}

impl Theme {
    fn load(look: &Look) -> Option<Theme> {
        let t0 = std::time::Instant::now();
        let style = style(&look.s)?;
        // every pack is unpacked once, for all its sizes
        let mut open: Vec<(Pack, Outlines)> = Vec::new();
        let mut table = |p: Pack, px: u8, spacing: i8, want: fn(u16) -> bool| {
            if !open.iter().any(|o| o.0 == p) {
                let Some(o) = Outlines::unpack(PACKS[p as usize]) else {
                    log::error!("style {}: bad data {p:?}", style.id);
                    return None;
                };
                open.push((p, o));
            }
            let o = &open.iter().find(|o| o.0 == p)?.1;
            Some(o.table(px as f32, spacing as f32 / 10.0, style.fade, want))
        };
        let figure = |c: u16| "0123456789 :,.-+%°?–CW/".contains(char::from_u32(c as u32).unwrap_or(' '));
        let (sky, button) = (|c: u16| (0xF020..0xF030).contains(&c), |c: u16| (0xF010..0xF020).contains(&c));
        let mut fonts = Vec::with_capacity(style.faces.len());
        for (i, f) in style.faces.iter().enumerate() {
            let only_figures = (F::Big as usize..=F::Clock as usize).contains(&i) || i == F::Clock2 as usize;
            fonts.push(if f.1 == 0 { None } else { Some(table(f.0, f.1, f.2, if only_figures { figure } else { |_| true })?) });
        }
        let mut icons = Vec::with_capacity(style.sizes.len());
        for (i, px) in style.sizes.iter().enumerate() {
            icons.push(table(style.icons[(i > 3) as usize], *px, 0, match i {
                0 | 1 => |c| c < 0xF010,
                2 => |c| c < 0xF020,
                3 => button,
                _ => sky,
            })?);
        }
        let t = Theme { style, pal: palette(style, look), fonts, icons };
        let kb = t.fonts.iter().flatten().chain(&t.icons).map(Table::bytes).sum::<usize>() >> 10;
        log::info!("style {}{}{}: {kb} KB drawn in {} ms", look.s, if look.light { ", light" } else { "" }, if look.tone.is_empty() { String::new() } else { format!(", {}", look.tone) }, t0.elapsed().as_millis());
        Some(t)
    }

    #[inline(never)]
    pub fn font(&self, f: F) -> FontOf<'_> {
        let stand_in = if f == F::Alt { F::Value } else { F::Huge };
        self.fonts[f as usize].as_ref().or(self.fonts[stand_in as usize].as_ref()).expect("every style has these").font()
    }

    /// The filled form of an icon for a device that is on, in the packs of thin lines; else the icon.
    pub fn filled(&self, ch: char) -> char {
        let solid = char::from_u32(ch as u32 - 0x2000).unwrap_or(ch);
        if self.icons[Icons::Tile as usize].font().has(solid.encode_utf8(&mut [0; 4])) { solid } else { ch }
    }

    /// The icon with its middle at (cx, cy).
    pub fn icon(&self, c: &mut Canvas, cx: i32, cy: i32, size: Icons, ch: char, col: u16) {
        // a tile without a device has none
        if ch == ' ' {
            return;
        }
        let half = self.style.sizes[size as usize] as i32 / 2;
        let mut b = [0u8; 4];
        c.text(&self.icons[size as usize].font(), cx - half, cy - half, ch.encode_utf8(&mut b), col);
    }

    /// Colours, fonts and radii of the full-screen pages in this style.
    pub fn skin(&self) -> Skin<'_> {
        let p = &self.pal.page;
        Skin {
            small: self.font(F::Label),
            text: self.font(F::Text),
            title: self.font(F::Value),
            huge: self.font(F::Huge),
            bg: self.pal.bg,
            card: p.card,
            btn: self.pal.btn,
            fg: p.text,
            muted: p.label,
            today: [p.fill[0], p.fill[1], p.fill[1]],
            red: self.pal.red,
            lunar: p.text,
            event: p.icon,
            stale: p.alert,
            rain: p.text,
            bar: p.fill[0],
            range: p.fill[0],
            radius: self.style.draw.radius.min(20),
            trend: p.trend,
            air: p.air,
            theme: Some(self),
        }
    }
}

/// How the full-screen pages (detail.rs) look: of a style, or the one they always had.
pub struct Skin<'a> {
    pub small: FontOf<'a>,
    pub text: FontOf<'a>,
    pub title: FontOf<'a>,
    pub huge: FontOf<'a>,
    pub bg: u16,
    pub card: u16,
    pub btn: u16,
    pub fg: u16,
    pub muted: u16,
    /// Today: cell, day, lunar day.
    pub today: [u16; 3],
    /// Sundays and holidays.
    pub red: u16,
    /// First and 15th lunar day.
    pub lunar: u16,
    /// Dot of a day with an event.
    pub event: u16,
    /// The weather is old.
    pub stale: u16,
    /// Rain chance: figure, bar.
    pub rain: u16,
    pub bar: u16,
    /// Low to high of a day.
    pub range: u16,
    pub radius: i32,
    /// See `Ink`.
    pub trend: [u16; 5],
    pub air: [u16; 6],
    pub theme: Option<&'a Theme>,
}

/// `f` with the skin of the look in force.
pub fn with_skin<R>(f: impl FnOnce(&Skin) -> R) -> R {
    if let Some(t) = current() {
        return f(&t.skin());
    }
    const RAIN: u16 = rgb(90, 170, 255);
    let font = |f: &'static Font| *f;
    f(&Skin {
        small: font(&FONT_16),
        text: font(&FONT_22),
        title: font(&FONT_30),
        huge: font(&FONT_72),
        bg: BG,
        card: PANEL,
        btn: grid::PANEL2,
        fg: WHITE,
        muted: MUTED,
        today: [ACCENT, BLACK, BLACK],
        red: RED,
        lunar: AMBER,
        event: AMBER,
        stale: AMBER,
        rain: RAIN,
        bar: RAIN,
        range: AMBER,
        radius: 14,
        trend: crate::quotes::PLAIN,
        air: crate::quotes::PLAIN_AIR,
        theme: None,
    })
}

// ---------------------------------------------------------------- the one in use

/// The look last asked for and its style; None with a look = its data was bad, not tried again.
static ACTIVE: Mutex<(Option<Look>, Option<Arc<Theme>>)> = Mutex::new((None, None));

std::thread_local! {
    /// Set while this thread draws a preview: the look to draw, None = the one without a style.
    static TRY: std::cell::RefCell<Option<Option<Arc<Theme>>>> = const { std::cell::RefCell::new(None) };
}

/// The style to draw with, None = the look without one. The first call after a change unpacks it.
#[inline]
pub fn current() -> Option<Arc<Theme>> {
    if !cfg!(esp32p4) {
        return None;
    }
    if let Some(t) = TRY.with(|t| t.borrow().clone()) {
        return t;
    }
    let look = grid::look();
    let mut a = ACTIVE.lock().unwrap();
    if a.0 != look {
        a.1 = None; // free the old one first
        a.1 = look.as_ref().and_then(Theme::load).map(Arc::new);
        a.0 = look;
    }
    a.1.clone()
}

/// Run `f` (a preview) with `look` instead of the one in force.
pub fn with_look<R>(look: Option<&Look>, f: impl FnOnce() -> R) -> R {
    if !cfg!(esp32p4) {
        return f();
    }
    let t = if grid::look().as_ref() == look { current() } else { look.and_then(Theme::load).map(Arc::new) };
    TRY.with(|c| *c.borrow_mut() = Some(t));
    let r = f();
    TRY.with(|c| *c.borrow_mut() = None);
    r
}

/// Every text on its background in every look: (look, pair, contrast) of those below the limit, and
/// how many were looked at. For tools/gridsim.
#[allow(dead_code)]
pub fn contrast_faults() -> (Vec<String>, usize) {
    let (mut bad, mut n) = (Vec::new(), 0);
    for s in STYLES {
        for light in [false, true] {
            for tone in [""].into_iter().chain(TONES.iter().map(|t| t.0)) {
                let p = palette(s, &Look { s: s.id.into(), light, tone: tone.into() });
                let mut pair = |name: String, fg: u16, bg: u16, min: f32| {
                    n += 1;
                    if contrast(fg, bg) < min {
                        bad.push(format!("{} light={light} {tone:?} {name}: {:.2} < {min}", s.id, contrast(fg, bg)));
                    }
                };
                for (name, bg) in [("nền", p.bg), ("thẻ", p.page.card), ("nút", p.btn)] {
                    for (what, fg) in [("chữ", p.page.text), ("nhãn", p.page.label), ("icon", p.page.icon), ("cảnh báo", p.page.alert), ("ngày lễ", p.red)] {
                        pair(format!("{what} trên {name}"), fg, bg, MIN_CONTRAST);
                    }
                }
                for (name, bg) in [("nền", p.bg), ("thẻ", p.page.card), ("nút", p.btn)] {
                    p.page.trend.iter().chain(&p.page.air).enumerate().for_each(|(i, fg)| pair(format!("màu giá {i} trên {name}"), *fg, bg, MIN_CONTRAST));
                }
                for (name, c) in [("bật", p.on), ("mở", p.warn)] {
                    for (what, fg) in [("chữ", c[1]), ("nhãn", c[2]), ("icon", c[3])] {
                        pair(format!("{what} {name}"), fg, c[0], MIN_CONTRAST);
                    }
                }
                for (k, i) in p.fam.iter().enumerate() {
                    pair(format!("chữ trên dòng {k}"), i.row()[1], i.row()[0], MIN_CONTRAST);
                    pair(format!("nút bật trên dòng {k}"), i.fill[0], i.row()[0], 1.5);
                    for (what, fg) in [("chữ", i.text), ("nhãn", i.label), ("icon", i.icon), ("cảnh báo", i.alert)] {
                        pair(format!("{what} trên thẻ {k}"), fg, i.card, MIN_CONTRAST);
                    }
                    i.trend.iter().chain(&i.air).enumerate().for_each(|(n, fg)| pair(format!("màu giá {n} trên thẻ {k}"), *fg, i.card, MIN_CONTRAST));
                    for (what, c) in [("nút", i.btn), ("hình bật", i.fill), ("hình mở", i.alarm)] {
                        pair(format!("trên {what} {k}"), c[1], c[0], MIN_CONTRAST);
                    }
                    for (what, c) in [("hình bật", i.fill), ("hình mở", i.alarm)] {
                        pair(format!("{what} {k}"), c[0], i.card, MIN_SHAPE);
                    }
                }
            }
        }
    }
    for (name, bg) in [("thẻ", PANEL), ("nút", grid::PANEL2), ("nền", BG)] {
        for (i, fg) in crate::quotes::PLAIN.iter().chain(&crate::quotes::PLAIN_AIR).enumerate() {
            n += 1;
            if contrast(*fg, bg) < MIN_CONTRAST {
                bad.push(format!("Nguyên bản: màu giá {i} trên {name}: {:.2}", contrast(*fg, bg)));
            }
        }
    }
    (bad, n)
}
