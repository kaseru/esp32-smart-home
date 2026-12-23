//! Styles without cards: A1, A3, B2, B5, C3, D1. Lines, colours or nothing at all part the tiles.
//! Positions are from the corner of the cells (128 x 120 each); see `Draw`.

use super::*;
use crate::theme::{duo, Base, Face, Pack::*, Style, NONE};

const AT0: (i32, i32) = (0, 0);

// ---------------------------------------------------------------- A1: black, no lines

pub static A1: Style = Style {
    id: "A1",
    name: "Khoảng lặng",
    light: false,
    base: Base {
        bg: 0x000000,
        card: 0x161616,
        btn: 0x2a2a2a,
        text: 0xe6e6e6,
        label: 0x969696,
        icon: 0xdcdcdc,
        line: 0x686868,
        on: [0x000000, 0xffffff, 0x969696, 0xffffff],
        warn: [0x000000, 0xffa642, 0x969696, 0xffa642],
        fill: [0xffffff, 0x000000],
        alarm: [0xffa642, 0x000000],
        alert: 0xffa642,
        red: 0xff8a80,
        fam: &[],
        hues: false,
    },
    faces: [Face(Manrope500, 16, 0), Face(Manrope500, 20, 0), Face(Manrope400, 27, -3), Face(Manrope200, 50, -10), Face(Manrope200, 72, -15), Face(Manrope200, 76, -20), NONE, NONE],
    icons: [Thin, Thin],
    sizes: [22, 30, 50, 30, 32, 72],
    fade: 0.0,
    draw: Draw {
        surface: Surface::Flat,
        inset: 0,
        radius: 14,
        dim: 2,
        word: F::Value,
        mid: false,
        strong: false,
        one: [At { icon: (32, 31), name: (18, 107), value: (18, 84) }, At { icon: (29, 24), name: (18, 90), value: (18, 67) }],
        stat: one,
        mark: no_mark,
        pair: PairAt { icon: AT0, name: (18, 107, A::L), values: [(18, 42), (18, 84)], font: F::Value },
        pair_mark: no_pair,
        room: side_by_side,
        wx: WxAt { icon: (161, 32, Icons::Sky), temp: (14, 84, A::L, F::Huge), words: (146, 84, A::L, F::Text, true), range: (146, 107, A::L), air: (183, 38, A::L) },
        wx_mark: no_wx,
        clock: |p, n| {
            let k = p.k;
            p.put(10, 92, A::L, F::Clock, &n.time, k.text);
            p.seconds(242, 46, n.sec, k.label);
            p.fit(18, 140, A::L, &[F::Text], 226, &format!("{}, {}", n.weekday, n.date), k.text);
            p.put(18, 172, A::L, F::Label, &n.lunar_long, k.label);
            p.put(18, 196, A::L, F::Label, &n.lunar_note, k.label);
        },
        shut: ShutAt { x: [18, 97, 176], y: 14, w: 62, h: 62, r: 31, line: 2, ink: |k| [k.line, k.text], name: (18, 107, A::L, false) },
        shut_mark: no_shut,
        signs: Signs::Heads { w: 15.0, line: 1.8, stop: 14.0, solid: false },
    },
    credit: "Icon Lucide (ISC), phông Manrope (OFL).",
};

// ---------------------------------------------------------------- A3: night blue, the top edge lights up

