//! Styles of rings and discs: A5, B4, E2. Positions are from the corner of the cells (128 x 120 each);
//! see `Draw`.

use super::*;
use crate::theme::{Base, Face, Pack::*, Style, NONE};

/// A gauge open at the bottom: three quarters of a ring from the lower left.
const FROM: f32 = 0.625;
const OPEN: f32 = 0.75;

// ---------------------------------------------------------------- A5: the ring is the state

pub static A5: Style = Style {
    id: "A5",
    name: "Vòng khuyên",
    light: false,
    base: Base {
        bg: 0x181c1c,
        card: 0x242a2a,
        btn: 0x353d3c,
        text: 0xf0f0f0,
        label: 0xadb2b5,
        icon: 0xd6d7d6,
        line: 0x646c68,
        on: [0x181c1c, 0x73dfb5, 0xadb2b5, 0x73dfb5],
        warn: [0x181c1c, 0xff9273, 0xadb2b5, 0xff9273],
        fill: [0x73dfb5, 0x10201a],
        alarm: [0xff9273, 0x2a120a],
        alert: 0xff9273,
        red: 0xff9b90,
        fam: &[],
        hues: false,
    },
    faces: [Face(Lexend400, 16, 0), Face(Lexend500, 20, 0), Face(Lexend500, 24, -2), Face(Lexend300, 46, -10), Face(Lexend300, 72, -20), Face(Lexend300, 56, -12), NONE, NONE],
    icons: [Material, Material],
    sizes: [22, 34, 50, 32, 38, 84],
    fade: 0.0,
    draw: Draw {
        surface: Surface::Flat,
        inset: 0,
        radius: 20,
        dim: 1,
        word: F::Text,
        mid: true,
        strong: false,
        one: [At { icon: (64, 38), name: (64, 111), value: (64, 91) }, At { icon: (64, 29), name: (64, 94), value: (64, 73) }],
        stat: one,
        mark: |p, s, two, col| {
            let (y, r) = if two { (29, 21.0) } else { (38, 30.0) };
            match s.tone {
                Tone::On => p.ring(64, y, r, 5.0, p.k.fill[0]),
                // open at the top
                Tone::Warn => p.arc(64.0, y as f32, r, 5.0, 0.105, 0.79, true, p.k.alarm[0]),
                _ if s.blank() => (0..10).for_each(|i| p.arc(64.0, y as f32, r, 2.0, i as f32 / 10.0, 0.062, false, p.k.line)),
                _ => p.ring(64, y, r, 2.0, p.k.line),
            }
            if let Some(l) = s.level {
                p.arc(64.0, y as f32, r, 5.0, 0.0, l, true, p.k.icon);
            }
            col
        },
        pair: PairAt { icon: (64, 38), name: (64, 111, A::M), values: [(34, 91), (95, 91)], font: F::Text },
        pair_mark: |p, _| p.ring(64, 38, 30.0, 2.0, p.k.line),
        room: |p, s| {
            for (x, s) in [(64, &s[0]), (192, &s[1])] {
                p.ring(x, 48, 39.0, 2.0, p.k.line);
                if let Some(l) = s.level.filter(|_| s.value.contains('%')) {
                    p.arc(x as f32, 48.0, 39.0, 5.0, 0.0, l, true, p.k.icon);
                }
                let col = colours(p.t, &p.k, s.tone);
                if s.blank() {
                    p.icon(x, 48, Icons::Tile, s.icon, p.k.label);
                } else {
                    p.fit(x, 55, A::M, &[F::Text], 70, &s.full(), col[1]);
                }
                p.fit(x, 111, A::M, &[F::Label], 122, if s.blank() { &s.value } else { &s.label }, col[2]);
            }
        },
        wx: WxAt { icon: (64, 56, Icons::SkyBig), temp: (192, 52, A::M, F::Big), words: (192, 78, A::M, F::Label, false), range: (192, 100, A::M), air: (64, 107, A::M) },
        wx_mark: no_wx,
        clock: |p, n| {
            let k = p.k;
            // one mark a second, the fifth ones longer
            for i in 0..60 {
                let (s, c) = (i as f32 / 60.0 * core::f32::consts::TAU).sin_cos();
                let (from, to) = (if i % 5 == 0 { 97.0 } else { 101.0 }, 107.0);
                p.line(128.0 + s * from, 122.0 - c * from, 128.0 + s * to, 122.0 - c * to, 2.0, if i <= n.sec { k.fill[0] } else { k.line });
            }
            p.put(128, 66, A::M, F::Label, n.weekday, k.label);
            p.put(128, 121, A::M, F::Clock, &n.time, k.text);
            p.put(128, 151, A::M, F::Label, &n.date, k.label);
            p.put(128, 174, A::M, F::Label, &n.lunar_long, k.label);
            p.put(128, 197, A::M, F::Label, &n.lunar_year, k.label);
        },
        shut: ShutAt { x: [16, 96, 176], y: 6, w: 64, h: 64, r: 32, line: 2, ink: |k| [k.line, k.icon], name: (128, 111, A::M, false) },
        shut_mark: no_shut,
        signs: Signs::Heads { w: 17.0, line: 2.8, stop: 20.0, solid: false },
    },
    credit: "Icon Material Symbols (Apache 2.0), phông Lexend (OFL).",
};

