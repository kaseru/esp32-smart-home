//! Drawing primitives on the RGB565 framebuffer.

use crate::font::FontOf;

/// Plain RGB565 <-> framebuffer pixel (the same swap both ways). The SPI panels take the
/// framebuffer as-is over the wire, so it holds byte-swapped (big-endian) pixels there; the P4's
/// DSI framebuffer is read by the DPI DMA as little-endian, so pixels stay native.
#[inline(always)]
pub const fn fb_px(v: u16) -> u16 {
    if cfg!(esp32p4) {
        v
    } else {
        v.swap_bytes()
    }
}

/// RGB565 as stored in the framebuffer (see `fb_px`).
pub const fn rgb(r: u8, g: u8, b: u8) -> u16 {
    fb_px((((r as u16) & 0xF8) << 8) | (((g as u16) & 0xFC) << 3) | ((b as u16) >> 3))
}

pub const BLACK: u16 = rgb(0, 0, 0);
pub const WHITE: u16 = rgb(255, 255, 255);
pub const BG: u16 = rgb(14, 17, 22);
pub const PANEL: u16 = rgb(30, 35, 44);
pub const MUTED: u16 = rgb(140, 148, 160);
pub const ACCENT: u16 = rgb(56, 152, 255);
pub const GREEN: u16 = rgb(52, 199, 89);
pub const AMBER: u16 = rgb(255, 176, 32);
pub const RED: u16 = rgb(255, 69, 58);

/// Scales a picture (`sw` x `sh`, framebuffer pixels) to cover `w` x `h`, row by row: aspect kept,
/// overflow cropped, centred, nearest pixel. Same geometry as the live video (cam.rs `scale_i420`),
/// so a picture placed with one lines up with the other.
pub struct Cover {
    /// Source column of every column.
    xs: Vec<u16>,
    sw: usize,
    sh: usize,
    cy: usize,
    step_y: usize,
}

impl Cover {
    pub fn new(sw: i32, sh: i32, w: i32, h: i32) -> Cover {
        let [sw, sh, w, h] = [sw, sh, w, h].map(|v| v.clamp(1, 4096) as usize);
        let (dw, dh) = if sw * h >= w * sh { (sw * h / sh, h) } else { (w, sh * w / sw) };
        let (cx, step_x) = ((dw - w) / 2, (sw << 16) / dw);
        let xs = (0..w).map(|x| (((x + cx) * step_x + step_x / 2) >> 16).min(sw - 1) as u16).collect();
        Cover { xs, sw, sh, cy: (dh - h) / 2, step_y: (sh << 16) / dh }
    }

    /// Source row shown on row `y`.
    pub fn src_row(&self, y: usize) -> usize {
        (((y + self.cy) * self.step_y + self.step_y / 2) >> 16).min(self.sh - 1)
    }

    /// Draw source row `sy` of `src` into `dst`.
    pub fn row(&self, src: &[u16], sy: usize, dst: &mut [u16]) {
        let row = &src[sy * self.sw..][..self.sw];
        // SAFETY: every entry of xs is < sw (clamped in `new`) = row.len()
        let at = |x: u16| unsafe { *row.get_unchecked(x as usize) };
        // eight at a time: the loads overlap instead of waiting for each other
        let mut d = dst.chunks_exact_mut(8);
        let mut x = self.xs.chunks_exact(8);
        for (d, x) in (&mut d).zip(&mut x) {
            let v = [at(x[0]), at(x[1]), at(x[2]), at(x[3]), at(x[4]), at(x[5]), at(x[6]), at(x[7])];
            d.copy_from_slice(&v);
        }
        for (d, &x) in d.into_remainder().iter_mut().zip(x.remainder()) {
            *d = at(x);
        }
    }
}

/// A full-screen (w x h) RGB565 surface.
pub struct Canvas<'a> {
    pub px: &'a mut [u16],
    pub w: i32,
    pub h: i32,
}

