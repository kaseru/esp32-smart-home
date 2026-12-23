//! Styles whose tiles are cards: A2, A4, B1, B3, C2, D2, E3. Positions are from the corner of the cells
//! (128 x 120 each); see `Draw`.

use super::*;
use crate::theme::{duo, Base, Face, Pack::*, Style, NONE};

const AT0: (i32, i32) = (0, 0);

// ---------------------------------------------------------------- A2

pub static A2: Style = Style {
    id: "A2",
    name: "Than chì và ngà",
    light: false,
    base: Base {
        bg: 0x080808,
        card: 0x242424,
        btn: 0x404040,
        text: 0xf7f3e7,
        label: 0xa8a8a8,
        icon: 0xc0c0c0,
        line: 0x404040,
        on: [0xf7ebd6, 0x181410, 0x635542, 0x181410],
        warn: [0x5a2c10, 0xffba7b, 0xffdbbd, 0xffba7b],
        fill: [0xf7ebd6, 0x181410],
        alarm: [0xffba7b, 0x2b1608],
        alert: 0xffba7b,
        red: 0xff9b90,
        fam: &[],
        hues: false,
    },
    faces: [Face(Jakarta500, 16, 0), Face(Jakarta600, 20, 0), Face(Jakarta700, 24, -3), Face(Jakarta600, 46, -10), Face(Jakarta600, 72, -20), NONE, NONE, NONE],
    icons: [Solar, Solar],
    sizes: [22, 30, 48, 38, 36, 80],
    fade: 0.0,
    draw: Draw {
        surface: Surface::Card,
        inset: 4,
        radius: 20,
        dim: 0,
        word: F::Value,
        mid: false,
        strong: false,
        one: [At { icon: (31, 29), name: (17, 71), value: (17, 101) }, At { icon: (27, 24), name: (17, 54), value: (17, 101) }],
        stat: one,
        mark: no_mark,
        pair: PairAt { icon: (31, 29), name: (110, 35, A::R), values: [(17, 71), (17, 101)], font: F::Value },
        pair_mark: no_pair,
        room: tiles,
        wx: WxAt { icon: (62, 60, Icons::SkyBig), temp: (144, 55, A::L, F::Big), words: (144, 80, A::L, F::Label, false), range: (144, 102, A::L), air: (62, 111, A::M) },
        wx_mark: no_wx,
        clock: clock_tiles,
        shut: ShutAt { x: [12, 91, 170], y: 42, w: 74, h: 66, r: 20, line: 0, ink: on_btn, name: (18, 29, A::L, false) },
        shut_mark: no_shut,
        signs: Signs::Icons,
    },
    credit: "Icon Solar của 480 Design (CC BY 4.0), phông Plus Jakarta Sans (OFL).",
};

// ---------------------------------------------------------------- A4: a name plate at the bottom

