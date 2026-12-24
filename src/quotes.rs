//! Draws exchange rates and stock prices (market.rs): the two tiles of the 7" grid, the same for every style and for
//! the look without one (`Face` has the colours and fonts), and the two full-screen pages (detail.rs).

use crate::font::FontOf;
use crate::gfx::*;
use crate::grid::{fit, wrap, SW};
use crate::lunar;
use crate::market::{self, Line, Trend};
use crate::theme::Skin;

type Rect = (i32, i32, i32, i32);

/// Up, down, unchanged, ceiling, floor on the dark tiles of the look without a style.
pub const PLAIN: [u16; 5] = [GREEN, rgb(255, 122, 114), AMBER, rgb(206, 147, 255), rgb(90, 205, 250)];
/// Air quality from good to hazardous, the same.
pub const PLAIN_AIR: [u16; 6] = [GREEN, rgb(240, 200, 40), rgb(255, 150, 60), rgb(255, 122, 114), rgb(206, 147, 255), rgb(240, 130, 160)];

/// Colours and fonts of a tile.
pub struct Face<'a> {
    pub small: FontOf<'a>,
    pub text: FontOf<'a>,
    pub value: FontOf<'a>,
    /// Figures only.
    pub big: FontOf<'a>,
    pub fg: u16,
    pub muted: u16,
    pub alert: u16,
    pub line: u16,
    /// In the order of `Trend`.
    pub trend: [u16; 5],
}

impl Face<'_> {
    fn col(&self, t: Trend) -> u16 {
        self.trend[t as usize]
    }
}

/// Text with its baseline at `y`.
fn put(c: &mut Canvas, f: &FontOf, x: i32, y: i32, t: &str, col: u16) -> i32 {
    c.text(f, x, y - f.ascent as i32, t, col)
}

fn put_right(c: &mut Canvas, f: &FontOf, x: i32, y: i32, t: &str, col: u16) {
    put(c, f, x - f.text_width(t), y, t, col);
}

/// Up, down or level with its middle at (x, y), 13 px wide.
fn arrow(c: &mut Canvas, x: i32, y: i32, t: Trend, col: u16) {
    match t.dir() {
        1 => c.triangle_up(x, y, 7, col),
        -1 => c.triangle_down(x, y, 7, col),
        _ => c.fill(x - 5, y - 1, 11, 3, col),
    }
}
const ARROW: i32 = 18;

/// Air quality: the face and `t`, from `x` on with the baseline at `y`.
pub fn air(c: &mut Canvas, f: &FontOf, x: i32, y: i32, level: usize, t: &str, col: u16) {
    face(c, x as f32 + 13.0, y as f32 - f.ascent as f32 * 0.36, level, col);
    put(c, f, x + FACE, y, t, col);
}

/// Room for the face left of the text.
pub const FACE: i32 = 32;

/// How the air is, 26 px wide, in lines of one colour so that it needs no ground of its own: smile, straight
/// mouth, frown, frown and slanted brows, open mouth and slanted brows, crosses for eyes.
fn face(c: &mut Canvas, x: f32, y: f32, level: usize, col: u16) {
    const W: f32 = 2.2;
    const THIN: f32 = 1.9;
    c.arc(x, y, 11.8, W, 0.0, 1.0, false, col);
    for side in [-1.0, 1.0] {
        let ex = x + side * 4.4;
        if level == 5 {
            c.line(ex - 2.0, y - 4.9, ex + 2.0, y - 0.9, THIN, col);
            c.line(ex - 2.0, y - 0.9, ex + 2.0, y - 4.9, THIN, col);
        } else {
            let ey = if level >= 3 { y - 1.4 } else { y - 2.8 };
            c.line(ex, ey, ex, ey, 3.3, col);
        }
        if level == 3 || level == 4 {
            // high in the middle: worried
            c.line(ex - side * 1.9, y - 7.0, ex + side * 2.3, y - 5.2, THIN, col);
        }
    }
    match level {
        0 => c.arc(x, y - 0.6, 6.5, W, 0.31, 0.38, true, col),
        1 => c.line(x - 4.3, y + 4.7, x + 4.3, y + 4.7, W, col),
        // open mouth
        4 => c.arc(x, y + 5.0, 2.6, W, 0.0, 1.0, false, col),
        _ => c.arc(x, y + 9.3, 5.6, W, 0.87, 0.26, true, col),
    }
}

