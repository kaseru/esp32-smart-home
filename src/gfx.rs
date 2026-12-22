//! Drawing primitives on the RGB565 framebuffer.

use crate::font::Font;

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

impl Canvas<'_> {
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

    /// Rounded rectangle blended over the picture (`a` 0..=15).
    pub fn round_rect_a(&mut self, x: i32, y: i32, w: i32, h: i32, r: i32, c: u16, a: i32) {
        for j in 0..h {
            let dy = if j < r {
                r - j
            } else if j >= h - r {
                j - (h - r - 1)
            } else {
                0
            };
            let mut inset = 0;
            if dy != 0 {
                while inset < r && (r - inset) * (r - inset) + dy * dy > r * r {
                    inset += 1;
                }
            }
            if a >= 15 {
                self.fill(x + inset, y + j, w - 2 * inset, 1, c);
            } else {
                self.fill_a(x + inset, y + j, w - 2 * inset, 1, c, a);
            }
        }
    }

    /// `y` is the top of the text line. Returns the advance width.
    pub fn text(&mut self, f: &Font, x: i32, y: i32, s: &str, c: u16) -> i32 {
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

    pub fn text_center(&mut self, f: &Font, cx: i32, y: i32, s: &str, c: u16) {
        self.text(f, cx - f.text_width(s) / 2, y, s, c);
    }

    /// Filled circle of radius `r` centred on (cx, cy).
    pub fn disc(&mut self, cx: i32, cy: i32, r: i32, c: u16) {
        for dy in -r..=r {
            let mut dx = 0;
            while (dx + 1) * (dx + 1) + dy * dy <= r * r {
                dx += 1;
            }
            self.fill(cx - dx, cy + dy, 2 * dx + 1, 1, c);
        }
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
            self.fill(cx - j, cy - s / 2 + j, 2 * j + 1, 1, c);
        }
    }

    pub fn triangle_down(&mut self, cx: i32, cy: i32, s: i32, c: u16) {
        for j in 0..s {
            self.fill(cx - (s - 1 - j), cy - s / 2 + j, 2 * (s - 1 - j) + 1, 1, c);
        }
    }

    /// Rounded "pill" label; `x < 0` centres it horizontally. Height = `pill_h(f)`.
    pub fn pill(&mut self, f: &Font, x: i32, y: i32, txt: &str, bg: u16, fg: u16) {
        let h = pill_h(f);
        let pad = h / 3;
        let w = f.text_width(txt) + 2 * pad;
        let x = if x < 0 { (self.w - w) / 2 } else { x };
        self.round_rect(x, y, w, h, h / 2, bg);
        self.text(f, x + pad, y + pill_ty(f), txt, fg);
    }
}

/// Height of a pill label in font `f` (24 px for the 16 px font).
pub fn pill_h(f: &Font) -> i32 {
    f.line_height as i32 + 3
}

/// Top of the text line inside a pill (3 px for the 16 px font).
pub fn pill_ty(f: &Font) -> i32 {
    (pill_h(f) - f.ascent as i32) / 2 - 1
}