pub static A4: Style = Style {
    id: "A4",
    name: "Gỗ óc chó",
    light: false,
    base: Base {
        bg: 0x100c08,
        card: 0x2c2418,
        btn: 0x443824,
        text: 0xf7ebd6,
        label: 0xf7ebd6,
        icon: 0xd6b273,
        line: 0x8c7142,
        on: [0xdec084, 0x211808, 0x211808, 0x211808],
        warn: [0xe78252, 0x211008, 0x211008, 0x211008],
        fill: [0xdec084, 0x211808],
        alarm: [0xe78252, 0x211008],
        alert: 0xef9a6b,
        red: 0xff9b80,
        fam: &[],
        hues: false,
    },
    faces: [Face(BeVietnam400, 16, 0), Face(BeVietnam500, 20, 0), Face(BeVietnam400, 28, -3), Face(BeVietnam300, 46, -10), Face(BeVietnam300, 72, -20), NONE, NONE, NONE],
    icons: [Phosphor, Phosphor],
    sizes: [22, 36, 50, 32, 38, 60],
    fade: 0.32,
    draw: Draw {
        surface: Surface::Card,
        inset: 3,
        radius: 6,
        dim: 0,
        word: F::Text,
        mid: true,
        strong: false,
        one: [At { icon: (64, 30), name: (64, 70), value: (64, 106) }, At { icon: (64, 21), name: (64, 50), value: (64, 106) }],
        stat: plated,
        mark: no_mark,
        pair: PairAt { icon: (64, 30), name: (64, 70, A::M), values: [(34, 105), (93, 105)], font: F::Label },
        pair_mark: |p, _| {
            plate(p, 81, p.k.btn[0]);
            p.rect_fill(63, 81, 2, 36, 0, p.k.card);
        },
        room: |p, s| {
            p.surface(Tone::Plain, false);
            plate(p, 81, p.k.btn[0]);
            p.rect_fill(127, 81, 2, 36, 0, p.k.card);
            for (x, s) in [(65, &s[0]), (191, &s[1])] {
                p.fit(x, 53, A::M, if s.blank() { &[F::Label] } else { &[F::Value, F::Text] }, 116, &s.full(), if s.blank() { p.k.label } else { p.k.text });
                p.fit(x, 106, A::M, &[F::Label], 116, &s.label, p.k.btn[1]);
            }
        },
        wx: WxAt { icon: (76, 42, Icons::SkyBig), temp: (134, 59, A::L, F::Big), words: (18, 106, A::L, F::Label, false), range: (238, 106, A::R), air: (172, 77, A::M) },
        wx_mark: |p, _| plate(p, 81, p.k.btn[0]),
        clock: |p, n| {
            p.surface(Tone::Plain, false);
            let k = p.k;
            plate(p, 201, k.btn[0]);
            p.rect_fill(127, 201, 2, 36, 0, k.card);
            p.disc(83, 101, 70, k.line);
            p.disc(83, 101, 68, p.t.pal.bg);
            // hands and marks as (part of the turn, from, to, width)
            let hand = |p: &mut Pen, turn: f32, from: f32, to: f32, w: f32, col: u16| {
                let (s, c) = (turn * core::f32::consts::TAU).sin_cos();
                p.line(83.0 + s * from, 101.0 - c * from, 83.0 + s * to, 101.0 - c * to, w, col);
            };
            for i in 0..12 {
                let (from, w, col) = if i % 3 == 0 { (53.0, 3.0, k.text) } else { (58.0, 2.0, k.line) };
                hand(p, i as f32 / 12.0, from, 62.0, w, col);
            }
            hand(p, (n.hour as f32 + n.min as f32 / 60.0) / 12.0, 0.0, 36.0, 6.0, k.text);
            hand(p, (n.min as f32 + n.part()) / 60.0, 0.0, 52.0, 4.0, k.text);
            hand(p, n.part(), -16.0, 57.0, 2.0, k.fill[0]);
            p.disc(83, 101, 5, k.fill[0]);
            let x = 247 - p.t.font(F::Value).text_width(&n.time);
            p.put(x.min(169), 92, A::L, F::Value, &n.time, k.text);
            p.put(170, 120, A::L, F::Label, n.weekday, k.text);
            p.put(170, 144, A::L, F::Label, &n.lunar_year, k.text);
            p.put(65, 226, A::M, F::Label, &n.date, k.btn[1]);
            p.put(191, 226, A::M, F::Label, &n.lunar_long, k.btn[1]);
        },
        shut: ShutAt { x: [12, 91, 170], y: 46, w: 74, h: 62, r: 6, line: 0, ink: |k| [k.icon, k.icon], name: (128, 32, A::M, false) },
        shut_mark: no_shut,
        signs: Signs::Icons,
    },
    credit: "Icon Phosphor (MIT), phông Be Vietnam Pro (OFL).",
};

/// The plate at the bottom of a tile, from `y` down.
fn plate(p: &mut Pen, y: i32, col: u16) {
    let (x, w, h) = (p.x + 3, p.w - 6, p.h - 3 - y);
    p.c.round_rect4(x, p.y + y, w, h, [0, 0, 6, 6], col);
}