pub static A3: Style = Style {
    id: "A3",
    name: "Đêm xanh",
    light: false,
    base: Base {
        bg: 0x081421,
        card: 0x11233a,
        btn: 0x1c3350,
        text: 0xe7ebf7,
        label: 0x9cb2ce,
        icon: 0x849ebd,
        line: 0x213449,
        on: [0x081421, 0x8ccbff, 0x9cb2ce, 0x8ccbff],
        warn: [0x081421, 0xffb273, 0x9cb2ce, 0xffb273],
        fill: [0x8ccbff, 0x081421],
        alarm: [0xffb273, 0x081421],
        alert: 0xffb273,
        red: 0xff9b90,
        fam: &[],
        hues: false,
    },
    faces: [Face(Plex400, 16, 0), Face(Plex400, 22, 0), Face(Plex400, 26, 0), Face(Plex300, 56, -10), Face(Plex300, 74, -15), Face(Plex300, 106, -20), NONE, NONE],
    icons: [Lucide, Lucide],
    sizes: [22, 30, 50, 32, 36, 60],
    fade: 0.0,
    draw: Draw {
        surface: Surface::Lines { x: 0, y0: 20, y1: 104, bar: 5, broken: true },
        inset: 0,
        radius: 12,
        dim: 0,
        word: F::Value,
        mid: false,
        strong: false,
        one: [At { icon: (99, 94), name: (18, 34), value: (18, 66) }, At { icon: (100, 97), name: (18, 30), value: (18, 75) }],
        stat: one,
        mark: |p, s, two, col| {
            if let Some(on) = s.on {
                let y = if two { 85 } else { 82 };
                if on {
                    p.rect_fill(18, y, 42, 24, 12, p.k.fill[0]);
                    p.disc(48, y + 12, 8, p.k.fill[1]);
                } else {
                    p.frame(18, y, 42, 24, 12, 2, (0, 0), 1.0, p.k.icon);
                    p.disc(30, y + 12, 7, p.k.icon);
                }
            }
            col
        },
        pair: PairAt { icon: AT0, name: (18, 34, A::L), values: [(18, 66), (18, 102)], font: F::Value },
        pair_mark: no_pair,
        room: |p, s| {
            p.surface(Tone::Plain, false);
            p.rect_fill(18, 59, 220, 2, 0, p.k.line);
            for (y, s) in [(36, &s[0]), (95, &s[1])] {
                let col = colours(p.t, &p.k, s.tone);
                let w = p.fit(238, y + 3, A::R, if s.blank() { &[F::Label] } else { &[F::Value, F::Text] }, 130, &s.full(), col[1]);
                p.fit(18, y, A::L, &[F::Label], 210 - w, &s.label, col[2]);
            }
        },
        wx: WxAt { icon: (206, 74, Icons::SkyBig), temp: (15, 82, A::L, F::Big), words: (18, 33, A::L, F::Label, false), range: (18, 105, A::L), air: (238, 33, A::R) },
        wx_mark: no_wx,
        clock: |p, n| {
            let k = p.k;
            p.surface(Tone::Plain, false);
            p.put(12, 108, A::L, F::Clock, &n.time[..2], k.text);
            p.put(12, 212, A::L, F::Clock, &n.time[3..], k.text);
            p.disc(60, 121, 3, k.fill[0]);
            p.disc(84, 121, 3, k.fill[0]);
            // the seconds climb up the line
            p.rect_fill(145, 32, 2, 180, 0, k.line);
            let h = 3 * n.sec;
            p.rect_fill(145, 212 - h, 2, h, 0, k.fill[0]);
            for (y, s, f, col) in [(46, n.weekday, F::Label, k.label), (77, &n.day, F::Value, k.text), (101, &n.year, F::Label, k.label), (157, "Âm lịch", F::Label, k.label), (188, &n.lunar, F::Value, k.text), (212, &n.lunar_year, F::Label, k.label)] {
                p.fit(163, y, A::L, &[f], 90, s, col);
            }
        },
        shut: ShutAt { x: [18, 92, 166], y: 50, w: 73, h: 62, r: 12, line: -1, ink: on_btn, name: (18, 34, A::L, false) },
        shut_mark: |p| {
            p.rect_fill(18, 48, 220, 2, 0, p.k.line);
            p.rect_fill(91, 56, 2, 56, 0, p.k.line);
            p.rect_fill(164, 56, 2, 56, 0, p.k.line);
        },
        signs: Signs::Heads { w: 16.0, line: 2.3, stop: 15.0, solid: false },
    },
    credit: "Icon Lucide (ISC), phông IBM Plex Sans (OFL).",
};