/// The first of `fonts` that has the letters of `t` and room for it.
fn pick<'a>(fonts: &[&FontOf<'a>], t: &str, max: i32) -> FontOf<'a> {
    **fonts.iter().find(|f| f.has(t) && f.text_width(t) <= max).or(fonts.last()).unwrap()
}

/// How many codes a tile of this size shows.
pub fn shown(cols: i32, rows: i32) -> usize {
    match (cols, rows) {
        (1, 1) => 1,
        (1, _) | (_, 1) => 3,
        _ => 6,
    }
}

/// A note without the words it can do without, where there is no room for them.
fn short_note(f: &FontOf, t: &str, max: i32) -> String {
    if f.text_width(t) <= max {
        return t.into();
    }
    fit(f, &t.replace("lúc ", "").replace("Đóng cửa ", "Đóng "), max)
}

fn title(kind: &str) -> &'static str {
    match kind {
        "fx" => "Tỷ giá",
        "metal" => "Vàng, bạc",
        "coin" => "Tiền ảo",
        _ => "Chứng khoán",
    }
}

/// The tile's own: metals or crypto alone are no exchange rates.
fn tile_title(kind: &str, lines: &[Line]) -> &'static str {
    let first = lines.first().map_or("fx", |l| market::group(&l.code));
    title(if kind == "fx" && lines.iter().all(|l| market::group(&l.code) == first) { first } else { kind })
}

/// The tile on `r`, whose surface is there already. `cells` = its size in cells.
pub fn tile(c: &mut Canvas, k: &Face, r: Rect, cells: (i32, i32), kind: &str, codes: &[String], transfer: bool) {
    let n = shown(cells.0, cells.1);
    let codes = &codes[..codes.len().min(n)];
    let lines = market::lines(kind, codes, transfer);
    let note = market::note(kind, codes);
    let (x, y, w, h) = r;
    if !lines.iter().any(|l| l.known) && note.is_none() {
        let e = market::error(kind, codes);
        // the code in brackets is for the web page
        let msg = if e.is_empty() { "Đang lấy số liệu…" } else { e.split(" (").next().unwrap_or(&e) };
        put(c, &k.small, x + 12, y + 26, tile_title(kind, &lines), k.muted);
        for (i, l) in wrap(&k.small, msg, w - 14, ((h - 42) / 20).max(1) as usize).iter().enumerate() {
            put(c, &k.small, x + 12, y + 50 + i as i32 * 20, l, k.fg);
        }
        return;
    }
    let note = note.map(|(t, old)| (t, if old { k.alert } else { k.muted }));
    match lines.as_slice() {
        [l] => one(c, k, r, kind, l, transfer, note),
        _ if w < 200 => blocks(c, k, r, kind, &lines, note),
        _ => rows(c, k, r, kind, &lines, note),
    }
}

/// Arrow and percent, the arrow's left end at `x`. Returns the width.
fn change(c: &mut Canvas, f: &FontOf, x: i32, y: i32, l: &Line, col: u16) -> i32 {
    if l.pct.is_empty() {
        return 0;
    }
    arrow(c, x + 6, y - f.ascent as i32 * 36 / 100, l.trend, col);
    ARROW + put(c, f, x + ARROW, y, &l.pct, col)
}

fn change_right(c: &mut Canvas, f: &FontOf, x: i32, y: i32, l: &Line, col: u16) {
    if !l.pct.is_empty() {
        change(c, f, x - ARROW - f.text_width(&l.pct), y, l, col);
    }
}