/// The state is said by the plate, the tile stays as it is.
fn plated(p: &mut Pen, s: &Stat, col: [u16; 4]) {
    let k = p.k;
    p.surface(if s.tone == Tone::Press { s.tone } else { Tone::Plain }, false);
    let [bg, ink] = match s.tone {
        Tone::On => k.fill,
        Tone::Warn => k.alarm,
        _ => k.btn,
    };
    plate(p, 81, bg);
    let icon = if s.tone == Tone::Warn { k.alert } else { k.icon };
    let name = if s.tone == Tone::Press { col[2] } else { k.label };
    one(p, s, [k.card, ink, name, icon]);
}

// ---------------------------------------------------------------- B1: white cards, one blue

pub static B1: Style = Style {
    id: "B1",
    name: "Sương sớm",
    light: true,
    base: Base {
        bg: 0xd5d7de,
        card: 0xeff3f7,
        btn: 0xdedfe7,
        text: 0x17212c,
        label: 0x526070,
        icon: 0x17212c,
        line: 0xdedfe7,
        on: [0xeff3f7, 0x1c5bc7, 0x526070, 0x1c5bc7],
        warn: [0xeff3f7, 0xa9480a, 0x526070, 0xa9480a],
        fill: [0x1c5bc7, 0xffffff],
        alarm: [0xa9480a, 0xffffff],
        alert: 0xa9480a,
        red: 0xb3261e,
        fam: &[],
        hues: false,
    },
    faces: [Face(Jakarta500, 16, 0), Face(Jakarta600, 20, 0), Face(Jakarta600, 24, -2), Face(Jakarta500, 50, -15), Face(Jakarta500, 76, -25), Face(Jakarta500, 76, -30), NONE, NONE],
    icons: [Phosphor, Phosphor],
    sizes: [22, 28, 48, 30, 36, 60],
    fade: 0.0,
    draw: Draw {
        surface: Surface::Card,
        inset: 4,
        radius: 14,
        dim: 1,
        word: F::Value,
        mid: false,
        strong: false,
        one: [At { icon: (30, 29), name: (17, 71), value: (17, 101) }, At { icon: (27, 24), name: (17, 54), value: (17, 101) }],
        stat: one,
        mark: |p, s, _, col| {
            match s.on {
                Some(on) if s.tone != Tone::Press => {
                    p.rect_fill(77, 18, 38, 22, 11, if on { p.k.fill[0] } else { mix(p.k.card, p.k.label, 130) });
                    p.disc(if on { 104 } else { 88 }, 29, 8, p.k.card);
                }
                _ if s.tone == Tone::Warn => {
                    let [bg, ink] = p.k.alarm;
                    p.disc(104, 29, 11, bg);
                    p.rect_fill(103, 23, 3, 8, 1, ink);
                    p.rect_fill(103, 33, 3, 3, 1, ink);
                }
                _ => {}
            }
            col
        },
        pair: PairAt { icon: AT0, name: (17, 34, A::L), values: [(41, 67), (41, 98)], font: F::Value },
        pair_mark: |p, v| {
            for (y, ch) in [(59, v.icons[0]), (90, v.icons[1])] {
                p.icon(25, y, Icons::Small, ch, p.k.icon);
            }
        },
        room: |p, s| {
            p.surface(Tone::Plain, false);
            p.rect_fill(16, 59, 224, 2, 0, p.k.line);
            for (y, s) in [(33, &s[0]), (87, &s[1])] {
                let col = colours(p.t, &p.k, s.tone);
                p.icon(28, y, Icons::Tile, s.icon, col[3]);
                let w = p.fit(238, y + 9, A::R, if s.blank() { &[F::Label] } else { &[F::Value, F::Text] }, 130, &s.full(), col[1]);
                p.fit(49, y + 6, A::L, &[F::Label], 180 - w, &s.label, col[2]);
            }
        },
        wx: WxAt { icon: (206, 43, Icons::SkyBig), temp: (15, 63, A::L, F::Big), words: (17, 99, A::L, F::Label, true), range: (238, 99, A::R), air: (140, 58, A::M) },
        wx_mark: no_wx,
        clock: |p, n| {
            p.surface(Tone::Plain, false);
            let k = p.k;
            p.put(14, 80, A::L, F::Clock, &n.time, k.text);
            p.put(17, 116, A::L, F::Label, &format!("{}, {}", n.weekday, n.date), k.text);
            p.either(17, 140, A::L, 224, &n.lunar_line(", ")[1..], k.label);
            p.rect_fill(16, 155, 224, 2, 0, k.line);
            // the days of the week from Monday
            for d in 0..7 {
                let (x, today) = (32 + 32 * d, d as usize == n.wd);
                if today {
                    p.rect_fill(x - 16, 168, 32, 58, 14, k.fill[0]);
                }
                let (_, _, day, _) = lunar::civil(n.at + (d as i64 - n.wd as i64) * 86400);
                p.put(x, 191, A::M, F::Label, ["T2", "T3", "T4", "T5", "T6", "T7", "CN"][d as usize], if today { k.fill[1] } else { k.label });
                p.put(x, 215, A::M, F::Label, &day.to_string(), if today { k.fill[1] } else { k.text });
            }
        },
        shut: ShutAt { x: [16, 93, 170], y: 46, w: 70, h: 62, r: 12, line: 0, ink: on_btn, name: (17, 34, A::L, false) },
        shut_mark: no_shut,
        signs: Signs::Heads { w: 15.0, line: 2.2, stop: 14.0, solid: false },
    },
    credit: "Icon Phosphor (MIT), phông Plus Jakarta Sans (OFL).",
};

