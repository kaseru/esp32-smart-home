//! Pictures of the boot, restart and firmware update screens (sysui.rs decides when they are shown).
//!
//! Only drawing here, no hardware: every function paints on a `Part`, which is either the whole
//! screen or a small piece of it (the animated bits are composed off-screen, then copied, so
//! nothing flickers). Shapes are anti-aliased by distance; gradients are dithered to RGB565.

use crate::font::{Font, FONT_16, FONT_22, FONT_30, FONT_48, FONT_72, FONT_LOGO};
use crate::gfx::*;

type Rgb = [f32; 3];
const BLUE: Rgb = [56.0, 152.0, 255.0];
const BLUE_HI: Rgb = [128.0, 200.0, 255.0];
const OK: Rgb = [52.0, 199.0, 89.0];
const BAD: Rgb = [255.0, 69.0, 58.0];
const TRACK: Rgb = [38.0, 45.0, 58.0];
const LIGHT: Rgb = [255.0, 255.0, 255.0];
/// Light in the doorway of the house.
const LAMP: Rgb = [255.0, 206.0, 92.0];

/// x, y, w, h on the screen.
pub type Rect = (i32, i32, i32, i32);

/// A canvas whose top left corner is at (ox, oy) of the screen; all drawing uses screen coordinates.
pub struct Part<'a> {
    pub c: Canvas<'a>,
    pub ox: i32,
    pub oy: i32,
}

/// Positions and fonts for one screen size.
pub struct Geo {
    w: i32,
    h: i32,
    f: &'static Font,
    // boot
    tile: i32,
    tile_y: i32,
    word: &'static Font,
    word_y: i32,
    bar: (i32, i32, i32), // y, w, h
    step_y: i32,
    ver_y: i32,
    // update
    ring_y: i32, // centre
    ring_r: i32, // outer radius
    ring_t: i32, // thickness
    pct: &'static Font,
    pct_sign: &'static Font,
    title: &'static Font,
    title_y: i32,
    sub_y: i32,
    note_y: i32,
}

pub fn geo(w: i32, h: i32) -> Geo {
    if h >= 600 {
        Geo {
            w, h, f: &FONT_22,
            tile: 144, tile_y: 106, word: &FONT_LOGO, word_y: 270, bar: (386, 280, 6), step_y: 412, ver_y: 548,
            ring_y: 204, ring_r: 130, ring_t: 14, pct: &FONT_72, pct_sign: &FONT_30,
            title: &FONT_30, title_y: 370, sub_y: 418, note_y: 520,
        }
    } else if w >= 480 {
        Geo {
            w, h, f: &FONT_22,
            tile: 92, tile_y: 34, word: &FONT_30, word_y: 138, bar: (200, 176, 5), step_y: 216, ver_y: 280,
            ring_y: 96, ring_r: 72, ring_t: 9, pct: &FONT_48, pct_sign: &FONT_22,
            title: &FONT_30, title_y: 182, sub_y: 224, note_y: 276,
        }
    } else {
        Geo {
            w, h, f: &FONT_16,
            tile: 70, tile_y: 24, word: &FONT_30, word_y: 100, bar: (152, 116, 4), step_y: 166, ver_y: 208,
            ring_y: 70, ring_r: 54, ring_t: 7, pct: &FONT_30, pct_sign: &FONT_16,
            title: &FONT_22, title_y: 134, sub_y: 166, note_y: 206,
        }
    }
}

// ---------------------------------------------------------------- pixels