fn one(c: &mut Canvas, k: &Face, r: Rect, kind: &str, l: &Line, transfer: bool, note: Option<(String, u16)>) {
    let (x, y, w, h) = r;
    let col = k.col(l.trend);
    let fg = if !l.known { k.muted } else if kind == "stk" { col } else { k.fg };
    let pad = if w < 200 { 12 } else { 18 };
    let (tx, right) = (x + pad, x + w - pad);
    if w < 200 {
        // under each other: what it is, the price, the change, the note
        let f = pick(&[&k.value, &k.text, &k.small], &l.price, w - 2 * pad + 4);
        let top = if h < 150 { y } else { y + 14 };
        let at = match (h < 150, note.is_some()) {
            (true, true) => [23, 51, 73, 94],
            (true, false) => [27, 60, 86, 0],
            (false, _) => [24, 76, 108, 142],
        };
        put(c, &k.small, tx, top + at[0], &fit(&k.small, &l.name, w - 2 * pad), k.muted);
        put(c, &f, tx, top + at[1], &fit(&f, &l.price, w - 14), fg);
        change(c, &k.small, tx, top + at[2], l, col);
        if let Some((t, col)) = note {
            put(c, &k.small, tx, top + at[3], &short_note(&k.small, &t, w - 2 * pad + 6), col);
        }
        return;
    }
    let metal = market::metal(&l.code).filter(|_| kind == "fx");
    let coin = kind == "fx" && market::group(&l.code) == "coin";
    let name = match metal {
        None if coin => format!("{}, USD", l.name),
        // the time of an old price needs the room
        Some(m) if note.is_none() => format!("{}, {}", l.name, m.3.replace("nghìn đồng", "nghìn")),
        Some(_) => l.name.clone(),
        None if kind == "fx" => format!("{}, giá bán", l.name),
        None => l.name.clone(),
    };
    let mut max = right - tx;
    if let Some((t, col)) = &note {
        let t = short_note(&k.small, t, max - 10 - k.small.text_width(&name));
        put_right(c, &k.small, right, y + 30, &t, *col);
        max -= k.small.text_width(&t) + 10;
    }
    put(c, &k.small, tx, y + 30, &fit(&k.small, &name, max), k.muted);
    let side = k.small.text_width(&l.pct) + ARROW;
    let f = pick(&[&k.big, &k.value, &k.text, &k.small], &l.price, right - tx - if l.pct.is_empty() { 0 } else { side + 12 });
    let base = if h < 150 { y + h - 24 } else { y + 88 };
    put(c, &f, tx, base, &l.price, fg);
    if !l.pct.is_empty() {
        put_right(c, &k.small, right, base - 21, &l.diff, col);
        change_right(c, &k.small, right, base, l, col);
    }
    if h < 150 {
        return;
    }
    let (top, bottom) = (y + 108, y + h - 16);
    if kind == "fx" {
        let Some(r) = market::rate_of(&l.code) else { return };
        if metal.is_some() || coin {
            // the world's price has no other side
            let rows = match r.change {
                _ if coin => [("Cao 24 giờ", r.hi), ("Thấp 24 giờ", r.lo)].into_iter().filter(|r| r.1 > 0.0).collect(),
                _ if r.cash > 0.0 => vec![("Mua vào", r.cash), ("Bán ra", r.sell)],
                Some(c) => vec![("7:00 sáng", r.sell - c)],
                None => vec![],
            };
            let step = ((bottom - top) / 2).min(44);
            for (i, (label, v)) in rows.into_iter().enumerate() {
                let by = top + i as i32 * step + step / 2 + 7;
                put_right(c, &k.text, right, by, &market::rate_full(v), k.fg);
                put(c, &k.small, tx, by - 1, label, k.muted);
            }
            return;
        }
        // the way of buying that was picked comes first
        let mut buy = [("Mua tiền mặt", r.cash), ("Chuyển khoản", r.transfer)];
        if transfer {
            buy.swap(0, 1);
        }
        let step = ((bottom - top) / 2).min(44);
        for (i, (label, v)) in buy.into_iter().enumerate() {
            let by = top + i as i32 * step + step / 2 + 7;
            put_right(c, &k.text, right, by, &market::rate_full(v), k.fg);
            put(c, &k.small, tx, by - 1, label, k.muted);
        }
    } else if let Some(h) = market::hist(&l.code) {
        chart(c, (tx, top, right - tx, bottom - top), &h.close, market::quote(&l.code).map(|q| q.re), col, k.line);
    }
}