// ---------------------------------------------------------------- B3: slabs of stone

pub static B3: Style = Style {
    id: "B3",
    name: "Đá mài",
    light: true,
    base: Base {
        bg: 0xccc6c4,
        card: 0xe4dfdb,
        btn: 0xccc6c4,
        text: 0x1a1a19,
        label: 0x525150,
        icon: 0x1a1a19,
        line: 0xb5aeac,
        on: [0x1a1a19, 0xffffff, 0xccc6c4, 0xffffff],
        warn: [0xe4dfdb, 0xa2340a, 0x1a1a19, 0xa2340a],
        fill: [0x1a1a19, 0xffffff],
        alarm: [0xa2340a, 0xffffff],
        alert: 0xa2340a,
        red: 0xa32020,
        fam: &[],
        hues: false,
    },
    faces: [Face(Manrope600, 16, 0), Face(Manrope700, 20, 0), Face(Manrope700, 26, -3), Face(Manrope600, 54, -15), Face(Manrope600, 74, -25), Face(Manrope600, 108, -40), NONE, NONE],
    icons: [Material, Material],
    sizes: [22, 40, 52, 34, 38, 76],
    fade: 0.0,
    draw: Draw {
        surface: Surface::Card,
        inset: 2,
        radius: 6,
        dim: 1,
        word: F::Value,
        mid: false,
        strong: false,
        one: [At { icon: (101, 91), name: (14, 61), value: (14, 38) }, At { icon: (108, 101), name: (14, 61), value: (14, 38) }],
        stat: one,
        mark: |p, s, _, col| {
            if s.tone == Tone::Warn {
                p.frame(2, 2, 124, 116, 6, 3, (0, 0), 1.0, p.k.alarm[0]);
            }
            col
        },
        pair: PairAt { icon: AT0, name: (14, 105, A::L), values: [(14, 38), (14, 70)], font: F::Value },
        pair_mark: no_pair,
        room: tiles,
        wx: WxAt { icon: (204, 78, Icons::SkyBig), temp: (12, 56, A::L, F::Big), words: (14, 82, A::L, F::Label, true), range: (14, 105, A::L), air: (240, 33, A::R) },
        wx_mark: no_wx,
        clock: |p, n| {
            p.surface(Tone::Plain, false);
            let k = p.k;
            p.put(9, 108, A::L, F::Clock, &n.time[..2], k.text);
            p.put(9, 214, A::L, F::Clock, &n.time[3..], k.text);
            for (y, s, col) in [(38, n.weekday, k.text), (61, &n.date, k.label), (191, &n.lunar_long, k.text), (214, &n.lunar_year, k.label)] {
                p.put(147, y, A::L, F::Label, s, col);
            }
        },
        shut: ShutAt { x: [14, 92, 170], y: 46, w: 72, h: 60, r: 6, line: 0, ink: on_btn, name: (14, 33, A::L, true) },
        shut_mark: no_shut,
        signs: Signs::Heads { w: 17.0, line: 3.8, stop: 15.0, solid: true },
    },
    credit: "Icon Material Symbols (Apache 2.0), phông Manrope (OFL).",
};