/// Ordered dither thresholds: turns the coarse RGB565 steps of a gradient into a fine grain.
const BAYER: [[u8; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];

fn unpack(fb: u16) -> Rgb {
    let v = fb_px(fb);
    [(v >> 11) as f32 * (255.0 / 31.0), ((v >> 5) & 63) as f32 * (255.0 / 63.0), (v & 31) as f32 * (255.0 / 31.0)]
}

fn pack(c: Rgb, x: i32, y: i32) -> u16 {
    let t = (BAYER[(y & 3) as usize][(x & 3) as usize] as f32 + 0.5) / 16.0;
    let q = |v: f32, max: f32| ((v * max / 255.0 + t) as u16).min(max as u16); // `as` clamps below at 0
    fb_px(q(c[0], 31.0) << 11 | q(c[1], 63.0) << 5 | q(c[2], 31.0))
}

fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

/// 0..1 with a soft end.
fn ease(t: f32) -> f32 {
    let k = 1.0 - t.clamp(0.0, 1.0);
    1.0 - k * k * k
}

/// Distance from (x, y) to the segment `s` = x0, y0, x1, y1.
fn seg_dist(x: f32, y: f32, s: &[f32; 4]) -> f32 {
    let (dx, dy) = (s[2] - s[0], s[3] - s[1]);
    let (px, py) = (x - s[0], y - s[1]);
    let t = ((px * dx + py * dy) / (dx * dx + dy * dy).max(1e-6)).clamp(0.0, 1.0);
    let (ex, ey) = (px - dx * t, py - dy * t);
    (ex * ex + ey * ey).sqrt()
}

impl Part<'_> {
    /// Blend `col` over the pixel at screen position (x, y).
    fn put(&mut self, x: i32, y: i32, col: Rgb, a: f32) {
        let (cx, cy) = (x - self.ox, y - self.oy);
        if a <= 0.004 || !(0..self.c.w).contains(&cx) || !(0..self.c.h).contains(&cy) {
            return;
        }
        let p = &mut self.c.px[(cy * self.c.w + cx) as usize];
        *p = pack(if a >= 1.0 { col } else { mix(unpack(*p), col, a) }, x, y);
    }

    fn text_center(&mut self, f: &Font, cx: i32, y: i32, s: &str, col: u16) {
        self.c.text_center(f, cx - self.ox, y - self.oy, s, col);
    }

    /// Background: a soft glow of `tint` behind (cx, cy), `r` wide, on the usual dark colour.
    fn background(&mut self, cx: i32, cy: i32, r: i32, tint: Rgb) {
        let base = unpack(BG);
        let (w, h) = (self.c.w, self.c.h);
        self.c.fill(0, 0, w, h, BG);
        let r2 = (r * r) as f32;
        for y in self.oy.max(cy - r)..(self.oy + h).min(cy + r) {
            for x in self.ox.max(cx - r)..(self.ox + w).min(cx + r) {
                let k = 1.0 - ((x - cx) * (x - cx) + (y - cy) * (y - cy)) as f32 / r2;
                if k > 0.0 {
                    self.put(x, y, mix(base, tint, 0.2 * k * k), 1.0);
                }
            }
        }
    }

    /// Rounded rectangle, colour `top` to `bottom`.
    fn slab(&mut self, r: [f32; 4], rad: f32, top: Rgb, bottom: Rgb, a: f32) {
        let [x, y, w, h] = r;
        let (cx, cy) = (x + w / 2.0, y + h / 2.0);
        for py in y.floor() as i32..(y + h).ceil() as i32 {
            let col = mix(top, bottom, ((py as f32 - y) / h).clamp(0.0, 1.0));
            for px in x.floor() as i32..(x + w).ceil() as i32 {
                let qx = (px as f32 + 0.5 - cx).abs() - (w / 2.0 - rad);
                let qy = (py as f32 + 0.5 - cy).abs() - (h / 2.0 - rad);
                let (ax, ay) = (qx.max(0.0), qy.max(0.0));
                let d = if ax > 0.0 && ay > 0.0 { (ax * ax + ay * ay).sqrt() } else { ax.max(ay) } - rad;
                self.put(px, py, col, (0.5 - d).clamp(0.0, 1.0) * a);
            }
        }
    }

    /// Round-ended strokes on a 24 x 24 grid (like the icons of the web page) centred on (cx, cy),
    /// `size` px big. `part` 0..1 = how much of the line is drawn yet.
    fn strokes(&mut self, cx: f32, cy: f32, size: f32, lines: &[[f32; 4]], width: f32, col: Rgb, part: f32) {
        let k = size / 24.0;
        let len = |s: &[f32; 4]| ((s[2] - s[0]).powi(2) + (s[3] - s[1]).powi(2)).sqrt();
        let mut left = lines.iter().map(len).sum::<f32>() * part.clamp(0.0, 1.0);
        let mut seg = [[0f32; 4]; 12];
        let mut n = 0;
        for s in lines.iter().take(seg.len()) {
            if left <= 0.0 {
                break;
            }
            let t = (left / len(s).max(1e-6)).min(1.0);
            left -= len(s);
            let at = |gx: f32, gy: f32| (cx + (gx - 12.0) * k, cy + (gy - 12.0) * k);
            let (x0, y0) = at(s[0], s[1]);
            let (x1, y1) = at(s[0] + (s[2] - s[0]) * t, s[1] + (s[3] - s[1]) * t);
            seg[n] = [x0, y0, x1, y1];
            n += 1;
        }
        let half = width * k / 2.0;
        let m = size / 2.0 + 1.0;
        for y in (cy - m) as i32..=(cy + m) as i32 {
            for x in (cx - m) as i32..=(cx + m) as i32 {
                let d = seg[..n].iter().fold(f32::MAX, |d, s| d.min(seg_dist(x as f32 + 0.5, y as f32 + 0.5, s)));
                self.put(x, y, col, (half - d + 0.5).clamp(0.0, 1.0));
            }
        }
    }
}