// ---------------------------------------------------------------- B2: a sheet of paper with rules

pub static B2: Style = Style {
    id: "B2",
    name: "Giấy ngà",
    light: true,
    base: Base {
        bg: 0xefe7db,
        card: 0xe5dac9,
        btn: 0xd9cbb5,
        text: 0x34261b,
        label: 0x6b5745,
        icon: 0x34261b,
        line: 0xcdbda3,
        on: [0xefe7db, 0x34261b, 0x6b5745, 0x34261b],
        warn: [0xefe7db, 0xa63a1b, 0x6b5745, 0xa63a1b],
        fill: [0x34261b, 0xefe7db],
        alarm: [0xa63a1b, 0xefe7db],
        alert: 0xa63a1b,
        red: 0xa62a1b,
        fam: &[],
        hues: false,
    },
    faces: [Face(BeVietnam400, 16, 0), Face(BeVietnam400, 20, 0), Face(BeVietnam400, 24, -2), Face(BeVietnam300, 54, -15), Face(BeVietnam300, 74, -25), Face(BeVietnam300, 80, -25), Face(BeVietnam300, 34, -7), NONE],
    icons: [Thin, Thin],
    sizes: [22, 32, 52, 28, 34, 52],
    fade: 0.0,
    draw: Draw {
        surface: Surface::Lines { x: 16, y0: 16, y1: 104, bar: 5, broken: false },
        inset: 0,
        radius: 12,
        dim: 0,
        word: F::Value,
        mid: false,
        strong: false,
        one: [At { icon: (30, 34), name: (16, 103), value: (16, 78) }, At { icon: (27, 25), name: (16, 86), value: (16, 62) }],
        stat: one,
        mark: no_mark,
        pair: PairAt { icon: AT0, name: (16, 103, A::L), values: [(16, 42), (16, 78)], font: F::Value },
        pair_mark: no_pair,
        room: |p, s| {
            side_by_side(p, s);
            p.rect_fill(127, 16, 2, 88, 0, p.k.line);
        },
        wx: WxAt { icon: (138, 45, Icons::SkyBig), temp: (14, 64, A::L, F::Big), words: (16, 103, A::L, F::Label, false), range: (238, 103, A::R), air: (238, 50, A::R) },
        wx_mark: no_wx,
        clock: |p, n| {
            let k = p.k;
            p.surface(Tone::Plain, false);
            p.put(12, 92, A::L, F::Clock, &n.time, k.text);
            p.rect_fill(16, 120, 224, 2, 0, k.line);
            p.rect_fill(16, 120, 224 * n.sec / 60, 2, 0, k.text);
            p.rect_fill(120, 136, 2, 88, 0, k.line);
            for (x, a, b, c) in [(16, &n.day, n.weekday, &format!("Năm {}", n.year)), (134, &n.lunar, "Âm lịch", &n.lunar_note)] {
                p.put(x - 1, 166, A::L, F::Alt, a, k.text);
                p.put(x, 196, A::L, F::Label, b, k.label);
                p.fit(x, 220, A::L, &[F::Label], 116, c, k.label);
            }
        },
        shut: ShutAt { x: [16, 98, 180], y: 14, w: 60, h: 60, r: 30, line: 2, ink: on_btn, name: (16, 103, A::L, false) },
        shut_mark: no_shut,
        signs: Signs::Heads { w: 14.0, line: 1.8, stop: 13.0, solid: false },
    },
    credit: "Icon Lucide (ISC), phông Be Vietnam Pro (OFL).",
};

// ---------------------------------------------------------------- B5: light to read, dark to touch