// ---------------------------------------------------------------- C2: a pastel for every kind

pub static C2: Style = Style {
    id: "C2",
    name: "Phấn đêm",
    light: false,
    base: Base {
        bg: 0x121012,
        card: 0x312c4a,
        btn: 0x4b3f61,
        text: 0xdbc7f6,
        label: 0xdbc7f6,
        icon: 0xdbc7f6,
        line: 0x4b3f61,
        on: [0xdbd39b, 0x1b1824, 0x1b1824, 0x1b1824],
        warn: [0xf6c3a4, 0x1b1824, 0x1b1824, 0x1b1824],
        fill: [0xdbc7f6, 0x1b1824],
        alarm: [0xf6c3a4, 0x1b1824],
        alert: 0xf6c3a4,
        red: 0xff9b90,
        fam: &[
            duo(0x312c4a, 0xdbc7f6),
            duo(0x312c4a, 0xdbc7f6),
            duo(0x1b3c52, 0xaddbff),
            duo(0x1b3c52, 0xaddbff),
            duo(0x1b3c52, 0xaddbff),
            duo(0x3f3812, 0xdbd39b),
            duo(0x492c1b, 0xf6c3a4),
            duo(0x093c36, 0x9be3db),
            duo(0x492c1b, 0xf6c3a4),
            duo(0x312c4a, 0xdbc7f6),
        ],
        hues: true,
    },
    faces: [Face(BeVietnam500, 16, 0), Face(BeVietnam600, 20, 0), Face(BeVietnam600, 24, -3), Face(BeVietnam600, 48, -10), Face(BeVietnam600, 72, -20), Face(BeVietnam600, 88, -30), NONE, NONE],
    icons: [SolarDuo, SolarDuo],
    sizes: [24, 36, 50, 32, 38, 84],
    fade: 0.5,
    draw: Draw {
        surface: Surface::Card,
        inset: 4,
        radius: 22,
        dim: 0,
        word: F::Value,
        mid: false,
        strong: false,
        one: [At { icon: (35, 34), name: (18, 101), value: (18, 80) }, At { icon: (30, 28), name: (18, 84), value: (18, 63) }],
        stat: one,
        mark: |p, s, _, col| {
            if let Some(on) = s.on {
                if on {
                    p.rect_fill(65, 19, 46, 26, 13, col[1]);
                    p.disc(98, 32, 9, col[0]);
                } else {
                    p.frame(65, 19, 46, 26, 13, 2, (0, 0), 1.0, col[1]);
                    p.disc(78, 32, 7, col[1]);
                }
            }
            col
        },
        pair: PairAt { icon: AT0, name: (18, 101, A::L), values: [(18, 42), (18, 73)], font: F::Value },
        pair_mark: no_pair,
        room: side_by_side,
        wx: WxAt { icon: (192, 60, Icons::SkyBig), temp: (16, 55, A::L, F::Big), words: (18, 82, A::L, F::Label, false), range: (18, 101, A::L), air: (192, 110, A::M) },
        wx_mark: no_wx,
        clock: |p, n| {
            p.surface(Tone::Plain, false);
            let k = p.k;
            p.put(17, 93, A::L, F::Clock, &n.time[..2], k.text);
            p.put(17, 175, A::L, F::Clock, &n.time[3..], k.text);
            p.ring(171, 54, 26.0, 4.0, mix(k.card, k.text, 64));
            p.arc(171.0, 54.0, 26.0, 4.0, 0.0, n.part(), true, k.text);
            p.seconds(181, 60, n.sec, k.text);
            p.fit(143, 150, A::L, &[F::Value, F::Text], 102, n.weekday, k.text);
            p.put(143, 172, A::L, F::Label, &n.date, k.text);
            p.either(18, 218, A::L, 226, &n.lunar_line(" · "), k.text);
        },
        shut: ShutAt { x: [16, 93, 170], y: 16, w: 70, h: 62, r: 14, line: 0, ink: on_btn, name: (18, 101, A::L, false) },
        shut_mark: no_shut,
        signs: Signs::Heads { w: 17.0, line: 4.0, stop: 16.0, solid: true },
    },
    credit: "Icon Solar của 480 Design (CC BY 4.0), phông Be Vietnam Pro (OFL).",
};