// ---------------------------------------------------------------- B4: discs on one long pill

pub static B4: Style = Style {
    id: "B4",
    name: "Lá xô thơm",
    light: true,
    base: Base {
        bg: 0xd3d9cb,
        card: 0xedeee5,
        btn: 0xd3d9cb,
        text: 0x22332a,
        label: 0x4f6256,
        icon: 0x2f6448,
        line: 0xd3d9cb,
        on: [0xedeee5, 0x2f6448, 0x4f6256, 0xffffff],
        warn: [0xedeee5, 0xb0471f, 0x4f6256, 0xffffff],
        fill: [0x2f6448, 0xffffff],
        alarm: [0xb0471f, 0xffffff],
        alert: 0xa53f18,
        red: 0xa32a20,
        fam: &[],
        hues: false,
    },
    faces: [Face(Nunito600, 16, 0), Face(Nunito800, 19, 0), Face(Nunito800, 23, -2), Face(Nunito700, 46, -10), Face(Nunito700, 72, -20), Face(Nunito700, 50, -10), NONE, NONE],
    icons: [SolarDuo, SolarDuo],
    sizes: [22, 28, 48, 30, 38, 48],
    fade: 0.5,
    draw: Draw {
        surface: Surface::Pills,
        inset: 4,
        radius: 28,
        dim: 1,
        word: F::Text,
        mid: true,
        strong: false,
        one: [At { icon: (64, 36), name: (64, 82), value: (64, 104) }, At { icon: (64, 28), name: (64, 66), value: (64, 104) }],
        stat: one,
        mark: |p, s, two, mut col| {
            let (y, r) = if two { (28, 19) } else { (36, 25) };
            let [bg, ink] = match s.tone {
                Tone::On => p.k.fill,
                Tone::Warn => p.k.alarm,
                Tone::Press => [p.k.card, p.k.icon],
                _ => [p.k.btn[0], col[3]],
            };
            p.disc(64, y, r, bg);
            col[3] = ink;
            col
        },
        pair: PairAt { icon: (64, 36), name: (64, 82, A::M), values: [(34, 104), (95, 104)], font: F::Text },
        pair_mark: |p, _| p.disc(64, 36, 25, p.k.btn[0]),
        room: |p, s| {
            p.surface(Tone::Plain, false);
            for (y, s) in [(36, &s[0]), (84, &s[1])] {
                let col = colours(p.t, &p.k, s.tone);
                p.disc(37, y, 20, p.k.btn[0]);
                p.icon(37, y, Icons::Small, s.icon, col[3]);
                let w = p.fit(236, y + 7, A::R, if s.blank() { &[F::Label] } else { &[F::Value, F::Text] }, 120, &s.full(), col[1]);
                p.fit(66, y + 5, A::L, &[F::Label], 162 - w, &s.label, col[2]);
            }
        },
        wx: WxAt { icon: (55, 60, Icons::SkyBig), temp: (107, 57, A::L, F::Big), words: (108, 81, A::L, F::Text, true), range: (108, 102, A::L), air: (60, 111, A::M) },
        wx_mark: |p, _| p.disc(55, 60, 35, p.k.btn[0]),
        clock: |p, n| {
            p.surface(Tone::Plain, false);
            let k = p.k;
            p.ring(128, 95, 78.0, 7.0, k.line);
            p.arc(128.0, 95.0, 78.0, 7.0, 0.0, n.part(), true, k.fill[0]);
            p.put(128, 112, A::M, F::Clock, &n.time, k.text);
            p.fit(128, 202, A::M, &[F::Text], 226, &format!("{}, {}", n.weekday, n.date), k.text);
            p.either(128, 224, A::M, 220, &n.lunar_line(", ")[1..], k.label);
        },
        shut: ShutAt { x: [16, 93, 170], y: 14, w: 70, h: 62, r: 31, line: 0, ink: |k| [k.icon, k.icon], name: (128, 101, A::M, false) },
        shut_mark: no_shut,
        signs: Signs::Heads { w: 15.0, line: 3.4, stop: 15.0, solid: true },
    },
    credit: "Icon Solar của 480 Design (CC BY 4.0), phông Nunito (OFL).",
};