const DAY: [u32; 5] = [0xe7ebef, 0x13242a, 0x4b5f65, 0xd2d8d9, 0x13242a];
const NIGHT: [u32; 5] = [0x102429, 0xf2f6f6, 0xa3b4b8, 0x213842, 0xf2f6f6];

pub static B5: Style = Style {
    id: "B5",
    name: "Nửa ngày nửa đêm",
    light: true,
    base: Base {
        bg: 0xe7ebef,
        card: 0xf5f7f7,
        btn: 0xd2d8d9,
        text: 0x13242a,
        label: 0x4b5f65,
        icon: 0x13242a,
        line: 0xc4c7cc,
        on: [0xe7ebef, 0x13242a, 0x4b5f65, 0x13242a],
        warn: [0x102429, 0xf3ae3d, 0xa3b4b8, 0xf3ae3d],
        fill: [0x13242a, 0xe7ebef],
        alarm: [0xf3ae3d, 0x13242a],
        alert: 0x9a5b00,
        red: 0xa32020,
        fam: &[DAY, DAY, DAY, DAY, NIGHT, NIGHT, NIGHT, NIGHT, NIGHT, NIGHT],
        hues: false,
    },
    faces: [Face(Lexend400, 16, 0), Face(Lexend400, 20, 0), Face(Lexend500, 24, -2), Face(Lexend300, 52, -15), Face(Lexend300, 72, -20), Face(Lexend600, 82, -25), Face(Lexend300, 32, -5), Face(Lexend300, 82, -25)],
    icons: [Lucide, Lucide],
    sizes: [22, 32, 50, 32, 40, 64],
    fade: 0.0,
    draw: Draw {
        surface: Surface::Halves,
        inset: 0,
        radius: 12,
        dim: 0,
        word: F::Value,
        mid: false,
        strong: false,
        one: [At { icon: (31, 90), name: (16, 32), value: (16, 61) }, At { icon: (28, 97), name: (16, 29), value: (16, 74) }],
        stat: one,
        mark: no_mark,
        pair: PairAt { icon: AT0, name: (16, 32, A::L), values: [(16, 61), (16, 97)], font: F::Value },
        pair_mark: no_pair,
        room: |p, s| {
            p.surface(Tone::Plain, false);
            for (x, s) in [(16, &s[0]), (136, &s[1])] {
                let col = colours(p.t, &p.k, s.tone);
                p.fit(x, 44, A::L, &[F::Label], 112, &s.label, col[2]);
                p.fit(x - 1, 85, A::L, if s.blank() { &[F::Label] } else { &[F::Alt, F::Value, F::Text] }, 112, &s.full(), col[1]);
            }
        },
        wx: WxAt { icon: (154, 35, Icons::Sky), temp: (14, 76, A::L, F::Big), words: (136, 76, A::L, F::Label, true), range: (136, 100, A::L), air: (180, 41, A::L) },
        wx_mark: no_wx,
        clock: |p, n| {
            let k = p.k;
            let w = p.put(11, 96, A::L, F::Clock, &n.time[..2], k.text);
            // the minutes in thin figures of the same size
            p.put(11 + w, 96, A::L, F::Clock2, &n.time[2..], k.text);
            p.put(16, 142, A::L, F::Value, n.weekday, k.text);
            p.put(16, 170, A::L, F::Label, &n.date, k.text);
            p.either(16, 196, A::L, 228, &n.lunar_line(", ")[1..], k.label);
            p.rect_fill(16, 235, 224, 3, 1, k.line);
            p.rect_fill(16, 235, 224 * n.sec / 60, 3, 1, k.text);
        },
        shut: ShutAt { x: [16, 94, 172], y: 46, w: 68, h: 60, r: 12, line: 0, ink: on_btn, name: (16, 32, A::L, false) },
        shut_mark: no_shut,
        signs: Signs::Heads { w: 17.0, line: 2.6, stop: 16.0, solid: false },
    },
    credit: "Icon Lucide (ISC), phông Lexend (OFL).",
};

