//! The tiles of the 7" grid in a style (theme.rs). Same slots, taps and contents as the look without one
//! (grid.rs). The sizes nearly every layout uses (1 x 1; 2 x 1 for shutter, weather and the rooms; the
//! clock on 2 x 2) are drawn as the style's file in src/styles/ says (`Draw`); all the others here, the
//! same for every style but for its colours, fonts, icons and the way it sets off a tile (`Surface`).
//! Where a tile has parts to tap, the geometry here serves painting and tapping alike.

use super::{deg, fit, pressed, shared_name, up, widget, wrap, Layout, Rect, Slot, Tile, WEEKDAY};
use crate::font::FontOf;
use crate::gfx::*;
use crate::theme::{Fam, Icons, Ink, Theme, F};
use crate::widgets::{self, Kind, Widget};
use crate::{air, cam, icons, lunar, net, quotes, rules, sysmon, weather};

#[path = "styles/plates.rs"]
pub mod plates;
#[path = "styles/rings.rs"]
pub mod rings;
#[path = "styles/seams.rs"]
pub mod seams;

/// Icons only the styles have (tools/genstyle.py).
mod pic {
    pub const ROLLER_DOOR: char = '\u{ecd6}';
    pub const WINDOW: char = '\u{f000}';
    pub const CAMERA: char = '\u{f001}';
    /// Up, stop, down.
    pub const BUTTONS: [char; 3] = ['\u{f010}', '\u{f011}', '\u{f012}'];
    pub const SUN: char = '\u{f020}';
    pub const MOON: char = '\u{f021}';
    pub const CLOUD_SUN: char = '\u{f022}';
    pub const CLOUD_MOON: char = '\u{f023}';
    pub const CLOUDS: char = '\u{f024}';
    pub const FOG: char = '\u{f025}';
    pub const DRIZZLE: char = '\u{f026}';
    pub const RAIN: char = '\u{f027}';
    pub const STORM: char = '\u{f028}';
    pub const SNOW: char = '\u{f029}';
}

fn icon_of(w: &Widget) -> char {
    let name = w.name.to_lowercase();
    match w.kind {
        Kind::Contact if name.contains("cửa sổ") => pic::WINDOW,
        Kind::Contact if ["cửa cuốn", "gara", "cổng"].iter().any(|x| name.contains(x)) => pic::ROLLER_DOOR,
        _ => icons::of(w).ch,
    }
}

/// Picture of a WMO weather code.
pub fn sky(code: u8, day: bool) -> char {
    match (code, day) {
        (0, true) => pic::SUN,
        (0, false) => pic::MOON,
        (1 | 2, true) => pic::CLOUD_SUN,
        (1 | 2, false) => pic::CLOUD_MOON,
        (45 | 48, _) => pic::FOG,
        (51..=57, _) => pic::DRIZZLE,
        (61..=67 | 80..=82, _) => pic::RAIN,
        (95..=99, _) => pic::STORM,
        (71..=77 | 85 | 86, _) => pic::SNOW,
        _ => pic::CLOUDS,
    }
}

// ---------------------------------------------------------------- what a style says

/// How a style sets off a tile from the ground and from the next one, and a device that is on.
#[derive(Clone, Copy, PartialEq)]
pub enum Surface {
    /// A card, all of it in the colour of the state.
    Card,
    /// An outline of this width in the colour of the state, broken when nothing is known.
    Outline(i32),
    /// Nothing.
    Flat,
    /// Hairlines from here to there between two tiles; the top edge is thick when something is on: this
    /// wide, `broken` in the middle when it is open.
    Lines { x: i32, y0: i32, y1: i32, bar: i32, broken: bool },
    /// A line over every tile, thick when something is on, broken when nothing is known.
    Rule,
    /// Two surfaces without a gap (the kinds in the ground of their own); what is on, as a card on it.
    Halves,
    /// Surfaces laid over each other without a gap, round where one lies on the other.
    Layers,
    /// Cards; devices beside each other share one.
    Pills,
}

impl Surface {
    /// Without a surface of its own: the ground shows.
    pub fn flat(self) -> bool {
        matches!(self, Surface::Flat | Surface::Outline(_) | Surface::Lines { .. } | Surface::Rule)
    }
}

/// Where the parts of a tile of one cell are, from the corner of the cell: middle of the icon, left end
/// (or middle, `Draw::mid`) of the first line of the name and of the value.
#[derive(Clone, Copy)]
pub struct At {
    pub icon: (i32, i32),
    pub name: (i32, i32),
    pub value: (i32, i32),
}

/// The same for the two readings of one device; `icon` = as `At::icon` (0, 0 = none).
#[derive(Clone, Copy)]
pub struct PairAt {
    pub icon: (i32, i32),
    pub name: (i32, i32, A),
    pub values: [(i32, i32); 2],
    pub font: F,
}

/// Weather on two cells: middle of the icon and its size; temperature, words, low to high.
#[derive(Clone, Copy)]
pub struct WxAt {
    pub icon: (i32, i32, Icons),
    pub temp: (i32, i32, A, F),
    /// The last one: as strong as a value.
    pub words: (i32, i32, A, F, bool),
    pub range: (i32, i32, A),
    /// Air quality.
    pub air: (i32, i32, A),
}

/// Shutter on two cells: left ends of the buttons, their top, size and radius, and the name.
#[derive(Clone, Copy)]
pub struct ShutAt {
    pub x: [i32; 3],
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub r: i32,
    /// Width of the outline, 0 = filled, -1 = neither.
    pub line: i32,
    /// Colour of the outline and of the signs.
    pub ink: fn(&Ink) -> [u16; 2],
    pub name: (i32, i32, A, bool),
}

/// Signs in the ink of the buttons; the outline as strong as the signs.
pub fn on_btn(k: &Ink) -> [u16; 2] {
    [k.text, k.btn[1]]
}

/// Up, stop, down.
#[derive(Clone, Copy)]
pub enum Signs {
    /// Of the icon pack.
    Icons,
    /// Lines: width of the arrow head, of the line, of the stop square; `solid` = the square is filled.
    Heads { w: f32, line: f32, stop: f32, solid: bool },
    /// Arrows with a shaft.
    Arrows,
}

pub struct Draw {
    pub surface: Surface,
    /// From the edge of the cells to the tile.
    pub inset: i32,
    pub radius: i32,
    /// What is off or unknown is dimmed: 0 = nothing, 1 = unknown, 2 = off too.
    pub dim: u8,
    /// Font of the value on one cell.
    pub word: F,
    /// The parts of a one-cell tile stand in the middle.
    pub mid: bool,
    /// Names as strong as the values.
    pub strong: bool,
    /// With a name of one line, of two.
    pub one: [At; 2],
    /// A one-cell tile on its surface, `one` for nearly all.
    pub stat: fn(&mut Pen, &Stat, [u16; 4]),
    /// What the style adds to it (switch, ring, bar), before the texts; returns their colours.
    pub mark: fn(&mut Pen, &Stat, bool, [u16; 4]) -> [u16; 4],
    pub pair: PairAt,
    pub pair_mark: fn(&mut Pen, &Pair),
    /// Two sensors on two cells.
    pub room: fn(&mut Pen, &[Stat]),
    pub wx: WxAt,
    pub wx_mark: fn(&mut Pen, &Wx),
    pub clock: fn(&mut Pen, &Now),
    pub shut: ShutAt,
    pub shut_mark: fn(&mut Pen),
    pub signs: Signs,
}

pub fn no_mark(_: &mut Pen, _: &Stat, _: bool, col: [u16; 4]) -> [u16; 4] {
    col
}
pub fn no_pair(_: &mut Pen, _: &Pair) {}
pub fn no_wx(_: &mut Pen, _: &Wx) {}
pub fn no_shut(_: &mut Pen) {}

// ---------------------------------------------------------------- pieces

/// Where a text is held.
#[derive(Clone, Copy, PartialEq)]
pub enum A {
    L,
    M,
    R,
}

/// What lies beside a tile. The camera, the edge of the screen and empty slots are nothing.
#[derive(Clone, Copy, Default)]
pub struct Near {
    /// Colour of the tile there.
    left: Option<u16>,
    top: Option<u16>,
    /// A device on one cell in the same row: shares the surface (`Surface::Pills`).
    joined: [bool; 2],
    /// Below lies one of the same surface (`Surface::Halves`).
    same_below: bool,
}

/// Draws into one tile (or a part of one): positions from the corner of its cells.
pub struct Pen<'a, 'b> {
    pub c: &'a mut Canvas<'b>,
    pub t: &'a Theme,
    /// Colours of this kind of tile.
    pub k: Ink,
    x: i32,
    y: i32,
    pub w: i32,
    pub h: i32,
    near: Near,
}