// ---------------------------------------------------------------- D2: outlines only

pub static D2: Style = Style {
    id: "D2",
    name: "Nét viền",
    light: false,
    base: Base {
        bg: 0x082421,
        card: 0x15353a,
        btn: 0x1f484d,
        text: 0xeaf3ee,
        label: 0x9db8b4,
        icon: 0x9db8b4,
        line: 0x4c6d6e,
        on: [0x082421, 0xc6f26b, 0x9db8b4, 0xc6f26b],
        warn: [0x082421, 0xffb454, 0x9db8b4, 0xffb454],
        fill: [0xc6f26b, 0x082421],
        alarm: [0xffb454, 0x082421],
        alert: 0xffb454,
        red: 0xff9b80,
        fam: &[],
        hues: false,
    },
    faces: [Face(Grotesk400, 16, 0), Face(Grotesk500, 20, 0), Face(Grotesk500, 30, -5), Face(Grotesk300, 60, -20), Face(Grotesk300, 74, -25), Face(Grotesk300, 80, -25), NONE, NONE],
    icons: [Lucide, Lucide],
    sizes: [22, 32, 50, 32, 34, 64],
    fade: 0.0,
    draw: Draw {
        surface: Surface::Outline(2),
        inset: 5,
        radius: 14,
        dim: 1,
        word: F::Value,
        mid: false,
        strong: false,
        one: [At { icon: (31, 30), name: (18, 67), value: (17, 99) }, At { icon: (28, 25), name: (18, 53), value: (17, 100) }],
        stat: one,
        mark: |p, s, _, col| {
            if let Some(on) = s.on {
                let c = if on { p.k.fill[0] } else { p.k.label };
                p.frame(75, 20, 36, 20, 10, 2, (0, 0), 1.0, c);
                if on { p.disc(101, 30, 5, c) } else { p.ring(85, 30, 4.0, 2.0, c) }
            }
            col
        },
        pair: PairAt { icon: AT0, name: (18, 35, A::L), values: [(17, 69), (17, 99)], font: F::Value },
        pair_mark: no_pair,
        room: side_by_side,
        wx: WxAt { icon: (31, 30, Icons::Sky), temp: (237, 97, A::R, F::Big), words: (18, 67, A::L, F::Label, true), range: (18, 97, A::L), air: (238, 34, A::R) },
        wx_mark: no_wx,
        clock: |p, n| {
            p.surface(Tone::Plain, false);
            let k = p.k;
            // the seconds run round the edge
            p.frame(5, 5, 246, 230, 14, 4, (0, 0), n.part(), k.text);
            p.put(17, 92, A::L, F::Clock, &n.time, k.text);
            for (x, a, b) in [(18, n.weekday, &n.date), (130, &n.lunar_long, &n.lunar_note)] {
                p.fit(x, 179, A::L, &[F::Label], 118, a, k.text);
                p.fit(x, 203, A::L, &[F::Label], 118, b, k.label);
            }
            // a calendar leaf, and the moon
            p.frame(18, 127, 26, 25, 5, 2, (0, 0), 1.0, k.icon);
            p.rect_fill(19, 135, 24, 2, 0, k.icon);
            p.rect_fill(24, 123, 2, 7, 1, k.icon);
            p.rect_fill(36, 123, 2, 7, 1, k.icon);
            p.icon(143, 140, Icons::Sky, pic::MOON, k.icon);
        },
        shut: ShutAt { x: [18, 94, 170], y: 49, w: 68, h: 56, r: 14, line: 2, ink: on_btn, name: (18, 35, A::L, true) },
        shut_mark: no_shut,
        signs: Signs::Heads { w: 17.0, line: 2.2, stop: 16.0, solid: false },
    },
    credit: "Icon Lucide (ISC), phông Space Grotesk (OFL).",
};