// ---------------------------------------------------------------- boot

/// The house of the web page (symbol i-home), drawn from the left of the door round to its right.
const HOUSE: [[f32; 4]; 9] = [
    [9.0, 21.0, 3.0, 21.0],
    [3.0, 21.0, 3.0, 10.5],
    [3.0, 10.5, 12.0, 3.0],
    [12.0, 3.0, 21.0, 10.5],
    [21.0, 10.5, 21.0, 21.0],
    [21.0, 21.0, 15.0, 21.0],
    [15.0, 21.0, 15.0, 15.0],
    [15.0, 15.0, 9.0, 15.0],
    [9.0, 15.0, 9.0, 21.0],
];

fn boot_bg(p: &mut Part, g: &Geo) {
    p.background(g.w / 2, g.tile_y + g.tile / 2, g.tile * 3 / 2, BLUE);
}

/// The parts of the boot screen that never change.
pub fn boot_base(p: &mut Part, g: &Geo) {
    boot_bg(p, g);
    p.text_center(g.word, g.w / 2, g.word_y, "Domus", WHITE);
    p.text_center(&FONT_16, g.w / 2, g.ver_y, concat!("Phiên bản ", env!("CARGO_PKG_VERSION")), MUTED);
}

pub fn tile_rect(g: &Geo) -> Rect {
    ((g.w - g.tile) / 2, g.tile_y, g.tile, g.tile)
}

/// App icon `ms` after it appeared: the tile grows in, the house draws itself, then the light in
/// the doorway goes on and breathes slowly.
pub fn boot_tile(p: &mut Part, g: &Geo, ms: u32) {
    boot_bg(p, g);
    let t = ms as f32;
    let grow = ease(t / 350.0);
    let size = g.tile as f32 * (0.8 + 0.2 * grow);
    let (cx, cy) = (g.w as f32 / 2.0, (g.tile_y * 2 + g.tile) as f32 / 2.0);
    p.slab([cx - size / 2.0, cy - size / 2.0, size, size], size * 0.24, [70.0, 166.0, 255.0], [0.0, 98.0, 204.0], grow);
    let icon = size * 0.62;
    let lamp = ease((t - 850.0) / 350.0);
    if lamp > 0.0 {
        let k = icon / 24.0;
        let breath = 0.85 + 0.15 * ((t - 1200.0).max(0.0) / 1000.0 * std::f32::consts::PI).cos();
        p.slab([cx - 3.0 * k, cy + 3.0 * k, 6.0 * k, 6.0 * k], 0.5, LAMP, LAMP, lamp * breath);
    }
    p.strokes(cx, cy, icon, &HOUSE, 2.0, LIGHT, ease((t - 150.0) / 800.0));
}

/// Progress bar with some room above and below.
pub fn bar_rect(g: &Geo) -> Rect {
    let (y, w, h) = g.bar;
    ((g.w - w) / 2 - 2, y - 2, w + 4, h + 4)
}