#[inline]
fn blend(dst_fb: u16, src_fb: u16, a: i32 /* 0..15 */) -> u16 {
    let d = fb_px(dst_fb) as i32;
    let s = fb_px(src_fb) as i32;
    let (mut dr, mut dg, mut db) = (d >> 11, (d >> 5) & 63, d & 31);
    let (sr, sg, sb) = (s >> 11, (s >> 5) & 63, s & 31);
    dr += (sr - dr) * a / 15;
    dg += (sg - dg) * a / 15;
    db += (sb - db) * a / 15;
    fb_px(((dr << 11) | (dg << 5) | db) as u16)
}

/// `a` with `t`/256 of `b` in it.
pub fn mix(a: u16, b: u16, t: i32) -> u16 {
    blend256(a, b, t)
}

/// `blend` with `a` 0..=256, for the edge pixels of shapes.
#[inline]
fn blend256(dst_fb: u16, src_fb: u16, a: i32) -> u16 {
    let (d, s) = (fb_px(dst_fb) as i32, fb_px(src_fb) as i32);
    let mix = |d: i32, s: i32| d + (((s - d) * a + 128) >> 8);
    fb_px(((mix(d >> 11, s >> 11) << 11) | (mix((d >> 5) & 63, (s >> 5) & 63) << 5) | mix(d & 31, s & 31)) as u16)
}