// ---------------------------------------------------------------- E3: grooves and levers

pub static E3: Style = Style {
    id: "E3",
    name: "Cần gạt",
    light: true,
    base: Base {
        bg: 0x968a7f,
        card: 0xd6cfc6,
        btn: 0xffffff,
        text: 0x22262a,
        label: 0x4c4a45,
        icon: 0x6e675d,
        line: 0xa49e94,
        on: [0xd6cfc6, 0x155a42, 0x22262a, 0x155a42],
        warn: [0xd6cfc6, 0x8a3907, 0x22262a, 0x8a3907],
        fill: [0x1f7355, 0xffffff],
        alarm: [0xd9651b, 0x22262a],
        alert: 0x8a3907,
        red: 0x9c1f1f,
        fam: &[],
        hues: false,
    },
    faces: [Face(Inter500, 16, 0), Face(Inter600, 20, 0), Face(Inter600, 22, -2), Face(Inter600, 44, -10), Face(Inter600, 72, -25), Face(Inter600, 76, -30), NONE, NONE],
    icons: [Material, Material],
    sizes: [22, 32, 50, 46, 38, 68],
    fade: 0.0,
    draw: Draw {
        surface: Surface::Card,
        inset: 3,
        radius: 12,
        dim: 1,
        word: F::Value,
        mid: false,
        strong: true,
        one: [At { icon: AT0, name: (14, 32), value: (14, 104) }; 2],
        stat: groove,
        mark: no_mark,
        pair: PairAt { icon: AT0, name: (14, 32, A::L), values: [(14, 78), (14, 104)], font: F::Value },
        pair_mark: |p, v| {
            for (x, v) in [(92, &v.values[0]), (105, &v.values[1])] {
                p.rect_fill(x, 14, 9, 92, 4, p.k.line);
                if let Some(l) = v.2 {
                    let h = (92.0 * l) as i32;
                    p.rect_fill(x, 106 - h.max(9), 9, h.max(9), 4, p.k.text);
                }
            }
        },
        room: |p, s| {
            p.surface(Tone::Plain, false);
            for (y, s) in [(33, &s[0]), (84, &s[1])] {
                let col = colours(p.t, &p.k, s.tone);
                let w = p.fit(238, y, A::R, if s.blank() { &[F::Label] } else { &[F::Value, F::Text] }, 130, &s.full(), col[1]);
                p.fit(18, y, A::L, &[F::Label], 210 - w, &s.label, p.k.text);
                bar(p, y + 10, s.level.unwrap_or(0.0), p.k.text);
            }
        },
        wx: WxAt { icon: (206, 35, Icons::SkyBig), temp: (17, 55, A::L, F::Big), words: (0, 106, A::L, F::Label, false), range: (0, 0, A::L), air: (132, 50, A::M) },
        wx_mark: |p, v| {
            bar(p, 73, v.level, p.k.text);
            if v.old {
                p.put(18, 106, A::L, F::Label, &v.range, v.range_col);
                p.fit(238, 106, A::R, &[F::Label], 130, v.words, p.k.text);
                return;
            }
            p.put(18, 106, A::L, F::Label, &v.lo, p.k.label);
            p.put(239, 106, A::R, F::Label, &v.hi, p.k.label);
            p.fit(128, 106, A::M, &[F::Label], 150, v.words, p.k.text);
        },
        clock: |p, n| {
            p.surface(Tone::Plain, false);
            let k = p.k;
            p.put(14, 86, A::L, F::Clock, &n.time, k.text);
            bar(p, 112, n.part(), k.text);
            p.fit(18, 160, A::L, &[F::Value, F::Text], 94, n.weekday, k.text);
            p.put(238, 160, A::R, F::Value, &n.date, k.text);
            p.put(18, 192, A::L, F::Label, &n.lunar_long, k.label);
            p.put(18, 217, A::L, F::Label, &n.lunar_note, k.label);
        },
        shut: ShutAt { x: [18, 93, 167], y: 46, w: 71, h: 56, r: 7, line: 0, ink: on_btn, name: (18, 32, A::L, true) },
        shut_mark: |p| p.rect_fill(14, 42, 228, 64, 10, p.k.line),
        signs: Signs::Icons,
    },
    credit: "Icon Material Symbols (Apache 2.0), phông Inter (OFL).",
};