/// Two or three codes in a tall narrow tile.
fn blocks(c: &mut Canvas, k: &Face, r: Rect, kind: &str, lines: &[Line], note: Option<(String, u16)>) {
    let (x, y, w, h) = r;
    let foot = if note.is_some() { 22 } else { 0 };
    let step = (h - 16 - foot) / lines.len() as i32;
    for (i, l) in lines.iter().enumerate() {
        let top = y + 8 + i as i32 * step + (step - 62) / 2;
        let col = k.col(l.trend);
        put(c, &k.small, x + 12, top + 15, &fit(&k.small, &l.name, w - 24), k.muted);
        let f = pick(&[&k.text, &k.small], &l.price, w - 20);
        put(c, &f, x + 12, top + 37, &fit(&f, &l.price, w - 20), if !l.known { k.muted } else if kind == "stk" { col } else { k.fg });
        change(c, &k.small, x + 12, top + 57, l, col);
    }
    if let Some((t, col)) = note {
        put(c, &k.small, x + 12, y + h - 12, &short_note(&k.small, &t, w - 18), col);
    }
}

/// A line for every code.
fn rows(c: &mut Canvas, k: &Face, r: Rect, kind: &str, lines: &[Line], note: Option<(String, u16)>) {
    let (x, y, w, h) = r;
    let tall = h >= 150;
    let pad = if tall { 18 } else { 16 };
    let (tx, right) = (x + pad, x + w - pad);
    // with room: what the bank or the shop pays for it too, else the percent
    let small = |t: fn(&Line) -> &str| lines.iter().map(|l| k.small.text_width(t(l))).max().unwrap_or(0);
    let buys = tall && kind == "fx" && lines.iter().any(|l| l.known && l.buy != "–") && small(|l| &l.name) + small(|l| &l.buy) + small(|l| &l.price) + ARROW + 34 <= right - tx;
    let head = if tall { 36 } else { 6 };
    let foot = if note.is_some() && (buys || !tall) { 24 } else { 6 };
    let step = ((h - head - foot) / lines.len() as i32).min(52);
    let f = if step >= 28 { &k.text } else { &k.small };
    let narrow = |l: &&Line| k.small.text_width(&l.name) + k.small.text_width(&l.price) + k.small.text_width(&l.pct) + ARROW + 20 > right - tx;
    let mut lines = lines.to_vec();
    let tight = !buys && lines.iter().filter(|l| l.known).any(|l| narrow(&l));
    if tight {
        // no room for "VN-Index 1.605,59 ▲ +0,86%": no arrows, the thousands go without decimals, gold has its short name
        for l in &mut lines {
            if kind == "fx" {
                l.name = match l.code.as_str() {
                    "SJC" => "SJC".into(),
                    "NHAN" => "Nhẫn".into(),
                    "24K" => "24K".into(),
                    _ => continue,
                };
            } else if let Some(v) = market::quote(&l.code).map(|q| q.price).filter(|v| *v >= 1000.0) {
                l.price = market::figure(v, 0);
            }
        }
    }
    let widest = |f: &FontOf, t: fn(&Line) -> &str| lines.iter().map(|l| f.text_width(t(l))).max().unwrap_or(0);
    // all lines in the bigger font, or none
    let need = widest(f, |l| &l.name) + widest(f, |l| &l.price) + if buys { ARROW + widest(f, |l| &l.buy) } else { ARROW + widest(&k.small, |l| &l.pct) } + 26;
    let f = if need <= right - tx { f } else { &k.small };
    let pct = right - widest(&k.small, |l| &l.pct) - if tight { 10 } else { ARROW + 12 };
    let buy = right - widest(f, |l| &l.price).max(k.small.text_width("Bán")) - 16;
    if tall {
        put(c, &k.small, tx, y + 28, tile_title(kind, &lines), k.muted);
        if buys {
            put_right(c, &k.small, buy, y + 28, "Mua", k.muted);
            put_right(c, &k.small, right, y + 28, "Bán", k.muted);
        }
    }
    if let Some((t, col)) = &note {
        if tall && !buys {
            let t = short_note(&k.small, t, right - tx - 12 - k.small.text_width(tile_title(kind, &lines)));
            put_right(c, &k.small, right, y + 28, &t, *col);
        } else {
            put(c, &k.small, tx, y + h - 9, t, *col);
        }
    }
    let top = y + head + ((h - head - foot) - step * lines.len() as i32) / 2;
    for (i, l) in lines.iter().enumerate() {
        let base = top + i as i32 * step + step / 2 + f.ascent as i32 * 36 / 100;
        let col = k.col(l.trend);
        if tall && i > 0 {
            c.fill(tx, top + i as i32 * step, right - tx, 1, k.line);
        }
        let nw = put(c, f, tx, base, &l.name, k.fg);
        if !l.known {
            put_right(c, &k.small, right, base, &fit(&k.small, &l.price, right - tx - nw - 10), k.muted);
        } else if buys {
            if !l.pct.is_empty() {
                arrow(c, tx + nw + 14, base - f.ascent as i32 * 36 / 100, l.trend, col);
            }
            put_right(c, f, buy, base, &l.buy, k.muted);
            put_right(c, f, right, base, &l.price, k.fg);
        } else {
            put_right(c, f, pct, base, &l.price, if kind == "stk" { col } else { k.fg });
            if tight {
                put_right(c, &k.small, right, base, &l.pct, col);
            } else {
                change_right(c, &k.small, right, base, l, col);
            }
        }
    }
}