/// `done` 0..1; a light runs along the filled part.
pub fn boot_bar(p: &mut Part, g: &Geo, done: f32, ms: u32) {
    boot_bg(p, g);
    let (y, w, h) = g.bar;
    let (x, y, w, h) = (((g.w - w) / 2) as f32, y as f32, w as f32, h as f32);
    p.slab([x, y, w, h], h / 2.0, TRACK, TRACK, 1.0);
    let fw = (w * done.clamp(0.0, 1.0)).max(h);
    p.slab([x, y, fw, h], h / 2.0, BLUE, BLUE, 1.0);
    let at = x + (ms % 1300) as f32 / 1300.0 * (w + 60.0) - 30.0;
    for px in (x + h / 2.0) as i32..(x + fw - h / 2.0) as i32 {
        let k = 1.0 - (px as f32 - at).abs() / 30.0;
        for py in y as i32..(y + h) as i32 {
            p.put(px, py, BLUE_HI, k * 0.9);
        }
    }
}

pub fn step_rect(g: &Geo) -> Rect {
    (0, g.step_y, g.w, g.f.line_height as i32 + 2)
}

/// What is being started now.
pub fn boot_step(p: &mut Part, g: &Geo, text: &str) {
    boot_bg(p, g);
    p.text_center(g.f, g.w / 2, g.step_y, text, MUTED);
}

/// Restart asked for on the web page: the boot screen again, with the reason instead of the bar.
pub fn restart(p: &mut Part, g: &Geo) {
    boot_base(p, g);
    let (x, y, w, h) = tile_rect(g);
    // the tile paints its own background over the whole part, so give it only its square
    let mut px = vec![BG; (w * h) as usize];
    boot_tile(&mut Part { c: Canvas { px: &mut px, w, h }, ox: x, oy: y }, g, 1200);
    p.c.blit(x - p.ox, y - p.oy, w, h, &px);
    p.text_center(g.f, g.w / 2, g.bar.0, "Đang khởi động lại…", MUTED);
}

// ---------------------------------------------------------------- firmware update

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    /// Erasing the slot the new firmware goes into.
    Prepare = 1,
    Write,
    /// Everything is in flash, the image is being verified.
    Check,
    Done,
    Failed,
}

const ARROW_DOWN: [[f32; 4]; 6] = [
    [12.0, 3.0, 12.0, 15.0],
    [7.0, 10.0, 12.0, 15.0],
    [17.0, 10.0, 12.0, 15.0],
    [4.0, 16.0, 4.0, 20.0],
    [4.0, 20.0, 20.0, 20.0],
    [20.0, 20.0, 20.0, 16.0],
];
const TICK: [[f32; 4]; 2] = [[5.0, 12.5, 10.0, 17.5], [10.0, 17.5, 19.5, 7.0]];
const BANG: [[f32; 4]; 2] = [[12.0, 4.0, 12.0, 14.0], [12.0, 19.5, 12.0, 19.6]];

fn ota_bg(p: &mut Part, g: &Geo, ph: Phase) {
    let tint = match ph {
        Phase::Done => OK,
        Phase::Failed => BAD,
        _ => BLUE,
    };
    p.background(g.w / 2, g.ring_y, g.ring_r * 2, tint);
}

pub fn ota_base(p: &mut Part, g: &Geo, ph: Phase) {
    ota_bg(p, g, ph);
}

pub fn ring_rect(g: &Geo) -> Rect {
    let r = g.ring_r + 2;
    (g.w / 2 - r, g.ring_y - r, 2 * r, 2 * r)
}