/// A lying gauge, filled as far as `part`.
fn bar(p: &mut Pen, y: i32, part: f32, col: u16) {
    p.rect_fill(18, y, 220, 10, 5, p.k.line);
    if part > 0.0 {
        p.rect_fill(18, y, ((220.0 * part) as i32).max(10), 10, 5, col);
    }
}

/// Name, value, and on the right a groove: a lever for a switch, a door that is up or down, a drop, a
/// gauge; only its outline when nothing is known.
fn groove(p: &mut Pen, s: &Stat, col: [u16; 4]) {
    let k = p.k;
    let small = p.t.font(F::Label);
    // without a scale there is no gauge: the name has the whole width
    let bare = s.tone == Tone::Plain && s.level.is_none();
    let lines = wrap(&small, &s.label, if bare { 100 } else { 52 }, 3);
    // a groove that is a little narrower when a word needs it
    let dx = if !bare && lines.iter().any(|l| l.ends_with('…')) { 6 } else { 0 };
    let lines = if dx > 0 { wrap(&small, &s.label, 60, 3) } else { lines };
    for (i, l) in lines.iter().enumerate() {
        p.put(14, 32 + 20 * i as i32, A::L, F::Label, l, if s.blank() { col[2] } else { k.text });
    }
    // a long value goes under a shorter groove
    let value = s.full();
    let fonts: &[F] = if s.blank() { &[F::Label] } else { &[F::Value, F::Text] };
    let wide = fonts.iter().all(|f| p.t.font(*f).text_width(&value) > 54);
    p.fit(14, 104, A::L, fonts, if wide || bare { 102 } else { 54 }, &value, col[1]);
    if bare {
        return;
    }
    let tall = if wide { 66 } else { 92 };
    let track = match s.tone {
        Tone::On => k.fill[0],
        Tone::Warn => k.alarm[0],
        _ => k.line,
    };
    if s.blank() {
        return p.frame(70 + dx, 14, 44 - dx, tall, 10, 2, (6, 5), 1.0, k.icon);
    }
    if let Some(l) = s.level {
        p.rect_fill(92, 14, 22, tall, 10, track);
        let h = (tall as f32 * l) as i32;
        if h > 0 {
            p.rect_fill(92, 14 + tall - h.max(20), 22, h.max(20), 10, k.text);
        }
        return;
    }
    p.rect_fill(70 + dx, 14, 44 - dx, tall, 10, track);
    match s.on {
        Some(true) => {
            p.rect_fill(74 + dx, 18, 36 - dx, 44, 7, k.btn[0]);
            p.rect_fill(90 + dx / 2, 32, 4, 16, 1, track);
        }
        Some(false) => {
            p.rect_fill(74 + dx, 58, 36 - dx, 44, 7, k.btn[0]);
            p.ring(92 + dx / 2, 80, 6.5, 3.0, k.icon);
        }
        None if s.tone == Tone::Press => p.rect_fill(74 + dx, 38, 36 - dx, 44, 7, k.btn[0]),
        None if s.icon == pic::ROLLER_DOOR => {
            // the door hangs down as far as it is closed
            let h = if s.tone == Tone::Warn { 28 } else { tall };
            p.c.round_rect4(p.x + 70 + dx, p.y + 14, 44 - dx, h, if h < tall { [10, 10, 0, 0] } else { [10; 4] }, k.text);
            for y in (22..14 + h - 4).step_by(7) {
                p.rect_fill(76 + dx, y, 32 - dx, 2, 0, mix(k.text, k.card, 150));
            }
        }
        None => {
            // up = open, wet
            let y = if s.tone == Tone::Warn { 36 } else { tall - 8 };
            p.disc(92 + dx / 2, y, 18, k.text);
            p.icon(92 + dx / 2, y, Icons::Small, s.icon, k.card);
        }
    }
}