// ---------------------------------------------------------------- E2: every reading an arc

pub static E2: Style = Style {
    id: "E2",
    name: "Vòng cung",
    light: false,
    base: Base {
        bg: 0x081010,
        card: 0x182029,
        btn: 0x343c48,
        text: 0xf3f5f7,
        label: 0x9aa4b1,
        icon: 0xf3f5f7,
        line: 0x2c333d,
        on: [0x081010, 0x6fdcc0, 0x9aa4b1, 0x081010],
        warn: [0x081010, 0xffb04f, 0x9aa4b1, 0x081010],
        fill: [0x6fdcc0, 0x081010],
        alarm: [0xffb04f, 0x081010],
        alert: 0xffb04f,
        red: 0xff9b90,
        fam: &[],
        hues: false,
    },
    faces: [Face(Manrope600, 16, 0), Face(Manrope700, 18, 0), Face(Manrope700, 22, -3), Face(Manrope600, 34, -7), Face(Manrope600, 72, -25), Face(Manrope600, 62, -20), NONE, NONE],
    icons: [Material, Material],
    sizes: [22, 34, 50, 34, 38, 56],
    fade: 0.0,
    draw: Draw {
        surface: Surface::Flat,
        inset: 0,
        radius: 20,
        dim: 1,
        word: F::Text,
        mid: true,
        strong: false,
        one: [At { icon: (64, 38), name: (64, 89), value: (64, 111) }, At { icon: (64, 27), name: (64, 72), value: (64, 111) }],
        stat: one,
        mark: |p, s, two, mut col| {
            let k = p.k;
            let (y, r) = if two { (27, 21) } else { (38, 32) };
            match s.tone {
                Tone::On | Tone::Warn => {
                    let [bg, ink] = if s.tone == Tone::On { k.fill } else { k.alarm };
                    p.disc(64, y, r, bg);
                    col[3] = ink;
                }
                Tone::Press => p.disc(64, y, r, p.t.pal.bg),
                _ if s.blank() => (0..12).for_each(|i| p.arc(64.0, y as f32, r as f32 - 1.5, 2.5, i as f32 / 12.0, 0.045, false, mix(k.line, k.label, 128))),
                _ if s.on == Some(false) => p.ring(64, y, r as f32 - 1.5, 3.0, mix(k.line, k.label, 80)),
                _ => {
                    p.disc(64, y, r, p.t.pal.page.card);
                    if let Some(l) = s.level {
                        gauge(p, 64, y, r as f32 - 2.5, 5.0, l, k.fill[0]);
                    }
                }
            }
            col
        },
        pair: PairAt { icon: (0, 0), name: (64, 111, A::M), values: [(64, 54), (64, 77)], font: F::Text },
        pair_mark: |p, v| {
            let k = p.k;
            for (r, v, col) in [(51.0, &v.values[0], k.fill[0]), (42.0, &v.values[1], k.text)] {
                gauge(p, 64, 58, r, 5.0, v.2.unwrap_or(0.0), col);
            }
        },
        room: |p, s| {
            for (x, s) in [(66, &s[0]), (190, &s[1])] {
                let col = colours(p.t, &p.k, s.tone);
                gauge(p, x, 54, 46.0, 7.0, s.level.unwrap_or(0.0), p.k.fill[0]);
                if s.blank() {
                    p.icon(x, 54, Icons::Tile, s.icon, p.k.label);
                } else {
                    p.fit(x, 62, A::M, &[F::Value, F::Text], 78, &s.full(), col[1]);
                }
                p.fit(x, 109, A::M, &[F::Label], 120, if s.blank() { &s.value } else { &s.label }, col[2]);
            }
        },
        wx: WxAt { icon: (154, 24, Icons::Sky), temp: (68, 74, A::M, F::Big), words: (136, 78, A::L, F::Text, true), range: (136, 101, A::L), air: (136, 55, A::L) },
        wx_mark: |p, v| {
            gauge(p, 66, 62, 46.0, 7.0, 1.0, p.k.fill[0]);
            knob(p, 66.0, 62.0, 46.0, FROM + OPEN * v.level);
        },
        clock: |p, n| {
            let k = p.k;
            p.ring(128, 120, 108.0, 7.0, k.line);
            p.arc(128.0, 120.0, 108.0, 7.0, 0.0, n.part(), true, k.fill[0]);
            knob(p, 128.0, 120.0, 108.0, n.part());
            p.put(128, 66, A::M, F::Text, n.weekday, k.text);
            p.put(128, 128, A::M, F::Clock, &n.time, k.text);
            p.put(128, 157, A::M, F::Text, &n.date, k.text);
            p.put(128, 180, A::M, F::Label, &n.lunar_long, k.label);
            p.put(128, 201, A::M, F::Label, &n.lunar_note, k.label);
        },
        shut: ShutAt { x: [19, 93, 167], y: 9, w: 70, h: 70, r: 35, line: 0, ink: on_btn, name: (128, 111, A::M, false) },
        shut_mark: |p| p.rect_fill(12, 2, 232, 84, 42, p.t.pal.page.card),
        signs: Signs::Heads { w: 26.0, line: 5.0, stop: 22.0, solid: true },
    },
    credit: "Icon Material Symbols (Apache 2.0), phông Manrope (OFL).",
};

fn gauge(p: &mut Pen, x: i32, y: i32, r: f32, w: f32, level: f32, col: u16) {
    p.arc(x as f32, y as f32, r, w, FROM, OPEN, true, p.k.line);
    p.arc(x as f32, y as f32, r, w, FROM, OPEN * level, true, col);
}

fn knob(p: &mut Pen, x: f32, y: f32, r: f32, turn: f32) {
    let (s, c) = (turn * core::f32::consts::TAU).sin_cos();
    p.line(x + s * r, y - c * r, x + s * r, y - c * r, 19.0, p.t.pal.bg);
    p.line(x + s * r, y - c * r, x + s * r, y - c * r, 14.0, p.k.text);
}