/// The ring and what is inside. `done` 0..1, `ms` since this phase began.
pub fn ota_ring(p: &mut Part, g: &Geo, ph: Phase, done: f32, ms: u32) {
    ota_bg(p, g, ph);
    let (cx, cy) = (g.w as f32 / 2.0, g.ring_y as f32);
    let half = g.ring_t as f32 / 2.0;
    let mid = g.ring_r as f32 - half;
    let done = done.clamp(0.0, 1.0);
    let tau = std::f32::consts::TAU;
    // round ends of the filled part
    let (es, ec) = (done * tau).sin_cos();
    let (hx, hy) = (cx + mid * es, cy - mid * ec);
    let turn = (ms % 1400) as f32 / 1400.0; // head of the running light, 0..1 clockwise from the top
    let (rx, ry, rw, rh) = ring_rect(g);
    for y in ry..ry + rh {
        for x in rx..rx + rw {
            let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
            let r2 = dx * dx + dy * dy;
            if r2 < (mid - half - 1.0).powi(2) || r2 > (mid + half + 1.0).powi(2) {
                continue;
            }
            let band = (half - (r2.sqrt() - mid).abs() + 0.5).clamp(0.0, 1.0);
            let at = {
                let a = dx.atan2(-dy) / tau;
                if a < 0.0 { a + 1.0 } else { a }
            };
            // 1 at the head of the running light, fading over the `tail` behind it (and quickly before it)
            let behind = (turn - at).rem_euclid(1.0);
            let light = |tail: f32| (1.0 - behind / tail).max((behind - 0.96) / 0.04).max(0.0);
            match ph {
                Phase::Done => p.put(x, y, OK, band),
                Phase::Failed => p.put(x, y, BAD, band),
                Phase::Prepare => {
                    p.put(x, y, TRACK, band);
                    p.put(x, y, BLUE, band * light(0.35));
                }
                Phase::Write | Phase::Check => {
                    p.put(x, y, TRACK, band);
                    let cap = |ex: f32, ey: f32| {
                        let (ax, ay) = (x as f32 + 0.5 - ex, y as f32 + 0.5 - ey);
                        (half - (ax * ax + ay * ay).sqrt() + 0.5).clamp(0.0, 1.0)
                    };
                    let on = if at <= done { band } else { cap(hx, hy).max(cap(cx, cy - mid)) };
                    if on > 0.0 && done > 0.0 {
                        p.put(x, y, mix(BLUE, BLUE_HI, light(0.3) * 0.9), on);
                    }
                }
            }
        }
    }
    let icon = g.ring_r as f32 * 0.86;
    match ph {
        Phase::Prepare => p.strokes(cx, cy, icon, &ARROW_DOWN, 2.0, LIGHT, 1.0),
        Phase::Done => p.strokes(cx, cy, icon * 1.15, &TICK, 2.4, LIGHT, ease(ms as f32 / 450.0)),
        Phase::Failed => p.strokes(cx, cy, icon, &BANG, 2.8, LIGHT, 1.0),
        Phase::Write | Phase::Check => {
            // number and a smaller % on the same baseline, centred together
            let n = format!("{}", (done * 100.0 + 0.5) as i32);
            let gap = g.pct.line_height as i32 / 20;
            let (nw, sw) = (g.pct.text_width(&n), g.pct_sign.text_width("%"));
            let x = g.w / 2 - (nw + gap + sw) / 2 - p.ox;
            // the digits are ~0.7 em tall and stand on the baseline: centre those
            let em = g.pct.ascent as i32 * 10 / 11;
            let base = g.ring_y + em * 35 / 100;
            p.c.text(g.pct, x, base - g.pct.ascent as i32 - p.oy, &n, WHITE);
            p.c.text(g.pct_sign, x + nw + gap, base - g.pct_sign.ascent as i32 - p.oy, "%", MUTED);
        }
    }
}

/// The lines under the ring.
pub fn words_rect(g: &Geo) -> Rect {
    (0, g.title_y, g.w, g.h - g.title_y)
}

/// 3123456 -> "3,1"
fn mb(bytes: u32) -> String {
    let t = (bytes as u64 * 10 + 500_000) / 1_000_000;
    format!("{},{}", t / 10, t % 10)
}

pub fn ota_words(p: &mut Part, g: &Geo, ph: Phase, got: u32, total: u32) {
    ota_bg(p, g, ph);
    let (title, sub, note) = match ph {
        Phase::Prepare => ("Chuẩn bị cập nhật", "Đang dọn chỗ cho bản mới…".to_string(), "Đừng tắt nguồn"),
        Phase::Write => ("Đang nạp bản mới", format!("{} / {} MB", mb(got), mb(total)), "Đừng tắt nguồn"),
        Phase::Check => ("Đang kiểm tra", "Đã nhận đủ, đang soát lại…".to_string(), "Đừng tắt nguồn"),
        Phase::Done => ("Cập nhật xong", "Đang khởi động lại…".to_string(), ""),
        Phase::Failed => ("Cập nhật bị lỗi", "Máy vẫn chạy bản cũ".to_string(), "Hãy nạp lại trên trang web"),
    };
    p.text_center(g.title, g.w / 2, g.title_y, title, WHITE);
    p.text_center(g.f, g.w / 2, g.sub_y, &sub, MUTED);
    p.text_center(g.f, g.w / 2, g.note_y, note, if ph == Phase::Failed { MUTED } else { AMBER });
}