// ---------------------------------------------------------------- C3: layers of earth

const SAND: u32 = 0xe4d3b6;
const fn earth(card: u32) -> [u32; 5] {
    [card, SAND, SAND, SAND, 0x2d2012]
}

pub static C3: Style = Style {
    id: "C3",
    name: "Lớp đất",
    light: false,
    base: Base {
        bg: 0x2d2012,
        card: 0x46341f,
        btn: 0x5c472d,
        text: SAND,
        label: SAND,
        icon: SAND,
        line: 0x5c472d,
        on: [SAND, 0x2d2012, 0x2d2012, 0x2d2012],
        warn: [0xdb865b, 0x2d2012, 0x2d2012, 0x2d2012],
        fill: [SAND, 0x2d2012],
        alarm: [0xdb865b, 0x2d2012],
        alert: 0xffb48c,
        red: 0xffa890,
        fam: &[
            earth(0x126164),
            earth(0x094149),
            earth(0x525924),
            earth(0x734931),
            earth(0x734931),
            earth(0x363c1b),
            earth(0x523024),
            earth(0x094149),
            earth(0x363c1b),
            duo(0x094149, SAND),
        ],
        hues: true,
    },
    faces: [Face(Lexend400, 16, 0), Face(Lexend400, 20, 0), Face(Lexend500, 26, -4), Face(Lexend400, 48, -10), Face(Lexend400, 72, -20), Face(Lexend400, 80, -25), NONE, NONE],
    icons: [Lucide, Thin],
    sizes: [22, 32, 50, 32, 38, 76],
    fade: 0.0,
    draw: Draw {
        surface: Surface::Layers,
        inset: 0,
        radius: 26,
        dim: 0,
        word: F::Value,
        mid: true,
        strong: false,
        one: [At { icon: (64, 29), name: (64, 98), value: (64, 74) }, At { icon: (64, 22), name: (64, 84), value: (64, 60) }],
        stat: one,
        mark: no_mark,
        pair: PairAt { icon: AT0, name: (64, 98, A::M), values: [(64, 40), (64, 74)], font: F::Value },
        pair_mark: no_pair,
        room: side_by_side,
        wx: WxAt { icon: (64, 50, Icons::SkyBig), temp: (192, 54, A::M, F::Big), words: (192, 77, A::M, F::Label, false), range: (192, 98, A::M), air: (64, 104, A::M) },
        wx_mark: no_wx,
        clock: |p, n| {
            p.surface(Tone::Plain, false);
            let k = p.k;
            p.put(128, 85, A::M, F::Clock, &n.time, k.text);
            // half a sun travels along the horizon
            p.disc(26 + 204 * n.sec / 60, 124, 20, mix(k.card, k.text, 72));
            let low = p.t.pal.fam[Fam::Date as usize];
            p.c.round_rect4(p.x, p.y + 124, p.w, 116, [26, 26, 0, 0], low.card);
            p.fit(128, 162, A::M, &[F::Value], 230, n.weekday, low.text);
            p.put(128, 188, A::M, F::Label, &n.date, low.text);
            p.either(128, 212, A::M, 240, &n.lunar_line(" · "), low.text);
        },
        shut: ShutAt { x: [18, 94, 170], y: 14, w: 68, h: 60, r: 26, line: 0, ink: on_btn, name: (128, 98, A::M, false) },
        shut_mark: no_shut,
        signs: Signs::Heads { w: 18.0, line: 2.8, stop: 17.0, solid: false },
    },
    credit: "Icon Lucide (ISC), phông Lexend (OFL).",
};

// ---------------------------------------------------------------- D1: Swiss, a line over every column