impl<'a, 'b> Pen<'a, 'b> {
    fn draw(&self) -> &'static Draw {
        &self.t.style.draw
    }

    /// The tile in its cells.
    fn rect(&self) -> Rect {
        let i = self.draw().inset;
        (self.x + i, self.y + i, self.w - 2 * i, self.h - 2 * i)
    }

    /// For the part `r` of this tile.
    fn part(&mut self, r: Rect) -> Pen<'_, 'b> {
        let i = self.draw().inset;
        Pen { c: self.c, t: self.t, k: self.k, x: r.0 - i, y: r.1 - i, w: r.2 + 2 * i, h: r.3 + 2 * i, near: Near::default() }
    }

    /// Text with its baseline at `y`. Returns its width.
    #[inline(never)]
    pub fn put(&mut self, x: i32, y: i32, a: A, f: F, s: &str, col: u16) -> i32 {
        let f = self.t.font(f);
        let w = f.text_width(s);
        let x = x - match a {
            A::L => 0,
            A::M => w / 2,
            A::R => w,
        };
        self.c.text(&f, self.x + x, self.y + y - f.ascent as i32, s, col);
        w
    }

    /// Text in the first of `fonts` that has its characters and room for them, cut to `max` px.
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub fn fit(&mut self, x: i32, y: i32, a: A, fonts: &[F], max: i32, s: &str, col: u16) -> i32 {
        let ok = |f: F| {
            let f = self.t.font(f);
            f.has(s) && f.text_width(s) <= max
        };
        let f = fonts.iter().copied().find(|f| ok(*f)).unwrap_or(F::Label);
        let s = fit(&self.t.font(f), s, max);
        self.put(x, y, a, f, &s, col)
    }

    /// The first of `texts` that fits, small; the last one is cut.
    pub fn either(&mut self, x: i32, y: i32, a: A, max: i32, texts: &[String], col: u16) {
        let f = self.t.font(F::Label);
        let t = texts.iter().find(|t| f.text_width(t) <= max).or(texts.last());
        self.fit(x, y, a, &[], max, t.map_or("", |t| t), col);
    }

    #[inline(never)]
    pub fn icon(&mut self, x: i32, y: i32, size: Icons, ch: char, col: u16) {
        self.t.icon(self.c, self.x + x, self.y + y, size, ch, col);
    }

    #[inline(never)]
    pub fn rect_fill(&mut self, x: i32, y: i32, w: i32, h: i32, r: i32, col: u16) {
        self.c.round_rect(self.x + x, self.y + y, w, h, r, col);
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub fn arc(&mut self, cx: f32, cy: f32, r: f32, w: f32, from: f32, sweep: f32, round: bool, col: u16) {
        self.c.arc(self.x as f32 + cx, self.y as f32 + cy, r, w, from, sweep, round, col);
    }

    pub fn ring(&mut self, cx: i32, cy: i32, r: f32, w: f32, col: u16) {
        self.arc(cx as f32, cy as f32, r, w, 0.0, 1.0, false, col);
    }

    pub fn disc(&mut self, cx: i32, cy: i32, r: i32, col: u16) {
        self.rect_fill(cx - r, cy - r, 2 * r, 2 * r, r, col);
    }

    #[inline(never)]
    pub fn line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, w: f32, col: u16) {
        let (x, y) = (self.x as f32, self.y as f32);
        self.c.line(x + x0, y + y0, x + x1, y + y1, w, col);
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub fn frame(&mut self, x: i32, y: i32, w: i32, h: i32, r: i32, line: i32, dash: (i32, i32), part: f32, col: u16) {
        self.c.frame(self.x + x, self.y + y, w, h, r, line, dash, part, col);
    }

    /// Seconds in two digits that end at `x`, every digit in a cell of its own.
    pub fn seconds(&mut self, x: i32, y: i32, sec: i32, col: u16) {
        let f = self.t.font(F::Label);
        let cell = (0..10).map(|d| f.text_width(&d.to_string())).max().unwrap_or(10);
        for (i, d) in [sec / 10, sec % 10].into_iter().enumerate() {
            self.put(x - (2 - i as i32) * cell + cell / 2, y, A::M, F::Label, &d.to_string(), col);
        }
    }

    /// Up, stop or down with its middle at (x, y).
    pub fn sign(&mut self, x: i32, y: i32, i: usize, col: u16, scale: f32) {
        let (cx, cy) = (x as f32, y as f32);
        let up = if i == 0 { 1.0 } else { -1.0 };
        match self.draw().signs {
            Signs::Icons => self.icon(x, y, if scale > 1.0 { Icons::Large } else { Icons::Button }, pic::BUTTONS[i], col),
            Signs::Arrows if i != 1 => {
                self.line(cx, cy - 9.0, cx, cy + 9.0, 2.0, col);
                for s in [-1.0, 1.0] {
                    self.line(cx, cy - up * 9.0, cx + s * 7.0, cy - up * 2.0, 2.0, col);
                }
            }
            Signs::Arrows => self.frame(x - 8, y - 8, 16, 16, 0, 2, (0, 0), 1.0, col),
            Signs::Heads { w, line, .. } if i != 1 => {
                let (w, line) = (w * scale / 2.0, line * scale);
                for s in [-1.0, 1.0] {
                    self.line(cx, cy - up * w / 2.0, cx + s * w, cy + up * w / 2.0, line, col);
                }
            }
            Signs::Heads { line, stop, solid, .. } => {
                let s = (stop * scale) as i32;
                if solid {
                    self.rect_fill(x - s / 2, y - s / 2, s, s, s / 6, col);
                } else {
                    self.frame(x - s / 2, y - s / 2, s, s, 2, (line * scale + 0.5) as i32, (0, 0), 1.0, col);
                }
            }
        }
    }

    /// Moves on to what lies under the line at the top of the tile, in the style that has one.
    fn under_rule(&mut self) {
        if self.draw().surface == Surface::Rule && self.h >= 100 {
            (self.y, self.h) = (self.y + 8, self.h - 8);
        }
    }

    /// The tile's surface. Returns the colours on it: itself, value, label, icon.
    #[inline(never)]
    pub fn surface(&mut self, tone: Tone, unknown: bool) -> [u16; 4] {
        let col = colours(self.t, &self.k, tone);
        let d = self.draw();
        let (w, h, r) = (self.w, self.h, d.radius);
        let press = |p: &mut Self| {
            if tone == Tone::Press {
                p.rect_fill(4, 4, w - 8, h - 8, r.min(12), col[0]);
            }
        };
        let edge = match tone {
            Tone::On => self.k.fill[0],
            Tone::Warn => self.k.alarm[0],
            _ => self.k.line,
        };
        let i = d.inset;
        match d.surface {
            Surface::Card => self.rect_fill(i, i, w - 2 * i, h - 2 * i, r, col[0]),
            Surface::Outline(t) => {
                press(self);
                self.frame(i, i, w - 2 * i, h - 2 * i, r, t, if unknown { (8, 6) } else { (0, 0) }, 1.0, edge);
            }
            Surface::Flat => press(self),
            Surface::Lines { x, y0, y1, bar, broken } => {
                press(self);
                if self.near.left.is_some() {
                    self.rect_fill(0, y0, 2, y1 - y0 + h - 120, 0, self.k.line);
                }
                if matches!(tone, Tone::On | Tone::Warn) {
                    let (x, w) = (x, w - 2 * x);
                    if broken && tone == Tone::Warn {
                        self.rect_fill(x, 0, w * 36 / 100, bar, 0, edge);
                        self.rect_fill(x + w - w * 36 / 100, 0, w * 36 / 100, bar, 0, edge);
                    } else {
                        self.rect_fill(x, 0, w, bar, 0, edge);
                    }
                } else if self.near.top.is_some() {
                    self.rect_fill(16, 0, w - 32, 2, 0, self.k.line);
                }
            }
            Surface::Rule => {
                press(self);
                let len = w - if w > 160 { 28 } else { 14 };
                let (thick, col) = match tone {
                    Tone::On => (6, edge),
                    Tone::Warn => (6, edge),
                    _ => (2, self.k.text),
                };
                // closer to the edge where two or three are above each other
                let y = if h < 100 { 4 } else { 12 };
                if unknown {
                    (0..7).for_each(|k| self.rect_fill(14 + k * (len + 6) / 7, y, len / 10, 2, 0, col));
                } else {
                    self.rect_fill(14, y, len, thick, 0, col);
                }
            }
            Surface::Halves => {
                if self.near.same_below {
                    self.rect_fill(16, h - 2, w - 32, 2, 0, self.k.line);
                }
                if matches!(tone, Tone::On | Tone::Press) {
                    self.rect_fill(4, 4, w - 8, h - 8, r, col[0]);
                }
            }
            Surface::Layers => {
                let (under, round) = match (self.near.top, self.near.left) {
                    (Some(c), _) => (c, [r, r, 0, 0]),
                    (_, Some(c)) => (c, [r, 0, 0, r]),
                    _ => (col[0], [0; 4]),
                };
                // the neighbour's colour shows at the round corners only
                for (i, (dx, dy)) in [(0, 0), (w - r, 0), (w - r, h - r), (0, h - r)].into_iter().enumerate() {
                    if round[i] > 0 {
                        self.c.fill(self.x + dx, self.y + dy, r, r, under);
                    }
                }
                self.c.round_rect4(self.x, self.y, w, h, round, col[0]);
            }
            Surface::Pills => {
                let [l, rt] = self.near.joined;
                let (x0, x1) = (if l { 0 } else { i }, if rt { w } else { w - i });
                let (a, b) = (if l { 0 } else { r }, if rt { 0 } else { r });
                self.c.round_rect4(self.x + x0, self.y + i, x1 - x0, h - 2 * i, [a, b, b, a], self.k.card);
                if tone == Tone::Press {
                    self.rect_fill(i + 4, i + 4, w - 2 * i - 8, h - 2 * i - 8, r - 4, col[0]);
                }
            }
        }
        col
    }
}