/// The closes as a line, the reference price as a broken one. Returns (lowest, highest).
fn chart(c: &mut Canvas, r: Rect, pts: &[f32], re: Option<f32>, col: u16, line: u16) -> Option<(f32, f32)> {
    let (x, y, w, h) = r;
    if pts.len() < 2 || h < 24 {
        return None;
    }
    let lo = pts.iter().copied().fold(f32::MAX, f32::min);
    let hi = pts.iter().copied().fold(f32::MIN, f32::max);
    let span = (hi - lo).max(hi * 0.0005);
    let py = |v: f32| y as f32 + 4.0 + (hi - v) / span * (h - 8) as f32;
    let px = |i: usize| x as f32 + 3.0 + i as f32 * (w - 7) as f32 / (pts.len() - 1) as f32;
    if let Some(v) = re.filter(|v| (lo..=hi).contains(v)) {
        let ry = py(v) as i32;
        (0..w / 10).for_each(|i| c.fill(x + i * 10, ry, 6, 1, line));
    }
    for i in 1..pts.len() {
        c.line(px(i - 1), py(pts[i - 1]), px(i), py(pts[i]), 2.4, col);
    }
    let last = pts.len() - 1;
    c.disc(px(last) as i32, py(pts[last]) as i32, 4, col);
    Some((lo, hi))
}

// ---------------------------------------------------------------- full-screen pages

/// Buttons in the header: prices, rates, metals, crypto.
pub const TABS: [Rect; 4] = [(16, 10, 150, 44), (174, 10, 94, 44), (276, 10, 122, 44), (406, 10, 104, 44)];
const LEFT: Rect = (16, 66, 392, 526);
const RIGHT: Rect = (420, 66, SW - 420 - 16, 526);

/// Row `i` of the shares in the list.
pub fn share_row(i: usize) -> Rect {
    let h = (LEFT.3 - 12) / market::MAX_STK as i32;
    (LEFT.0 + 6, LEFT.1 + 6 + i as i32 * h, LEFT.2 - 12, h)
}

fn header(c: &mut Canvas, k: &Skin, kind: &str, codes: &[String]) {
    for (r, (t, name)) in TABS.into_iter().zip(["stk", "fx", "metal", "coin"].map(|k| (k, title(k)))) {
        let (bg, fg) = if t == kind { (k.today[0], k.today[1]) } else { (k.btn, k.fg) };
        c.round_rect(r.0, r.1, r.2, r.3, k.radius * 5 / 7, bg);
        c.text_center(&k.text, r.0 + r.2 / 2, r.1 + (r.3 - k.text.line_height as i32) / 2, name, fg);
    }
    let from = match kind {
        "fx" => "Vietcombank",
        "metal" => "Phú Quý",
        "coin" => "Binance",
        _ => "VPS",
    };
    let kind = if kind == "stk" { kind } else { "fx" };
    let Some(at) = market::taken(kind, codes) else { return };
    let note = market::note(kind, codes);
    let old = note.as_ref().is_some_and(|n| n.1);
    let t = match note {
        Some((n, false)) => n,
        _ => format!("{at}, {from}"),
    };
    c.text(&k.small, 522, 25, &fit(&k.small, &t, 178), if old { k.stale } else { k.muted });
}