impl Canvas<'_> {
    /// Blend one pixel, `a` 0..=256.
    #[inline]
    fn dot(&mut self, x: i32, y: i32, c: u16, a: i32) {
        if a > 0 && (0..self.w).contains(&x) && (0..self.h).contains(&y) {
            let d = &mut self.px[(y * self.w + x) as usize];
            *d = if a >= 256 { c } else { blend256(*d, c, a) };
        }
    }

    pub fn fill(&mut self, mut x: i32, mut y: i32, mut w: i32, mut h: i32, c: u16) {
        if x < 0 {
            w += x;
            x = 0;
        }
        if y < 0 {
            h += y;
            y = 0;
        }
        w = w.min(self.w - x);
        h = h.min(self.h - y);
        if w <= 0 || h <= 0 {
            return;
        }
        for j in y..y + h {
            let row = (j * self.w + x) as usize;
            self.px[row..row + w as usize].fill(c);
        }
    }

    /// Like `fill` but blended over what is there: `a` 0..=15 (15 = opaque).
    pub fn fill_a(&mut self, mut x: i32, mut y: i32, mut w: i32, mut h: i32, c: u16, a: i32) {
        if x < 0 {
            w += x;
            x = 0;
        }
        if y < 0 {
            h += y;
            y = 0;
        }
        w = w.min(self.w - x);
        h = h.min(self.h - y);
        if w <= 0 || h <= 0 {
            return;
        }
        for j in y..y + h {
            let row = (j * self.w + x) as usize;
            for d in &mut self.px[row..row + w as usize] {
                *d = blend(*d, c, a);
            }
        }
    }

    pub fn round_rect(&mut self, x: i32, y: i32, w: i32, h: i32, r: i32, c: u16) {
        self.round_rect_a(x, y, w, h, r, c, 15);
    }

    /// Rounded rectangle blended over the picture (`a` 0..=15). The corners are smoothed: every pixel
    /// there is blended by how much of it the circle covers.
    pub fn round_rect_a(&mut self, x: i32, y: i32, w: i32, h: i32, r: i32, c: u16, a: i32) {
        let r = r.min(w / 2).min(h / 2).max(0);
        let mut body = |x, y, w, h| if a >= 15 { self.fill(x, y, w, h, c) } else { self.fill_a(x, y, w, h, c, a) };
        body(x, y + r, w, h - 2 * r);
        body(x + r, y, w - 2 * r, r);
        body(x + r, y + h - r, w - 2 * r, r);
        let rf = r as f32;
        for j in 0..r {
            let dy = rf - j as f32 - 0.5;
            for i in 0..r {
                let dx = rf - i as f32 - 0.5;
                let k = cover(rf, dx * dx + dy * dy) * a.min(15) / 15;
                for (px, py) in [(x + i, y + j), (x + w - 1 - i, y + j), (x + i, y + h - 1 - j), (x + w - 1 - i, y + h - 1 - j)] {
                    self.dot(px, py, c, k);
                }
            }
        }
    }

    /// Rectangle with a radius of its own at every corner: top left, top right, bottom right, bottom left.
    pub fn round_rect4(&mut self, x: i32, y: i32, w: i32, h: i32, r: [i32; 4], c: u16) {
        let r = r.map(|r| r.min(w / 2).min(h / 2).max(0));
        let (top, bottom) = (r[0].max(r[1]), r[2].max(r[3]));
        self.fill(x, y + top, w, h - top - bottom, c);
        self.fill(x + r[0], y, w - r[0] - r[1], top, c);
        self.fill(x + r[3], y + h - bottom, w - r[2] - r[3], bottom, c);
        // beside a corner that is lower than the other one of its edge
        self.fill(x, y + r[0], r[0], top - r[0], c);
        self.fill(x + w - r[1], y + r[1], r[1], top - r[1], c);
        self.fill(x, y + h - bottom, r[3], bottom - r[3], c);
        self.fill(x + w - r[2], y + h - bottom, r[2], bottom - r[2], c);
        for (k, r) in r.into_iter().enumerate() {
            let rf = r as f32;
            for j in 0..r {
                let dy = rf - j as f32 - 0.5;
                for i in 0..r {
                    let dx = rf - i as f32 - 0.5;
                    let px = if k == 0 || k == 3 { x + i } else { x + w - 1 - i };
                    let py = if k < 2 { y + j } else { y + h - 1 - j };
                    self.dot(px, py, c, cover(rf, dx * dx + dy * dy));
                }
            }
        }
    }

    // The shapes below take positions as in SVG: (0, 0) is the corner of the first pixel, not its middle.

    /// Part of a ring `w` wide around (cx, cy), `r` = the middle of the line, clockwise from the angle
    /// `from` (0 = up) over `sweep`, both in turns; a sweep of 1 = the whole ring. `round`: its ends.
    #[allow(clippy::too_many_arguments)]
    pub fn arc(&mut self, cx: f32, cy: f32, r: f32, w: f32, from: f32, sweep: f32, round: bool, c: u16) {
        if sweep <= 0.0 {
            return;
        }
        let whole = sweep >= 0.9999;
        let dir = |t: f32| {
            let (s, c) = (t * core::f32::consts::TAU).sin_cos();
            (s, -c)
        };
        let (a, b) = (dir(from), dir(from + sweep));
        let (ro, ri) = (r + w / 2.0, (r - w / 2.0).max(0.0));
        for y in (cy - ro - 1.0) as i32..=(cy + ro + 1.0) as i32 {
            let dy = y as f32 + 0.5 - cy;
            let half = |r: f32| if r > dy.abs() { (r * r - dy * dy).sqrt() } else { -1.0 };
            let (out, hole) = (half(ro + 1.0), half(ri - 1.0));
            if out < 0.0 {
                continue;
            }
            // the two parts of the row that cross the ring, or one where it has no hole
            let spans = if hole > 0.0 { [(-out, -hole), (hole, out)] } else { [(-out, out), (1.0, 0.0)] };
            for (x0, x1) in spans {
                for x in (cx + x0).floor() as i32..=(cx + x1).floor() as i32 {
                    if x1 < x0 {
                        break;
                    }
                    let dx = x as f32 + 0.5 - cx;
                    let d = (dx * dx + dy * dy).sqrt();
                    let mut k = (ro - d + 0.5).clamp(0.0, 1.0) * (d - ri + 0.5).clamp(0.0, 1.0);
                    if !whole && k > 0.0 {
                        // how far past its start, and before its end
                        let past = (a.0 * dy - a.1 * dx + 0.5).clamp(0.0, 1.0);
                        let before = (b.1 * dx - b.0 * dy + 0.5).clamp(0.0, 1.0);
                        k *= if sweep <= 0.5 { past.min(before) } else { past.max(before) };
                    }
                    self.dot(x, y, c, (k * 256.0) as i32);
                }
            }
        }
        if round && !whole {
            for (x, y) in [a, b] {
                self.line(cx + x * r, cy + y * r, cx + x * r, cy + y * r, w, c);
            }
        }
    }

    /// Line `w` wide with round ends; both ends the same = a dot.
    pub fn line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, w: f32, c: u16) {
        let (dx, dy) = (x1 - x0, y1 - y0);
        let len2 = dx * dx + dy * dy;
        let m = w / 2.0 + 1.0;
        for y in (y0.min(y1) - m).floor() as i32..=(y0.max(y1) + m) as i32 {
            for x in (x0.min(x1) - m).floor() as i32..=(x0.max(x1) + m) as i32 {
                let (px, py) = (x as f32 + 0.5 - x0, y as f32 + 0.5 - y0);
                let t = if len2 > 0.0 { ((px * dx + py * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
                let (ex, ey) = (px - t * dx, py - t * dy);
                let k = (w / 2.0 + 0.5 - (ex * ex + ey * ey).sqrt()).clamp(0.0, 1.0);
                self.dot(x, y, c, (k * 256.0) as i32);
            }
        }
    }

    /// Outline of a rounded rectangle, `t` wide inwards, clockwise from the middle of its top edge as far
    /// as `part` (0..=1) of the way round; `dash` = (drawn, left out) px, (0, 0) = no gaps.
    #[allow(clippy::too_many_arguments)]
    pub fn frame(&mut self, x: i32, y: i32, w: i32, h: i32, r: i32, t: i32, dash: (i32, i32), part: f32, c: u16) {
        let r = r.min(w / 2).min(h / 2);
        let bend = (r as f32 - t as f32 / 2.0) * core::f32::consts::FRAC_PI_2;
        let (a, b) = (w - 2 * r, h - 2 * r);
        let end = part * (2 * (a + b)) as f32 + part * 4.0 * bend;
        let drawn = |s: f32| s <= end && (dash.1 == 0 || (s as i32) % (dash.0 + dash.1) < dash.0);
        let mut s = 0.0;
        // edge: first pixel, direction along it, direction inwards, length
        let half = a / 2;
        let edges = [
            (x + r + half, y, 1, 0, 0, 1, a - half),
            (x + w - 1, y + r, 0, 1, -1, 0, b),
            (x + w - 1 - r, y + h - 1, -1, 0, 0, -1, a),
            (x, y + h - 1 - r, 0, -1, 1, 0, b),
            (x + r, y, 1, 0, 0, 1, half),
        ];
        for (k, (ex, ey, dx, dy, ix, iy, len)) in edges.into_iter().enumerate() {
            for i in 0..len {
                if drawn(s + i as f32) {
                    for j in 0..t {
                        self.dot(ex + i * dx + j * ix, ey + i * dy + j * iy, c, 256);
                    }
                }
            }
            s += len as f32;
            if k == 4 {
                break;
            }
            // the corner at the end of this edge
            let rf = r as f32;
            for j in 0..r {
                for i in 0..r {
                    // from the middle of the corner's circle: along the edge, and outwards
                    let (u, v) = (i as f32 + 0.5, j as f32 + 0.5);
                    let d2 = u * u + v * v;
                    let cov = cover(rf, d2) - cover(rf - t as f32, d2);
                    if cov <= 0 || !drawn(s + u.atan2(v) / core::f32::consts::FRAC_PI_2 * bend) {
                        continue;
                    }
                    let (px, py) = match k {
                        0 => (x + w - r + i, y + r - 1 - j),
                        1 => (x + w - r + j, y + h - r + i),
                        2 => (x + r - 1 - i, y + h - r + j),
                        _ => (x + r - 1 - j, y + r - 1 - i),
                    };
                    self.dot(px, py, c, cov);
                }
            }
            s += bend;
        }
    }

    /// `y` is the top of the text line. Returns the advance width.
    pub fn text(&mut self, f: &FontOf, x: i32, y: i32, s: &str, c: u16) -> i32 {
        let x0 = x;
        let mut x = x;
        for ch in s.chars() {
            let Some(g) = f.glyph(ch) else { continue };
            let bm = &f.bitmap[g.off as usize..];
            let (gx, gy) = (x + g.x0 as i32, y + g.y0 as i32);
            let gw = g.w as usize;
            for j in 0..g.h as usize {
                let py = gy + j as i32;
                if !(0..self.h).contains(&py) {
                    continue;
                }
                for i in 0..gw {
                    let idx = j * gw + i;
                    let b = bm[idx >> 1];
                    let a = if idx & 1 == 1 { b & 15 } else { b >> 4 } as i32;
                    if a == 0 {
                        continue;
                    }
                    let px = gx + i as i32;
                    if !(0..self.w).contains(&px) {
                        continue;
                    }
                    let d = &mut self.px[(py * self.w + px) as usize];
                    *d = if a == 15 { c } else { blend(*d, c, a) };
                }
            }
            x += g.adv as i32;
        }
        x - x0
    }

    pub fn text_center(&mut self, f: &FontOf, cx: i32, y: i32, s: &str, c: u16) {
        self.text(f, cx - f.text_width(s) / 2, y, s, c);
    }

    /// Filled circle of radius `r` around the pixel (cx, cy), smooth edge.
    pub fn disc(&mut self, cx: i32, cy: i32, r: i32, c: u16) {
        self.round_rect(cx - r, cy - r, 2 * r + 1, 2 * r + 1, r, c);
    }

    /// Copy a `w` x `h` RGB565 picture to (x, y).
    pub fn blit(&mut self, x: i32, y: i32, w: i32, h: i32, px: &[u16]) {
        if px.len() < (w * h).max(0) as usize {
            return;
        }
        for j in 0..h {
            let py = y + j;
            if !(0..self.h).contains(&py) {
                continue;
            }
            let (x0, x1) = (x.max(0), (x + w).min(self.w));
            if x1 <= x0 {
                return;
            }
            let src = (j * w + (x0 - x)) as usize;
            let dst = (py * self.w + x0) as usize;
            let n = (x1 - x0) as usize;
            self.px[dst..dst + n].copy_from_slice(&px[src..src + n]);
        }
    }

    pub fn triangle_up(&mut self, cx: i32, cy: i32, s: i32, c: u16) {
        for j in 0..s {
            self.slope_row(cx, cy - s / 2 + j, j, c);
        }
    }

    pub fn triangle_down(&mut self, cx: i32, cy: i32, s: i32, c: u16) {
        for j in 0..s {
            self.slope_row(cx, cy - s / 2 + j, s - 1 - j, c);
        }
    }

    /// Row of a triangle with 45° sides: `half` pixels each way, the ones on the slope half covered.
    fn slope_row(&mut self, cx: i32, y: i32, half: i32, c: u16) {
        self.fill(cx - half, y, 2 * half + 1, 1, c);
        self.dot(cx - half - 1, y, c, 128);
        self.dot(cx + half + 1, y, c, 128);
    }

    /// Triangle pointing left (`dir` -1) or right (1), `s` px long.
    pub fn triangle_side(&mut self, cx: i32, cy: i32, s: i32, dir: i32, c: u16) {
        for i in 0..s {
            let x = cx + dir * (s / 2 - i);
            self.fill(x, cy - i, 1, 2 * i + 1, c);
            self.dot(x, cy - i - 1, c, 128);
            self.dot(x, cy + i + 1, c, 128);
        }
    }

    /// Rounded "pill" label; `x < 0` centres it horizontally. Height = `pill_h(f)`.
    pub fn pill(&mut self, f: &FontOf, x: i32, y: i32, txt: &str, bg: u16, fg: u16) {
        let h = pill_h(f);
        let pad = h / 3;
        let w = f.text_width(txt) + 2 * pad;
        let x = if x < 0 { (self.w - w) / 2 } else { x };
        self.round_rect(x, y, w, h, h / 2, bg);
        self.text(f, x + pad, y + pill_ty(f), txt, fg);
    }
}

/// How much of a pixel a circle of radius `r` covers (0..=256), `d2` = squared distance of the
/// pixel's middle from the centre.
#[inline]
fn cover(r: f32, d2: f32) -> i32 {
    if d2 <= (r - 0.5) * (r - 0.5) && r > 0.5 {
        return 256;
    }
    ((r - d2.sqrt() + 0.5).clamp(0.0, 1.0) * 256.0) as i32
}

/// Height of a pill label in font `f` (24 px for the 16 px font).
pub fn pill_h(f: &FontOf) -> i32 {
    f.line_height as i32 + 3
}

/// Top of the text line inside a pill (3 px for the 16 px font).
pub fn pill_ty(f: &FontOf) -> i32 {
    (pill_h(f) - f.ascent as i32) / 2 - 1
}