/// Text with its baseline at `y`. Returns its width.
#[inline(never)]
fn put(c: &mut Canvas, f: &FontOf, x: i32, y: i32, t: &str, col: u16) -> i32 {
    c.text(f, x, y - f.ascent as i32, t, col)
}

fn put_right(c: &mut Canvas, f: &FontOf, x: i32, y: i32, t: &str, col: u16) {
    put(c, f, x - f.text_width(t), y, t, col);
}

/// How a tile stands out.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tone {
    Plain,
    /// Off, closed, dry: looks like `Plain` in most styles.
    Off,
    On,
    Warn,
    /// Its state is not known.
    Unknown,
    /// Just tapped.
    Press,
    /// Its device does not answer.
    Gone,
}

/// Colours of a tile: itself, value, label, icon.
fn colours(t: &Theme, k: &Ink, tone: Tone) -> [u16; 4] {
    let dim = t.style.draw.dim;
    match tone {
        Tone::On => t.pal.on,
        Tone::Warn => t.pal.warn,
        Tone::Press => [k.btn[0], k.btn[1], k.btn[1], k.btn[1]],
        Tone::Off if dim >= 2 => [k.card, k.label, k.label, k.label],
        Tone::Unknown if dim >= 1 => [k.card, k.label, k.label, k.label],
        Tone::Gone => [k.card, k.label, k.label, k.label],
        _ => [k.card, k.text, k.label, k.icon],
    }
}

/// Icon and its colour on a tile that says with these two that it is on or open.
fn lit(t: &Theme, s: &Stat, col: [u16; 4]) -> (char, u16) {
    if matches!(s.tone, Tone::On | Tone::Warn) { (t.filled(s.icon), col[1]) } else { (s.icon, col[3]) }
}

/// How much taller than the usual big digits those of this style are, by half.
fn taller(f: &FontOf, usual: i32) -> i32 {
    (f.ascent as i32 * 72 / 100 - usual) / 2
}

/// Icon, what it is, and its value; a unit the big digits cannot write goes beside them.
pub struct Stat {
    pub icon: char,
    pub label: String,
    pub value: String,
    pub unit: String,
    pub tone: Tone,
    /// Of a switch whose state is known.
    pub on: Option<bool>,
    /// Of a reading that has a scale (0..=1): percent, temperature from 10 to 40 degrees.
    pub level: Option<f32>,
}

impl Stat {
    fn new(icon: char, label: &str, value: &str, tone: Tone) -> Stat {
        Stat { icon, label: label.into(), value: value.into(), unit: String::new(), tone, on: None, level: None }
    }

    /// Nothing is known about it.
    pub fn blank(&self) -> bool {
        matches!(self.tone, Tone::Unknown | Tone::Gone)
    }

    /// Value and unit in one.
    pub fn full(&self) -> String {
        if self.unit.is_empty() { self.value.clone() } else { format!("{} {}", self.value, self.unit) }
    }
}

/// The values of one device.
pub struct Pair {
    pub icons: [char; 2],
    pub title: String,
    /// Two of them: text, colour, level (`Stat::level`).
    pub values: Vec<(String, u16, Option<f32>)>,
}

/// The biggest of `fonts` in which value and unit fit into `max` px. A device that is gone has no value,
/// only a small remark.
#[inline(never)]
fn value_font<'a>(t: &'a Theme, s: &Stat, max: i32, fonts: &[F]) -> FontOf<'a> {
    let small = t.font(F::Label);
    if s.tone == Tone::Gone {
        return small;
    }
    let max = max - unit_width(&small, s);
    let fits = |f: &FontOf| f.has(&s.value) && f.text_width(&s.value) <= max;
    fonts.iter().map(|f| t.font(*f)).find(fits).unwrap_or(small)
}

fn unit_width(small: &FontOf, s: &Stat) -> i32 {
    if s.unit.is_empty() { 0 } else { small.text_width(&s.unit) + 5 }
}

#[inline(never)]
fn value(c: &mut Canvas, t: &Theme, f: &FontOf, x: i32, y: i32, max: i32, s: &Stat, col: [u16; 4]) {
    let small = t.font(F::Label);
    let w = put(c, f, x, y, &fit(f, &s.value, max - unit_width(&small, s)), col[1]);
    put(c, &small, x + w + 5, y, &s.unit, col[2]);
}

/// A device on one cell as `Draw::one` says.
#[inline(never)]
pub fn one(p: &mut Pen, s: &Stat, col: [u16; 4]) {
    let d = p.draw();
    let max = if d.mid { 116 } else { 118 - d.one[0].name.0 };
    let lines = wrap(&p.t.font(F::Label), &s.label, max, 2);
    let two = lines.len() > 1;
    let at = &d.one[two as usize];
    let col = (d.mark)(p, s, two, col);
    if at.icon != (0, 0) {
        let ch = if matches!(s.tone, Tone::On | Tone::Warn) { p.t.filled(s.icon) } else { s.icon };
        p.icon(at.icon.0, at.icon.1, if two { Icons::Small } else { Icons::Tile }, ch, col[3]);
    }
    let a = if d.mid { A::M } else { A::L };
    for (i, l) in lines.iter().enumerate() {
        p.put(at.name.0, at.name.1 + 17 * i as i32, a, F::Label, l, col[2]);
    }
    let (x, y) = at.value;
    let fonts: &[F] = if s.tone == Tone::Gone { &[F::Label] } else { &[d.word, F::Value, F::Text] };
    if d.mid || s.unit.is_empty() {
        p.fit(x, y, a, fonts, max, &s.full(), col[1]);
    } else {
        let room = max - p.t.font(F::Label).text_width(&s.unit) - 5;
        let w = p.fit(x, y, a, fonts, room, &s.value, col[1]);
        p.put(x + w + 5, y, a, F::Label, &s.unit, col[2]);
    }
}

/// One device: by the size of the tile the icon over the name over the value, or beside them.
#[inline(never)]
fn stat(p: &mut Pen, s: &Stat) {
    let col = p.surface(s.tone, s.blank());
    if p.w <= 160 && (100..150).contains(&p.h) {
        return (p.draw().stat)(p, s, col);
    }
    p.under_rule();
    let (x, y, w, h) = p.rect();
    let (c, t) = (&mut *p.c, p.t);
    let small = t.font(F::Label);
    let (ch, icol) = lit(t, s, col);
    // name above the value: last line at `y`
    let name = |c: &mut Canvas, x: i32, y: i32, lines: &[String]| {
        for (i, n) in lines.iter().rev().enumerate() {
            put(c, &small, x, y - i as i32 * 17, n, col[2]);
        }
    };
    if h < 100 {
        // part of a group: name, value under it, a small icon in the corner
        put(c, &small, x + 13, y + 26, &fit(&small, &s.label, w - 21), col[2]);
        value(c, t, &value_font(t, s, w - 50, &[F::Value, F::Text]), x + 13, y + 56.min(h - 8), w - 50, s, col);
        t.icon(c, x + w - 23, y + h - 22, Icons::Small, ch, icol);
    } else if h < 150 {
        t.icon(c, x + 42, y + h / 2, Icons::Large, ch, icol);
        let tx = x + 84;
        let max = x + w - 14 - tx;
        let lines = wrap(&small, &s.label, max, 2);
        // a long name takes the room of the big digits
        let f = value_font(t, s, max, if lines.len() < 2 { &[F::Big, F::Value, F::Text] } else { &[F::Value, F::Text] });
        let (up, down, usual) = if f.ascent > 40 { (38, 84, 33) } else if lines.len() < 2 { (50, 79, 18) } else { (56, 86, 18) };
        let d = taller(&f, usual).max(0);
        let (up, down) = (up - d, down + d);
        name(c, tx, y + up, &lines);
        value(c, t, &f, tx, y + down, max, s, col);
    } else {
        let pad = if w < 200 { 14 } else { 18 };
        t.icon(c, x + pad + 24, y + pad + 24, Icons::Large, ch, icol);
        let (max, base) = (w - 2 * pad + 4, y + h - pad - 4);
        let f = value_font(t, s, max, if h >= 300 { &[F::Huge, F::Big, F::Value, F::Text] } else { &[F::Big, F::Value, F::Text] });
        value(c, t, &f, x + pad, base, max, s, col);
        name(c, x + pad, base - f.ascent as i32 * 72 / 100 - 14, &wrap(&small, &s.label, max, 3));
    }
}