/// Said instead of the values.
fn empty(c: &mut Canvas, k: &Skin, kind: &str, codes: &[String]) {
    let e = market::error(if kind == "stk" { kind } else { "fx" }, codes);
    let msg = if codes.is_empty() {
        match kind {
            "stk" => "Chưa có thẻ Chứng khoán trên màn. Thêm ở trang web, mục Màn hình 7\".",
            "fx" => "Chưa có ngoại tệ nào trên màn. Thêm vào thẻ Tỷ giá, vàng, tiền ảo ở trang web, mục Màn hình 7\".",
            "coin" => "Chưa có tiền ảo nào trên màn. Thêm vào thẻ Tỷ giá, vàng, tiền ảo ở trang web, mục Màn hình 7\".",
            _ => "Chưa có vàng, bạc trên màn. Thêm vào thẻ Tỷ giá, vàng, tiền ảo ở trang web, mục Màn hình 7\".",
        }
        .into()
    } else if e.is_empty() {
        "Đang lấy số liệu…".into()
    } else {
        e
    };
    for (i, l) in wrap(&k.text, &msg, SW - 160, 6).iter().enumerate() {
        c.text_center(&k.text, SW / 2, 260 + i as i32 * 32, l, k.muted);
    }
}

pub fn paint_shares(c: &mut Canvas, k: &Skin, codes: &[String], sel: usize) {
    header(c, k, "stk", codes);
    let lines = market::lines("stk", codes, false);
    if !lines.iter().any(|l| l.known) {
        return empty(c, k, "stk", codes);
    }
    let sel = sel.min(lines.len() - 1);
    c.round_rect(LEFT.0, LEFT.1, LEFT.2, LEFT.3, k.radius, k.card);
    for (i, l) in lines.iter().enumerate() {
        let (x, y, w, h) = share_row(i);
        if i == sel {
            c.round_rect(x, y, w, h, k.radius * 5 / 7, k.btn);
        }
        let base = y + h / 2 + 7;
        let col = if l.known { k.trend[l.trend as usize] } else { k.muted };
        put(c, &k.text, x + 12, base, &l.name, k.fg);
        if l.known {
            put_right(c, &k.text, x + w - 104, base, &l.price, col);
            change_right(c, &k.small, x + w - 12, base, l, col);
        } else {
            put_right(c, &k.small, x + w - 12, base, &l.price, col);
        }
    }

    let (x, y, w, h) = RIGHT;
    c.round_rect(x, y, w, h, k.radius, k.card);
    let (x, w) = (x + 22, w - 44);
    let l = &lines[sel];
    let col = if l.known { k.trend[l.trend as usize] } else { k.muted };
    put(c, &k.text, x, y + 38, &l.name, k.muted);
    if !l.known {
        put(c, &k.text, x, y + 88, &l.price, k.fg);
        return;
    }
    let pw = put(c, &k.huge, x, y + 106, &l.price, col);
    put(c, &k.text, x + pw + 20, y + 76, &l.diff, col);
    change(c, &k.text, x + pw + 20, y + 104, l, col);
    let Some(q) = market::quote(&l.code) else { return };
    // what is not known has no cell
    let cells: Vec<(&str, f32)> = [("Tham chiếu", q.re), ("Cao nhất", q.hi), ("Thấp nhất", q.lo), ("Trần", q.ceil), ("Sàn", q.floor)].into_iter().filter(|c| c.1 > 0.0).collect();
    for (i, (label, v)) in cells.iter().enumerate() {
        let cx = x + i as i32 * (w / 5);
        put(c, &k.small, cx, y + 146, label, k.muted);
        put(c, &k.text, cx, y + 172, &market::figure(*v, 2), k.fg);
    }
    c.fill(x, y + 194, w, 1, k.btn);
    let Some(hist) = market::hist(&l.code) else {
        put(c, &k.small, x, y + 224, "Chưa có giá các phiên trước", k.muted);
        return;
    };
    put(c, &k.small, x, y + 222, &format!("Giá đóng cửa {} phiên", hist.close.len()), k.muted);
    // the scale stands right of the line
    let room = k.small.text_width(&market::figure(hist.close.iter().copied().fold(0.0, f32::max), 2)) + 12;
    let area = (x, y + 240, w - room, h - 240 - 44);
    if let Some((lo, hi)) = chart(c, area, &hist.close, Some(q.re), col, k.muted) {
        put_right(c, &k.small, x + w, area.1 + 10, &market::figure(hi, 2), k.muted);
        put_right(c, &k.small, x + w, area.1 + area.3, &market::figure(lo, 2), k.muted);
    }
    let day = |d: Option<&i64>| d.map_or(String::new(), |d| {
        let (_, m, d, _) = lunar::from_jd(*d);
        format!("{d}/{m}")
    });
    put(c, &k.small, x, y + h - 18, &day(hist.days.first()), k.muted);
    put_right(c, &k.small, x + w - room, y + h - 18, &day(hist.days.last()), k.muted);
}