pub static D1: Style = Style {
    id: "D1",
    name: "Lưới Thuỵ Sĩ",
    light: true,
    base: Base {
        bg: 0xf4f3ef,
        card: 0xe9e7e1,
        btn: 0xd9d6ce,
        text: 0x111111,
        label: 0x5b5955,
        icon: 0x111111,
        line: 0xcbc8c0,
        on: [0xf4f3ef, 0x111111, 0x111111, 0x111111],
        warn: [0xf4f3ef, 0xcc1417, 0x111111, 0xcc1417],
        fill: [0x111111, 0xf4f3ef],
        alarm: [0xcc1417, 0xf4f3ef],
        alert: 0xb51215,
        red: 0xb51215,
        fam: &[],
        hues: false,
    },
    faces: [Face(Inter500, 16, 0), Face(Inter500, 20, 0), Face(Inter300, 32, -6), Face(Inter200, 62, -25), Face(Inter200, 74, -30), Face(Inter200, 78, -30), Face(Inter300, 40, -10), NONE],
    icons: [Lucide, Lucide],
    sizes: [22, 30, 50, 28, 34, 64],
    fade: 0.0,
    draw: Draw {
        surface: Surface::Rule,
        inset: 0,
        radius: 0,
        dim: 0,
        word: F::Alt,
        mid: false,
        strong: true,
        one: [At { icon: AT0, name: (14, 40), value: (13, 105) }; 2],
        stat: |p, s, col| {
            // the words of a state in the biggest size, readings in the next one if they need it
            let small = p.t.font(F::Label);
            for (i, l) in wrap(&small, &s.label, 110, 2).iter().enumerate() {
                p.put(14, 40 + 17 * i as i32, A::L, F::Label, l, if s.blank() { col[2] } else { p.k.text });
            }
            p.fit(13, 105, A::L, if s.tone == Tone::Gone { &[F::Label] } else { &[F::Alt, F::Value, F::Text] }, 120, &s.full(), col[1]);
        },
        mark: no_mark,
        pair: PairAt { icon: AT0, name: (14, 40, A::L), values: [(14, 73), (14, 106)], font: F::Value },
        pair_mark: no_pair,
        room: |p, s| {
            p.surface(Tone::Plain, false);
            for (x, s) in [(14, &s[0]), (134, &s[1])] {
                let col = colours(p.t, &p.k, s.tone);
                p.fit(x, 40, A::L, &[F::Label], 114, &s.label, col[1]);
                p.fit(x, 105, A::L, if s.blank() { &[F::Label] } else { &[F::Value, F::Text] }, 114, &s.full(), col[1]);
            }
        },
        wx: WxAt { icon: (0, 0, Icons::Sky), temp: (11, 106, A::L, F::Big), words: (14, 40, A::L, F::Label, true), range: (0, 0, A::L), air: (238, 40, A::R) },
        wx_mark: |p, v| {
            let k = p.k;
            if v.old {
                p.put(140, 106, A::L, F::Label, &v.range, v.range_col);
                return;
            }
            p.put(140, 82, A::L, F::Label, &format!("Cao {}", v.hi), k.label);
            p.put(140, 106, A::L, F::Label, &format!("Thấp {}", v.lo), k.label);
        },
        clock: |p, n| {
            let k = p.k;
            p.rect_fill(14, 12, 228, 2, 0, k.line);
            p.rect_fill(14, 12, 228 * n.sec / 60, 6, 0, k.text);
            p.put(14, 40, A::L, F::Label, n.weekday, k.text);
            p.put(134, 40, A::L, F::Label, &n.date, k.text);
            p.put(10, 151, A::L, F::Clock, &n.time, k.text);
            p.put(14, 218, A::L, F::Label, &n.lunar_long, k.label);
            p.fit(134, 218, A::L, &[F::Label], 118, &n.lunar_note, k.label);
        },
        shut: ShutAt { x: [14, 93, 172], y: 50, w: 70, h: 56, r: 0, line: 2, ink: on_btn, name: (14, 40, A::L, true) },
        shut_mark: no_shut,
        signs: Signs::Arrows,
    },
    credit: "Icon Lucide (ISC), phông Inter (OFL).",
};