/// `n` tiles in the place of one, `gap` apart: in rows, the first rows the ones with fewer, wider ones.
fn split(r: Rect, gap: i32, n: usize, i: usize) -> Rect {
    let (x, y, w, h) = r;
    let across = ((w + gap) / 128).max(1) as usize;
    let rows = n.div_ceil(across).max(1);
    let (base, extra) = (n / rows, n % rows);
    let (mut row, mut first) = (0, 0);
    let mut cols = if extra == rows { base + 1 } else { base };
    // the last `extra` rows hold one more
    while i >= first + cols {
        first += cols;
        row += 1;
        cols = base + (row >= rows - extra) as usize;
    }
    let part = |len: i32, k: usize, n: usize| (len + gap) * k as i32 / n as i32;
    let (x0, x1) = (part(w, i - first, cols), part(w, i - first + 1, cols));
    let (y0, y1) = (part(h, row, rows), part(h, row + 1, rows));
    (x + x0, y + y0, x1 - x0 - gap, y1 - y0 - gap)
}

/// Every device of `stats` on a tile of its own in the place of this one.
#[inline(never)]
pub fn tiles(p: &mut Pen, stats: &[Stat]) {
    let (r, gap, near) = (p.rect(), 2 * p.draw().inset, p.near);
    let mut last = p.k.card;
    for (i, s) in stats.iter().enumerate() {
        let part = split(r, gap, stats.len(), i);
        let (first_col, first_row) = (part.0 == r.0, part.1 == r.1);
        let mut q = p.part(part);
        q.near.left = if first_col { near.left } else { Some(last) };
        q.near.top = if first_row { near.top } else { Some(last) };
        last = colours(q.t, &q.k, s.tone)[0];
        stat(&mut q, s);
    }
}

/// Two devices side by side on one surface.
pub fn side_by_side(p: &mut Pen, stats: &[Stat]) {
    p.surface(Tone::Plain, false);
    let (x, w) = (p.x, p.w / stats.len() as i32);
    for (i, s) in stats.iter().enumerate() {
        let col = colours(p.t, &p.k, s.tone);
        let mut q = Pen { c: p.c, t: p.t, k: p.k, x: x + i as i32 * w, y: p.y, w, h: p.h, near: Near::default() };
        (q.draw().stat)(&mut q, s, col);
    }
}

/// Rows of icon, name and value on one tile.
#[inline(never)]
fn list(p: &mut Pen, rows: &[(Option<char>, String, String, u16)]) {
    p.surface(Tone::Plain, false);
    p.under_rule();
    let (x, y, w, h) = p.rect();
    let (c, t, k) = (&mut *p.c, p.t, p.k);
    let n = rows.len().max(1) as i32;
    let row = ((h - 14) / n).min(44);
    let small = t.font(F::Label);
    let vf = if row >= 34 { t.font(F::Text) } else { small };
    let y0 = y + (h - row * n) / 2;
    for (i, (icon, name, value, col)) in rows.iter().enumerate() {
        let mid = y0 + i as i32 * row + row / 2;
        let mut lx = x + 14;
        if let Some(ch) = icon {
            t.icon(c, lx + 10, mid, Icons::Small, *ch, k.icon);
            lx += 28;
        }
        let v = fit(&vf, value, w * 6 / 10);
        put_right(c, &vf, x + w - 14, mid + if row >= 34 { 7 } else { 6 }, &v, *col);
        put(c, &small, lx, mid + 6, &fit(&small, name, x + w - 24 - vf.text_width(&v) - lx), k.label);
    }
}

// ---------------------------------------------------------------- tiles

#[inline(never)]
fn switch(w: &Widget, press: bool) -> Stat {
    if !up(w) {
        return Stat::new(icon_of(w), &w.name, "Mất kết nối", Tone::Gone);
    }
    let on = widgets::is_on(w);
    let (value, tone) = match on {
        Some(true) => ("Bật", Tone::On),
        Some(false) => ("Tắt", Tone::Off),
        None => ("Chưa rõ", Tone::Unknown),
    };
    Stat { on, ..Stat::new(icon_of(w), &w.name, value, if press { Tone::Press } else { tone }) }
}

#[inline(never)]
fn contact(w: &Widget) -> Stat {
    if !up(w) {
        return Stat::new(icon_of(w), &w.name, "Mất kết nối", Tone::Gone);
    }
    let (text, tone) = match widgets::is_on(w) {
        Some(true) => (widgets::text(w), Tone::Warn),
        Some(false) => (widgets::text(w), Tone::Off),
        None => ("Chưa rõ".to_string(), Tone::Unknown),
    };
    Stat::new(icon_of(w), &w.name, &text, tone)
}

/// Where a reading lies on its scale, if its unit has one.
fn level(w: &Widget) -> Option<f32> {
    let v = widgets::number(w)? as f32;
    match widgets::unit(w) {
        "%" => Some((v / 100.0).clamp(0.0, 1.0)),
        "°C" | "°" => Some(((v - 10.0) / 30.0).clamp(0.0, 1.0)),
        _ => None,
    }
}

#[inline(never)]
fn sensor(w: &Widget) -> Stat {
    let num = widgets::number(w).filter(|_| up(w)).map(widgets::fmt_num);
    let Some(num) = num else {
        let t = widgets::text(w);
        return Stat::new(icon_of(w), &w.name, if t == "–" { "Chưa có số" } else { &t }, Tone::Gone);
    };
    let unit = widgets::unit(w).to_string();
    let joined = unit.starts_with('°') || unit.starts_with('%');
    let mut s = Stat { level: level(w), ..Stat::new(icon_of(w), &w.name, &num, Tone::Plain) };
    if joined {
        s.value += &unit;
    } else {
        s.unit = unit;
    }
    s
}

fn unset(kind: &str) -> Stat {
    Stat::new(' ', kind, "Chưa gán", Tone::Gone)
}

pub fn group_cell(t: &Theme, cells: Rect, n: usize, i: usize) -> Rect {
    let g = t.style.draw.inset;
    split((cells.0 + g, cells.1 + g, cells.2 - 2 * g, cells.3 - 2 * g), 2 * g, n, i)
}

/// 1–4 sensors of a room: a tile each where there is room, else a list.
fn indoor(p: &mut Pen, ids: &[String], all: &[Widget]) {
    let of = |id: &String| widget(all, id).map_or_else(|| unset("Trong nhà"), sensor);
    let stats: Vec<Stat> = ids.iter().map(of).collect();
    if stats.len() == 2 && p.w == 256 && p.h == 120 {
        return (p.draw().room)(p, &stats);
    }
    if split(p.rect(), 2 * p.draw().inset, ids.len(), ids.len() - 1).3 >= 100 {
        return tiles(p, &stats);
    }
    let rows: Vec<_> = stats.into_iter().map(|s| (Some(s.icon), s.full(), s.label, colours(p.t, &p.k, s.tone)[1])).map(|(i, v, l, c)| (i, l, v, c)).collect();
    list(p, &rows);
}