/// The bank's whole table, the picked currencies first.
pub fn paint_rates(c: &mut Canvas, k: &Skin, codes: &[String]) {
    let codes: Vec<String> = codes.iter().filter(|c| market::group(c) == "fx").cloned().collect();
    header(c, k, "fx", &codes);
    let mut all = market::rates();
    if all.is_empty() || codes.is_empty() {
        return empty(c, k, "fx", &codes);
    }
    // stable: the others stay in the bank's order
    all.sort_by_key(|r| codes.iter().position(|c| *c == r.code).unwrap_or(usize::MAX));
    let (w, h) = ((SW - 32 - 12) / 2, (LEFT.3 - 40) / 10);
    for half in 0..2 {
        let x = 16 + half as i32 * (w + 12);
        c.round_rect(x, LEFT.1, w, LEFT.3, k.radius, k.card);
        let cols = [x + 246, x + 366, x + w - 16];
        for (cx, t) in cols.into_iter().zip(["Mua tiền mặt", "Chuyển khoản", "Bán"]) {
            put_right(c, &k.small, cx, LEFT.1 + 26, t, k.muted);
        }
        for (i, r) in all.iter().skip(half * 10).take(10).enumerate() {
            let y = LEFT.1 + 36 + i as i32 * h;
            let base = y + h / 2 + 6;
            if i > 0 {
                c.fill(x + 16, y, w - 32, 1, k.btn);
            }
            let picked = codes.contains(&r.code);
            let nw = put(c, &k.text, x + 16, base + 1, &r.code, if picked { k.fg } else { k.muted });
            let l = &market::lines("fx", std::slice::from_ref(&r.code), false)[0];
            if !l.pct.is_empty() {
                arrow(c, x + 16 + nw + 14, base - 5, l.trend, k.trend[l.trend as usize]);
            }
            for (cx, v) in cols.into_iter().zip([r.cash, r.transfer, r.sell]) {
                put_right(c, &k.small, cx, base, &market::rate_full(v), k.fg);
            }
        }
    }
}