/// All readings of one device: what the names share as the title, then the values.
fn device(p: &mut Pen, ids: &[String], all: &[Widget]) {
    let ws: Vec<&Widget> = ids.iter().filter_map(|id| widget(all, id)).collect();
    if ws.is_empty() {
        return stat(p, &unset("Cảm biến tổng"));
    }
    let names: Vec<&str> = ws.iter().map(|w| w.name.as_str()).collect();
    let (title, labels) = shared_name(&names).unwrap_or(("Cảm biến".into(), names.iter().map(|n| n.to_string()).collect()));
    let mut first = title.chars();
    let title: String = first.next().into_iter().flat_map(char::to_uppercase).chain(first).collect();
    let n = ws.len();
    if !ws.iter().any(|w| up(w)) {
        return stat(p, &Stat::new(icon_of(ws[0]), &title, "Mất kết nối", Tone::Gone));
    }
    let one_cell = p.w <= 160 && (100..150).contains(&p.h);
    if n == 1 && one_cell {
        return stat(p, &Stat { label: title, ..sensor(ws[0]) });
    }
    p.surface(Tone::Plain, false);
    let k = p.k;
    // the thermometer says that it is a temperature
    let texts: Vec<(String, u16)> = ws.iter().map(|w| if up(w) { (widgets::text(w).replace("°C", "°"), k.text) } else { ("–".into(), k.label) }).collect();
    if n == 2 && one_cell {
        let values = texts.into_iter().zip(&ws).map(|((t, c), w)| (t, c, level(w).filter(|_| up(w)))).collect();
        return pair(p, &Pair { icons: [icon_of(ws[0]), icon_of(ws[1])], title, values });
    }
    p.under_rule();
    let (x, y, w, h) = p.rect();
    let (c, t) = (&mut *p.c, p.t);
    let small = t.font(F::Label);
    // the biggest font in which every value fits into `max` px
    let font = |fonts: &[F], max: i32| {
        fonts.iter().map(|f| t.font(*f)).find(|f| texts.iter().all(|v| f.has(&v.0) && f.text_width(&v.0) <= max)).unwrap_or(small)
    };
    if one_cell {
        // icon and title on top, the values under each other, four of them in pairs
        t.icon(c, x + 23, y + 20, Icons::Small, icon_of(ws[0]), k.icon);
        put_right(c, &small, x + w - 14, y + 26, &fit(&small, &title, w - 62), k.label);
        let cols = if n == 4 { 2 } else { 1 };
        let f = font(&[F::Text], (w - 24) / cols - 2);
        let (y0, step) = if n == 3 { (52, 23) } else { (66, 28) };
        for (i, (v, col)) in texts.iter().enumerate() {
            let ty = y + y0 + i as i32 / cols * step;
            if i as i32 % cols == 0 {
                put(c, &f, x + 13, ty, v, *col);
            } else {
                put_right(c, &f, x + w - 11, ty, &fit(&f, v, w - 28 - f.text_width(&texts[i - 1].0)), *col);
            }
        }
        return;
    }
    let pad = if w < 200 { 13 } else { 18 };
    put(c, &small, x + pad, y + if h < 150 { 27 } else { 32 }, &fit(&small, &title, w - 2 * pad), k.label);
    let top = y + if h < 150 { 34 } else { 44 };
    let cols = if h < 150 && n < 4 { n } else if h < 150 { 2 } else if w >= 360 && n > 1 { 2 } else { 1 };
    let rows = n.div_ceil(cols);
    let (cw, ch) = ((w - 2 * pad + 8) / cols as i32, (y + h - 8 - top) / rows as i32);
    for (i, (w, (v, col))) in ws.iter().zip(&texts).enumerate() {
        let (cx, cy) = (x + pad + (i % cols) as i32 * cw, top + (i / cols) as i32 * ch);
        let mid = cy + ch / 2;
        let icol = if up(w) { k.icon } else { k.label };
        if ch >= 80 && cw >= 170 {
            t.icon(c, cx + 24, mid, Icons::Large, icon_of(w), icol);
            let f = font(&[F::Big, F::Value, F::Text], cw - 70);
            let d = taller(&f, 33);
            put(c, &small, cx + 62, mid - 16 - d, &fit(&small, &labels[i], cw - 70), k.label);
            put(c, &f, cx + 62, mid + 27 + d, v, *col);
        } else if ch < 50 {
            t.icon(c, cx + 10, mid, Icons::Small, icon_of(w), icol);
            put(c, &font(&[F::Text], cw - 34), cx + 27, mid + 7, v, *col);
        } else if cw >= 108 {
            t.icon(c, cx + 13, mid, Icons::Tile, icon_of(w), icol);
            put(c, &font(&[F::Value, F::Text], cw - 42), cx + 36, mid + 8, v, *col);
        } else {
            t.icon(c, cx + 10, cy + 17, Icons::Small, icon_of(w), icol);
            put(c, &font(&[F::Value, F::Text], cw - 6), cx, cy + ch - 9, v, *col);
        }
    }
}

/// Two readings of one device on one cell, as `Draw::pair` says.
fn pair(p: &mut Pen, v: &Pair) {
    let d = p.draw();
    let at = &d.pair;
    (d.pair_mark)(p, v);
    if at.icon != (0, 0) {
        p.icon(at.icon.0, at.icon.1, Icons::Tile, v.icons[0], p.k.icon);
    }
    let (x, y, a) = at.name;
    let max = match a {
        A::L => 120 - x,
        A::M => 116,
        A::R => x - 52,
    };
    p.fit(x, y, a, &[F::Label], max, &v.title, if d.strong { p.k.text } else { p.k.label });
    let a = if d.mid { A::M } else { A::L };
    // both in the same font
    let max = if !d.mid { 122 - at.values[0].0 } else if at.values[0].0 == 64 { 112 } else { 60 };
    let font = [at.font, F::Text, F::Label].into_iter().find(|f| {
        let f = p.t.font(*f);
        v.values.iter().all(|v| f.has(&v.0) && f.text_width(&v.0) <= max)
    });
    for ((x, y), (text, col, _)) in at.values.into_iter().zip(&v.values) {
        p.fit(x, y, a, &[font.unwrap_or(F::Label)], max, text, *col);
    }
}

/// Button `i` of a shutter tile.
pub fn shutter_btn(t: &Theme, cells: Rect, i: usize) -> Rect {
    let (x, y, w, h) = cells;
    let at = &t.style.draw.shut;
    if w == 256 && h == 120 {
        return (x + at.x[i], y + at.y, at.w, at.h);
    }
    let top = if h < 150 { 42 } else { 52 };
    let bw = (w - 24 - 2 * 5) / 3;
    (x + 12 + i as i32 * (bw + 5), y + top, bw, h - top - 12)
}

fn shutter(p: &mut Pen, slot: usize, w: &Widget) {
    let ok = up(w);
    let at = &p.draw().shut;
    let usual = p.w == 256 && p.h == 120;
    p.surface(Tone::Plain, !ok);
    let k = p.k;
    let gone = "Mất kết nối";
    if usual {
        (p.draw().shut_mark)(p);
        let (x, y, a, strong) = at.name;
        let col = if strong { k.text } else { k.label };
        if a == A::M {
            let text = if ok { w.name.clone() } else { format!("{}: {}", w.name, gone.to_lowercase()) };
            p.fit(x, y, a, &[F::Label], 224, &text, col);
        } else {
            let mut max = 238 - x;
            if !ok {
                max -= p.put(238, y, A::R, F::Label, gone, k.text) + 10;
            }
            p.fit(x, y, a, &[F::Label], max, &w.name, col);
        }
    } else {
        let f = if p.h < 150 { F::Label } else { F::Text };
        let base = if p.h < 150 { 29 } else { 36 };
        let mut max = p.w - 36;
        if !ok {
            max -= p.put(p.w - 18, base, A::R, F::Label, gone, k.text) + 10;
        }
        let name = fit(&p.t.font(f), &w.name, max);
        p.put(18, base, A::L, f, &name, k.label);
    }
    for (i, label) in ["Mở", "Dừng", "Đóng"].into_iter().enumerate() {
        let (x, y, w, h) = shutter_btn(p.t, (0, 0, p.w, p.h), i);
        let press = ok && pressed(slot, i);
        let [edge, sign] = (at.ink)(&k);
        let r = if usual { at.r } else { at.r.min(h / 3) };
        if press || at.line == 0 {
            p.rect_fill(x, y, w, h, r, if press { k.fill[0] } else { k.btn[0] });
        } else if at.line > 0 {
            let edge = if ok { edge } else { k.line };
            if w == h && r >= w / 2 {
                p.ring(x + w / 2, y + h / 2, (w - at.line) as f32 / 2.0, at.line as f32, edge);
            } else {
                p.frame(x, y, w, h, r, at.line, (0, 0), 1.0, edge);
            }
        }
        if at.line < 0 && !usual && i > 0 {
            p.rect_fill(x - 4, y + 14, 2, h - 28, 0, k.line);
        }
        let fg = match (press, ok) {
            (true, _) => k.fill[1],
            (_, true) => sign,
            // the name says that it does not answer
            _ => mix(if at.line == 0 { k.btn[0] } else { k.card }, sign, 110),
        };
        let (cx, cy) = (x + w / 2, y + h / 2);
        if h < 100 {
            p.sign(cx, cy, i, fg, 1.0);
        } else {
            p.sign(cx, cy - 14, i, fg, 1.3);
            p.put(cx, cy + 32, A::M, F::Label, label, fg);
        }
    }
}

/// The weather as the tile shows it.
pub struct Wx {
    pub temp: String,
    pub words: &'static str,
    /// Low to high of the day, or when the old reading is from.
    pub range: String,
    pub range_col: u16,
    pub lo: String,
    pub hi: String,
    pub old: bool,
    /// Where the temperature lies between low and high.
    pub level: f32,
}

fn weather_tile(p: &mut Pen) {
    let wx = weather::get();
    let Some(wx) = wx.filter(|_| super::coords().is_some()) else {
        p.surface(Tone::Plain, true);
        let k = p.k;
        let (head, msg) = match (super::coords(), weather::error()) {
            (None, _) => ("Chưa đặt vị trí", "Nhập toạ độ nhà trên trang web".to_string()),
            (_, e) if e.is_empty() => ("Thời tiết", "Đang lấy dữ liệu…".to_string()),
            (_, e) => ("Chưa có thời tiết", e),
        };
        p.under_rule();
        p.fit(22, 42, A::L, &[F::Text], p.w - 40, head, k.text);
        for (i, l) in wrap(&p.t.font(F::Label), &msg, p.w - 40, ((p.h - 58) / 20).max(1) as usize).iter().enumerate() {
            p.put(22, 68 + i as i32 * 20, A::L, F::Label, l, k.label);
        }
        return;
    };
    p.surface(Tone::Plain, false);
    let k = p.k;
    let stale = wx.old || !weather::error().is_empty();
    let sky_text = weather::describe(wx.code);
    let taken = weather::taken(&wx);
    let ch = sky(wx.code, wx.day);
    let range = format!("{} – {}", deg(wx.lo), deg(wx.hi));
    let (line, line_col) = if stale { (format!("lúc {taken}"), k.alert) } else { (range.clone(), k.label) };
    if p.w == 256 && p.h == 120 {
        let span = (wx.hi - wx.lo).max(1.0);
        let v = Wx {
            temp: deg(wx.temp),
            words: sky_text,
            range: line,
            range_col: line_col,
            lo: deg(wx.lo),
            hi: deg(wx.hi),
            old: stale,
            level: ((wx.temp - wx.lo) / span).clamp(0.0, 1.0),
        };
        let d = p.draw();
        (d.wx_mark)(p, &v);
        let at = &d.wx;
        let room = |x: i32, a: A| match a {
            A::L => 246 - x,
            A::M => 2 * (252 - x),
            A::R => x - 10,
        };
        if at.icon.0 > 0 {
            p.icon(at.icon.0, at.icon.1, at.icon.2, ch, k.icon);
        }
        let (x, y, a, f) = at.temp;
        p.put(x, y, a, f, &v.temp, k.text);
        let (x, y, a) = at.range;
        let used = if x > 0 { p.put(x, y, a, F::Label, &v.range, line_col) } else { 0 };
        let same_line = at.words.1 == y;
        let (x, y, a, f, strong) = at.words;
        if x > 0 {
            p.fit(x, y, a, &[f], if same_line { 236 - x - used.max(66) } else { room(x, a) }, sky_text, if strong { k.text } else { k.label });
        }
        // an old reading takes more room, and the air is as old
        if let Some(q) = air::now().filter(|_| !stale) {
            let (x, y, a) = at.air;
            let (f, t) = (p.t.font(F::Label), q.short());
            let w = f.text_width(&t) + quotes::FACE;
            let x = x - match a {
                A::L => 0,
                A::M => w / 2,
                A::R => w,
            };
            quotes::air(p.c, &f, p.x + x, p.y + y, q.level(), &t, k.air[q.level()]);
        }
        return;
    }
    p.under_rule();
    let (x, y, w, h) = p.rect();
    let (c, t) = (&mut *p.c, p.t);
    let (small, text, val) = (t.font(F::Label), t.font(F::Text), t.font(F::Value));
    let huge = t.font(F::Huge);
    // the air quality has the place of the time, which matters once the reading is old
    let q = air::now().filter(|_| !stale);
    let updated = format!("cập nhật {taken}");
    if h < 150 {
        t.icon(c, x + 58, y + 56, Icons::SkyBig, ch, k.icon);
        let tx = x + 122;
        let sx = tx + put(c, &huge, tx, y + 82, &deg(wx.temp), k.text) + 14;
        let max = x + w - 12 - sx;
        let f = if text.text_width(sky_text) <= max { text } else { small };
        // three lines with the air quality, else two
        let at = if q.is_some() { [40, 65, 90] } else { [52, 77, 0] };
        put(c, &f, sx, y + at[0], &fit(&f, sky_text, max), k.text);
        put(c, &small, sx, y + at[1], &fit(&small, &line, max), line_col);
        if let Some(q) = q {
            quotes::air(c, &small, sx, y + at[2], q.level(), &q.fitting(|t| small.text_width(t) <= max - quotes::FACE), k.air[q.level()]);
        }
        return;
    }
    // two rows and more: icon and temperature, the words, then the rain of the next hours if it fits
    t.icon(c, x + 58, y + 58, Icons::SkyBig, ch, k.icon);
    let tx = x + 110;
    let tw = put(c, &huge, tx, y + 84, &deg(wx.temp), k.text);
    let air = format!("Ẩm {}%, gió {} km/h", wx.hum, wx.wind.round() as i32);
    let hilo = format!("Cao {}, thấp {}", deg(wx.hi), deg(wx.lo));
    let mut ly = y + 134;
    let old_col = if stale { k.alert } else { q.map_or(k.label, |q| k.air[q.level()]) };
    if w >= 360 {
        let (sx, max) = (tx + tw + 14, x + w - 12 - tx - tw - 14);
        let f = if val.text_width(sky_text) <= max { val } else { text };
        put(c, &f, sx, y + 54, &fit(&f, sky_text, max), k.text);
        put(c, &small, sx, y + 81, &fit(&small, &range, max), k.label);
        put(c, &small, x + 18, y + 124, &fit(&small, &air, w / 2 - 20), k.label);
        let max = w / 2 - 20;
        if let Some(q) = q {
            let t = q.fitting(|t| small.text_width(t) <= max - quotes::FACE);
            quotes::air(c, &small, x + w - 18 - small.text_width(&t) - quotes::FACE, y + 124, q.level(), &t, old_col);
        } else {
            put_right(c, &small, x + w - 18, y + 124, &fit(&small, &updated, max), old_col);
        }
        ly = y + 124;
    } else {
        let f = if val.text_width(sky_text) <= w - 32 { val } else { text };
        put(c, &f, x + 18, ly, &fit(&f, sky_text, w - 32), k.text);
        for (l, col) in [(&hilo, k.label), (&air, k.label)] {
            ly += 24;
            put(c, &small, x + 18, ly, &fit(&small, l, w - 32), col);
        }
        ly += 24;
        if let Some(q) = q {
            quotes::air(c, &small, x + 18, ly, q.level(), &q.fitting(|t| small.text_width(t) <= w - 32 - quotes::FACE), old_col);
        } else {
            put(c, &small, x + 18, ly, &fit(&small, &updated, w - 32), old_col);
        }
    }
    let top = ly + 20;
    let bars = y + h - 34 - top;
    if bars < 44 || wx.rain.is_empty() {
        return;
    }
    let colw = (w - 24) / wx.rain.len() as i32;
    for (i, (hour, chance)) in wx.rain.iter().enumerate() {
        let cx = x + 12 + i as i32 * colw + colw / 2;
        let bh = ((bars - 20) * *chance as i32 / 100).max(4);
        let line = |c: &mut Canvas, y: i32, t: &str, col: u16| put(c, &small, cx - small.text_width(t) / 2, y, t, col);
        line(c, top + bars - bh - 7, &format!("{chance}%"), if *chance >= 50 { k.text } else { k.label });
        c.round_rect(cx - 9, top + bars - bh, 18, bh, 6, if *chance > 0 { k.fill[0] } else { k.line });
        line(c, y + h - 14, &format!("{hour}h"), k.label);
    }
}

/// Exchange rates and stock prices: the same in every style but for its colours, fonts and surface.
fn prices(p: &mut Pen, tile: &Tile) {
    p.surface(Tone::Plain, false);
    let cells = ((p.w + 8) / 128, (p.h + 8) / 120);
    p.under_rule();
    let r = p.rect();
    let (t, k) = (p.t, p.k);
    let face = quotes::Face {
        small: t.font(F::Label),
        text: t.font(F::Text),
        value: t.font(F::Value),
        big: t.font(F::Big),
        fg: k.text,
        muted: k.label,
        alert: k.alert,
        line: k.line,
        trend: k.trend,
    };
    quotes::tile(p.c, &face, r, cells, &tile.t, &tile.c, tile.tr);
}