/// All gold and silver prices, the picked ones brighter.
pub fn paint_metals(c: &mut Canvas, k: &Skin, codes: &[String]) {
    let codes: Vec<String> = codes.iter().filter(|c| market::group(c) == "metal").cloned().collect();
    header(c, k, "metal", &codes);
    let all = market::METALS.map(|m| m.0.to_string());
    let lines = market::lines("fx", &all, false);
    if codes.is_empty() || !lines.iter().any(|l| l.known) {
        return empty(c, k, "metal", &codes);
    }
    let (x, y, w, h) = (LEFT.0, LEFT.1, SW - 2 * LEFT.0, LEFT.3);
    c.round_rect(x, y, w, h, k.radius, k.card);
    let (tx, right) = (x + 22, x + w - 22);
    let cols = [right - 350, right - 180, right];
    for (cx, t) in cols.into_iter().zip(["Mua vào", "Bán ra", "Thay đổi"]) {
        put_right(c, &k.small, cx, y + 30, t, k.muted);
    }
    let step = (h - 42 - 38) / lines.len() as i32;
    for (i, (l, m)) in lines.iter().zip(&market::METALS).enumerate() {
        let top = y + 42 + i as i32 * step;
        let base = top + step / 2 + 8;
        c.fill(tx, top, right - tx, 1, k.btn);
        put(c, &k.text, tx, base - 11, m.2, if codes.contains(&l.code) { k.fg } else { k.muted });
        put(c, &k.small, tx, base + 13, m.3, k.muted);
        let Some(r) = market::rate_of(&l.code) else {
            put_right(c, &k.text, cols[1], base, &l.price, k.muted);
            continue;
        };
        if r.cash > 0.0 {
            put_right(c, &k.text, cols[0], base, &market::rate_full(r.cash), k.fg);
        }
        put_right(c, &k.text, cols[1], base, &market::rate_full(r.sell), k.fg);
        if !l.pct.is_empty() {
            let col = k.trend[l.trend as usize];
            put_right(c, &k.text, right, base - 11, &l.diff, col);
            change_right(c, &k.small, right, base + 13, l, col);
        }
    }
    let foot = "Trong nước theo Phú Quý (hoặc PNJ), so với hôm trước. Thế giới theo gold-api.com, so với 7:00 sáng.";
    put(c, &k.small, tx, y + h - 14, &fit(&k.small, foot, right - tx), k.muted);
}

/// All crypto prices, the picked ones brighter.
pub fn paint_coins(c: &mut Canvas, k: &Skin, codes: &[String]) {
    let codes: Vec<String> = codes.iter().filter(|c| market::group(c) == "coin").cloned().collect();
    header(c, k, "coin", &codes);
    let all = market::COINS.map(|m| m.0.to_string());
    let lines = market::lines("fx", &all, false);
    if codes.is_empty() || !lines.iter().any(|l| l.known) {
        return empty(c, k, "coin", &codes);
    }
    let (x, y, w, h) = (LEFT.0, LEFT.1, SW - 2 * LEFT.0, LEFT.3);
    c.round_rect(x, y, w, h, k.radius, k.card);
    let (tx, right) = (x + 22, x + w - 22);
    let cols = [right - 500, right - 350, right - 200, right];
    for (cx, t) in cols.into_iter().zip(["Thấp 24 giờ", "Cao 24 giờ", "Giá (USD)", "Thay đổi 24 giờ"]) {
        put_right(c, &k.small, cx, y + 30, t, k.muted);
    }
    let step = (h - 42 - 34) / lines.len() as i32;
    for (i, (l, m)) in lines.iter().zip(&market::COINS).enumerate() {
        let top = y + 42 + i as i32 * step;
        let base = top + step / 2 + 7;
        c.fill(tx, top, right - tx, 1, k.btn);
        put(c, &k.text, tx, base, m.0, if codes.contains(&l.code) { k.fg } else { k.muted });
        if m.0 != m.1 {
            put(c, &k.small, tx + 74, base, m.1, k.muted);
        }
        let Some(r) = market::rate_of(&l.code) else {
            put_right(c, &k.text, cols[2], base, &l.price, k.muted);
            continue;
        };
        for (cx, v) in cols.into_iter().zip([r.lo, r.hi]).filter(|c| c.1 > 0.0) {
            put_right(c, &k.small, cx, base, &market::rate_full(v), k.muted);
        }
        put_right(c, &k.text, cols[2], base, &market::rate_full(r.sell), k.fg);
        change_right(c, &k.text, right, base, l, k.trend[l.trend as usize]);
    }
    put(c, &k.small, tx, y + h - 13, "Giá theo Binance, khi lỗi thì theo CoinGecko.", k.muted);
}