/// Date and time in words and figures.
pub struct Now {
    pub hour: u32,
    pub min: u32,
    pub sec: i32,
    /// 0 = Monday.
    pub wd: usize,
    /// "15:26", "Thứ Ba", "22/12/2026", "22/12", "2026".
    pub time: String,
    pub weekday: &'static str,
    pub date: String,
    pub day: String,
    pub year: String,
    /// "14/11", "14/11 âm lịch", "Bính Ngọ", "Năm Bính Ngọ"; "Mùng 1" and "Ngày rằm" take the year's place.
    pub lunar: String,
    pub lunar_long: String,
    pub lunar_year: String,
    pub lunar_note: String,
    /// Local time in seconds.
    pub at: i64,
}

impl Now {
    fn get() -> Option<Now> {
        let at = rules::local_now()?;
        let (yy, mm, dd, wd) = lunar::civil(at);
        let lu = lunar::from_solar(dd, mm, yy);
        let lunar = format!("{}/{}", lu.day, lu.month);
        let special = match lu.day {
            1 => Some("Mùng 1"),
            15 => Some("Ngày rằm"),
            _ => None,
        };
        let year = lu.year_name();
        Some(Now {
            hour: (at / 3600).rem_euclid(24) as u32,
            min: (at / 60).rem_euclid(60) as u32,
            sec: at.rem_euclid(60) as i32,
            wd: wd as usize,
            time: super::hhmm(at),
            weekday: WEEKDAY[wd as usize],
            date: format!("{dd}/{mm}/{yy}"),
            day: format!("{dd}/{mm}"),
            year: yy.to_string(),
            lunar_long: format!("{lunar} {}", if lu.leap { "nhuận" } else { "âm lịch" }),
            lunar,
            lunar_note: special.map_or(format!("Năm {year}"), str::to_string),
            lunar_year: special.map_or(year.to_string(), str::to_string),
            at,
        })
    }

    /// Lunar date and year in a line, as long as there is room.
    pub fn lunar_line(&self, sep: &str) -> [String; 3] {
        [format!("{}{sep}{}", self.lunar_long, self.lunar_note), format!("{}{sep}{}", self.lunar_long, self.lunar_year), self.lunar_long.clone()]
    }

    /// Seconds as part of the minute.
    pub fn part(&self) -> f32 {
        self.sec as f32 / 60.0
    }
}

fn clock(p: &mut Pen) {
    let Some(now) = Now::get() else {
        p.surface(Tone::Plain, true);
        p.under_rule();
        p.put(22, 62, A::L, F::Big, "--:--", p.k.label);
        p.fit(22, 94, A::L, &[F::Label], p.w - 40, "Chưa có giờ mạng", p.k.label);
        return;
    };
    if p.w == 256 && p.h == 240 {
        return (p.draw().clock)(p, &now);
    }
    clock_tiles(p, &now);
}

/// Time on one tile, the date and the lunar date on their own.
#[inline(never)]
pub fn clock_tiles(p: &mut Pen, now: &Now) {
    let (x, y, w, h) = p.rect();
    let gap = 2 * p.draw().inset.max(4);
    // 1 row of 2 cells has room for the time alone: the dates in a line under it
    let single = h < 150 && w < 360;
    let time = match () {
        _ if single => (x, y, w, h),
        _ if h < 150 => (x, y, 256 - gap, h),
        _ => (x, y, w, h - 120 * if h >= 340 && w < 360 { 2 } else { 1 }),
    };
    let near = p.near;
    let mut q = p.part(time);
    q.near = near;
    q.surface(Tone::Plain, false);
    let k = p.k;
    let rule = if p.draw().surface == Surface::Rule { 8 } else { 0 };
    let (tx, th) = (time.0 - p.x + if w >= 360 && h >= 150 { 24 } else { 14 }, time.3);
    let base = y - p.y + if single { 68 + rule } else { th / 2 + 26 + rule / 2 };
    // the seconds: right of the digits, or in the corner above them where the widest time leaves no room
    let (huge, small) = (p.t.font(F::Huge), p.t.font(F::Label));
    let widest = |f: &FontOf, s: fn(i32) -> String| (0..10).map(|d| f.text_width(&s(d))).max().unwrap_or(0);
    let right = time.0 - p.x + time.2 - 14;
    let beside = tx + widest(&huge, |d| format!("{d}{d}:{d}{d}")) + 6 + widest(&small, |d| format!("{d}{d}")) <= right;
    let above = !beside && base - huge.ascent as i32 * 72 / 100 >= 32;
    let base = if above { base + 4 } else { base };
    p.put(tx, base, A::L, F::Huge, &now.time, k.text);
    if beside || above {
        p.seconds(right, if above { y - p.y + 28 } else { base - 34 }, now.sec, k.label);
    }
    let (left, right) = (x - p.x, x - p.x + w);
    if single {
        const SHORT: [&str; 7] = ["T2", "T3", "T4", "T5", "T6", "T7", "CN"];
        p.put(left + 17, y - p.y + 98 + rule, A::L, F::Label, &format!("{}, {}", SHORT[now.wd], now.day), k.label);
        p.put(right - 14, y - p.y + 98 + rule, A::R, F::Label, &now.lunar_long, k.label);
        return;
    }
    let cards = [[now.weekday, &now.day, &now.year], ["Âm lịch", &now.lunar, &now.lunar_year]].map(|c| c.map(str::to_string));
    // beside the time in one row, under it in more; a tall narrow tile has them under each other
    let places: Vec<Rect> = if h < 150 {
        let rest = (x + 256, y, w - 256, h);
        if rest.2 >= 248 { vec![split(rest, gap, 2, 0), split(rest, gap, 2, 1)] } else { vec![rest] }
    } else if h - th > 130 {
        vec![(x, y + th + 8, w, 112), (x, y + th + 128, w, 112)]
    } else {
        let half = (w - gap) / 2;
        vec![(x, y + th + 8, half, 112), (x + half + gap, y + th + 8, w - half - gap, 112)]
    };
    let alone = places.len() == 1;
    for (r, mut d) in places.into_iter().zip(cards) {
        let mut q = p.part(r);
        q.surface(Tone::Plain, false);
        q.under_rule();
        let i = q.draw().inset;
        if alone {
            d[2] = format!("{} âm", now.lunar);
        }
        for (text, f, dx, dy, col) in [(&d[0], F::Label, 13, 30, k.label), (&d[1], F::Value, 12, 65, k.text), (&d[2], F::Label, 13, 94, k.label)] {
            q.fit(i + dx, i + dy, A::L, &[f], r.2 - 18, text, col);
        }
    }
}

fn system(p: &mut Pen) {
    let m = sysmon::get();
    let rssi = net::rssi();
    let k = p.k;
    let rows = [
        ("Wi-Fi", if rssi == 0 { "Mất kết nối".into() } else { format!("{rssi} dBm") }, rssi == 0 || rssi < -75),
        ("CPU", format!("{}% / {}%", m.cpu[0], m.cpu[1]), m.cpu[0] > 90 || m.cpu[1] > 90),
        ("RAM", format!("{} KB trống", m.ram_free >> 10), m.ram_free < 20 * 1024),
        ("Chip", if m.temp_c.is_nan() { "–".into() } else { format!("{:.0}°C", m.temp_c) }, !m.temp_c.is_nan() && m.temp_c > 70.0),
        ("Camera", format!("{} fps", widgets::fmt_num(cam::fps() as f64)), false),
    ];
    list(p, &rows.map(|(name, v, bad)| (None, name.to_string(), v, if bad { k.alert } else { k.text })));
}

/// Row `i` of the automation tile; the title is above the first.
pub fn rule_row(cells: Rect, i: usize) -> Rect {
    (cells.0 + 12, cells.1 + 48 + i as i32 * 45, cells.2 - 24, 40)
}

pub fn rule_rows(cells: Rect) -> usize {
    ((cells.3 - 53) / 45).max(0) as usize
}

fn rule_tile(p: &mut Pen, slot: usize) {
    p.surface(Tone::Plain, false);
    let k = p.k;
    let (w, cells) = (p.w, (0, 0, p.w, p.h));
    p.put(18, 34, A::L, F::Text, "Tự động", k.text);
    let all = rules::get();
    if all.is_empty() {
        p.fit(18, 70, A::L, &[F::Label], w - 36, "Chưa có kịch bản", k.label);
        return;
    }
    let n = rule_rows(cells);
    if all.len() > n {
        p.put(w - 18, 34, A::R, F::Label, &format!("còn {} nữa", all.len() - n), k.label);
    }
    let small = p.t.font(F::Label);
    let pw = small.text_width("Bật").max(small.text_width("Tắt")) + 20;
    let round = p.draw().radius.min(14);
    for (i, ru) in all.iter().enumerate().take(n) {
        let (x, y, w, h) = rule_row(cells, i);
        let [bg, fg] = if pressed(slot, i) { k.fill } else { k.row() };
        p.rect_fill(x, y, w, h, round, bg);
        let (label, pill, ink) = if ru.on { ("Bật", k.fill[0], k.fill[1]) } else { ("Tắt", k.card, k.label) };
        p.rect_fill(x + w - 6 - pw, y + 6, pw, h - 12, round, pill);
        p.put(x + w - 6 - pw / 2, y + 26, A::M, F::Label, label, ink);
        p.fit(x + 12, y + 26, A::L, &[F::Label], w - 28 - pw, &ru.name, fg);
    }
}

/// The camera tile without a picture: why, or how to reach the set-up page.
fn camera(c: &mut Canvas, t: &Theme, r: Rect, frame: Option<&[u16]>) {
    let (x, y, w, h) = r;
    if let Some(px) = frame {
        return c.blit(x, y, w, h, px);
    }
    let k = &t.pal.page;
    c.fill(x, y, w, h, t.pal.bg);
    let (small, text, val) = (t.font(F::Label), t.font(F::Text), t.font(F::Value));
    let cx = x + w / 2;
    let mid = |c: &mut Canvas, f: &FontOf, y: i32, s: &str, col: u16| {
        let s = fit(f, s, w - 40);
        put(c, f, cx - f.text_width(&s) / 2, y, &s, col);
    };
    if net::ap_active() {
        let mut ty = y + h / 2 - 90;
        mid(c, &val, ty, "Cài đặt qua điện thoại", k.text);
        ty += 48;
        for (name, v) in [("Nối Wi-Fi", net::ap_ssid()), ("Mật khẩu", net::AP_PASS.to_string()), ("Mở trình duyệt", net::ap_url())] {
            mid(c, &small, ty, name, k.label);
            mid(c, &text, ty + 26, &v, k.text);
            ty += 62;
        }
        return;
    }
    t.icon(c, cx, y + h / 2 - 26, Icons::Large, pic::CAMERA, k.icon);
    let msg = if cam::state() == cam::CamState::Playing { "Chưa có hình camera".to_string() } else { cam::message() };
    mid(c, &text, y + h / 2 + 30, &msg, k.label);
}

// ---------------------------------------------------------------- a slot of the layout

/// What a tile is about: its colours in the styles that tell the kinds apart.
fn family(t: &Tile, all: &[Widget]) -> Fam {
    match t.t.as_str() {
        "clk" => Fam::Clock,
        "wx" => Fam::Sky,
        "in" => Fam::Room,
        "sen" | "dev" => Fam::Sensor,
        "sw" | "grp" => Fam::Power,
        "con" => match t.w.first().and_then(|id| widget(all, id)).map(icon_of) {
            Some('\u{e210}') => Fam::Water,
            _ => Fam::Door,
        },
        "sh" => Fam::Shutter,
        _ => Fam::Misc,
    }
}

/// Colour of tile `i` as its neighbour sees it.
fn shown(th: &Theme, l: &Layout, i: usize, all: &[Widget]) -> u16 {
    let t = &l.tiles[i];
    let k = &th.pal.fam[family(t, all) as usize];
    let first = t.w.first().and_then(|id| widget(all, id));
    let tone = match (t.t.as_str(), first) {
        ("sw", Some(w)) => switch(w, false).tone,
        ("con", Some(w)) => contact(w).tone,
        _ => Tone::Plain,
    };
    colours(th, k, tone)[0]
}

/// What lies beside slot `i`.
fn near(th: &Theme, l: &Layout, i: usize, all: &[Widget]) -> Near {
    let d = &th.style.draw;
    if !matches!(d.surface, Surface::Lines { .. } | Surface::Halves | Surface::Layers | Surface::Pills) {
        return Near::default();
    }
    let slots = l.slots();
    let Some(me) = slots[i] else { return Near::default() };
    let at = |c: i32, r: i32| {
        let hit = |s: &Slot| (s.c as i32..(s.c + s.w) as i32).contains(&c) && (s.r as i32..(s.r + s.h) as i32).contains(&r);
        slots.iter().enumerate().find(|(_, s)| s.as_ref().is_some_and(hit)).map(|(j, _)| j).filter(|j| !matches!(l.tiles[*j].t.as_str(), "" | "cam"))
    };
    let (c, r, w, h) = (me.c as i32, me.r as i32, me.w as i32, me.h as i32);
    let colour = |j: Option<usize>| j.map(|j| if d.surface == Surface::Layers { shown(th, l, j, all) } else { 0 });
    let device = |j: usize| matches!(l.tiles[j].t.as_str(), "sw" | "con" | "sen" | "dev" | "cam2") && slots[j].is_some_and(|s| s.w == 1 && s.h == 1);
    let info = |j: usize| matches!(l.tiles[j].t.as_str(), "clk" | "wx" | "in");
    // the big clock of the layers ends in a layer of its own, the date's
    let date = |j: &usize| d.surface == Surface::Layers && l.tiles[*j].t == "clk" && rules::local_now().is_some() && slots[*j].is_some_and(|s| s.w == 2 && s.h == 2);
    let above = at(c, r - 1);
    Near {
        left: colour(at(c - 1, r)),
        top: if above.as_ref().is_some_and(date) { Some(th.pal.fam[Fam::Date as usize].card) } else { colour(above) },
        joined: [at(c - 1, r), at(c + w, r)].map(|j| device(i) && j.is_some_and(device)),
        same_below: info(i) && at(c, r + h).is_some_and(info),
    }
}

/// Changes with what slot `i` takes from its neighbours: part of what the grid compares to find the
/// tiles to redraw.
pub fn beside(th: &Theme, l: &Layout, i: usize, all: &[Widget]) -> Option<u16> {
    if th.style.draw.surface != Surface::Layers {
        return None;
    }
    let n = near(th, l, i, all);
    n.top.or(n.left)
}

/// Tile `i` in its cells `at` (elsewhere when it is drawn off the screen); the camera has a picture or none.
#[allow(clippy::too_many_arguments)]
pub fn paint(c: &mut Canvas, t: &Theme, l: &Layout, kind: &str, i: usize, at: Rect, all: &[Widget], frame: Option<&[u16]>) {
    let tile = &l.tiles[i];
    if tile.t == "cam" {
        return camera(c, t, at, frame);
    }
    let first = tile.w.first().and_then(|id| widget(all, id));
    let k = t.pal.fam[family(tile, all) as usize];
    let p = &mut Pen { c, t, k, x: at.0, y: at.1, w: at.2, h: at.3, near: near(t, l, i, all) };
    let own_ground = matches!(t.style.draw.surface, Surface::Halves | Surface::Layers) && !tile.t.is_empty();
    // a layer covers the whole tile itself, except a clock of several tiles with gaps between them
    let covered = own_ground && t.style.draw.surface == Surface::Layers && (tile.t != "clk" || (at.2, at.3) == (256, 240));
    if !covered {
        p.c.fill(at.0, at.1, at.2, at.3, if own_ground { k.card } else { t.pal.bg });
    }
    match (tile.t.as_str(), first) {
        // an empty slot: only its outline
        ("", _) => p.frame(4, 4, at.2 - 8, at.3 - 8, t.style.draw.radius.min(20), 2, (0, 0), 1.0, t.pal.page.line),
        ("sw", Some(w)) => stat(p, &switch(w, pressed(i, 0))),
        ("con", Some(w)) => stat(p, &contact(w)),
        ("sen", Some(w)) => stat(p, &sensor(w)),
        ("sh", Some(w)) => shutter(p, i, w),
        ("grp", _) => {
            let stats: Vec<Stat> = tile.w.iter().enumerate().map(|(n, id)| widget(all, id).map_or_else(|| unset("Công tắc"), |w| switch(w, pressed(i, n)))).collect();
            tiles(p, &stats);
        }
        ("dev", _) => device(p, &tile.w, all),
        ("in", _) if !tile.w.is_empty() => indoor(p, &tile.w, all),
        ("wx", _) => weather_tile(p),
        ("clk", _) => clock(p),
        ("fx" | "stk", _) => prices(p, tile),
        ("sys", _) => system(p),
        ("rule", _) => rule_tile(p, i),
        ("cam2", _) => {
            let tone = if pressed(i, 0) { Tone::Press } else { Tone::Plain };
            stat(p, &Stat::new(pic::CAMERA, "Chạm để xem", &format!("Kênh {}", tile.ch), tone));
        }
        _ => stat(p, &unset(if kind.is_empty() { "Thẻ lạ" } else { kind })),
    }
}
