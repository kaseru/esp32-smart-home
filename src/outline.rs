//! Fonts and icons as outlines (packs of tools/genstyle.py), drawn to 4 bit bitmaps in the size asked
//! for. A pack serves every size, so a style may use as many as it likes.

use crate::font::{FontOf, Glyph};

/// Lengths in a pack: 1/1024 of the font size.
const EM: f32 = 1024.0;

#[derive(Clone, Copy)]
struct Point {
    x: i16,
    y: i16,
    on: bool,
}

struct Shape {
    cp: u16,
    adv: i16,
    /// Its contours: first in `Outlines::parts`, how many, how many more of the faded layer.
    first: usize,
    main: usize,
    faded: usize,
}

/// A pack, unpacked.
pub struct Outlines {
    ascent: u16,
    descent: u16,
    points: Vec<Point>,
    /// First point of every contour, and the end.
    starts: Vec<usize>,
    shapes: Vec<Shape>,
    /// Contour, and where its first point is.
    parts: Vec<(usize, i32, i32)>,
}

/// Bitmaps of a font or of icons in one size.
pub struct Table {
    glyphs: Vec<Glyph>,
    bitmap: Vec<u8>,
    line_height: u8,
    ascent: u8,
}

impl Table {
    pub fn font(&self) -> FontOf<'_> {
        FontOf { glyphs: &self.glyphs, bitmap: &self.bitmap, line_height: self.line_height, ascent: self.ascent }
    }

    pub fn bytes(&self) -> usize {
        self.bitmap.len() + self.glyphs.len() * size_of::<Glyph>()
    }
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn byte(&mut self) -> Option<u8> {
        let (b, rest) = self.0.split_first()?;
        self.0 = rest;
        Some(*b)
    }

    fn u16(&mut self) -> Option<u16> {
        Some(self.byte()? as u16 | (self.byte()? as u16) << 8)
    }

    fn num(&mut self) -> Option<i32> {
        let mut v = 0;
        for shift in [0, 7, 14] {
            let b = self.byte()? as i32;
            v |= (b & 127) << shift;
            if b < 128 {
                return Some(v);
            }
        }
        None
    }

    fn signed(&mut self) -> Option<i32> {
        self.num().map(|v| if v & 1 == 0 { v / 2 } else { -(v / 2) - 1 })
    }
}

impl Outlines {
    pub fn unpack(pack: &[u8]) -> Option<Outlines> {
        let mut raw = vec![0; u32::from_le_bytes(pack.get(..4)?.try_into().ok()?) as usize];
        if !crate::inflate::inflate(&pack[4..], &mut raw) {
            return None;
        }
        let mut r = Reader(&raw);
        let (contours, shapes, ascent, descent) = (r.u16()?, r.u16()?, r.u16()?, r.u16()?);
        let mut starts = vec![0];
        for _ in 0..contours {
            starts.push(starts.last()? + r.num()? as usize);
        }
        let mut points = vec![Point { x: 0, y: 0, on: false }; *starts.last()?];
        for w in starts.windows(2) {
            for p in points[w[0]..w[1]].chunks_mut(8) {
                let bits = r.byte()?;
                p.iter_mut().enumerate().for_each(|(k, p)| p.on = bits >> k & 1 == 1);
            }
        }
        for axis in 0..2 {
            for w in starts.windows(2) {
                let mut at = 0;
                for p in points[w[0]..w[1]].iter_mut().skip(1) {
                    at += r.signed()?;
                    *if axis == 0 { &mut p.x } else { &mut p.y } = at as i16;
                }
            }
        }
        let mut o = Outlines { ascent, descent, points, starts, shapes: Vec::with_capacity(shapes as usize), parts: Vec::new() };
        for _ in 0..shapes {
            let (cp, adv, main, faded) = (r.u16()?, r.u16()? as i16, r.byte()? as usize, r.byte()? as usize);
            o.shapes.push(Shape { cp, adv, first: o.parts.len(), main, faded });
            for _ in 0..main + faded {
                let c = r.num()? as usize;
                if c >= contours as usize {
                    return None;
                }
                o.parts.push((c, r.signed()?, r.signed()?));
            }
        }
        r.0.is_empty().then_some(o)
    }

    /// Bitmaps of the characters `want`ed at `px` pixels, `spacing` px more between letters; the faded
    /// layer with `fade` 0..=1 of the strength.
    #[inline(never)]
    pub fn table(&self, px: f32, spacing: f32, fade: f32, want: impl Fn(u16) -> bool) -> Table {
        let k = px / EM;
        let ascent = (self.ascent as f32 * k).ceil() as i32;
        let mut t = Table { glyphs: Vec::new(), bitmap: Vec::new(), line_height: (ascent + (self.descent as f32 * k).ceil() as i32) as u8, ascent: ascent as u8 };
        let mut ink = Ink::default();
        for s in self.shapes.iter().filter(|s| want(s.cp)) {
            let faded = if fade > 0.0 { s.faded } else { 0 };
            let parts = &self.parts[s.first..][..s.main + faded];
            let (mut lo, mut hi) = ((f32::MAX, f32::MAX), (f32::MIN, f32::MIN));
            for (x, y) in parts.iter().flat_map(|p| self.contour(p, k)).map(|p| (p.0, p.1)) {
                lo = (lo.0.min(x), lo.1.min(y));
                hi = (hi.0.max(x), hi.1.max(y));
            }
            let adv = (s.adv as f32 * k + spacing).round() as u8;
            if parts.is_empty() {
                t.glyphs.push(Glyph { cp: s.cp, w: 0, h: 0, x0: 0, y0: 0, adv, off: 0 });
                continue;
            }
            let (x0, y0) = (lo.0.floor(), lo.1.floor());
            let (w, h) = ((hi.0.ceil() - x0) as usize, (hi.1.ceil() - y0) as usize);
            ink.start(w, h);
            for p in &parts[s.main..] {
                ink.contour(self.contour(p, k), x0, y0);
            }
            ink.fade(fade);
            for p in &parts[..s.main] {
                ink.contour(self.contour(p, k), x0, y0);
            }
            let off = t.bitmap.len() as u32;
            ink.pack(&mut t.bitmap);
            t.glyphs.push(Glyph { cp: s.cp, w: w as u8, h: h as u8, x0: x0 as i8, y0: (y0 as i32 + ascent) as i8, adv, off });
        }
        t
    }

    /// Points of a part in px.
    fn contour(&self, &(c, x, y): &(usize, i32, i32), k: f32) -> impl Iterator<Item = (f32, f32, bool)> + Clone + '_ {
        self.points[self.starts[c]..self.starts[c + 1]].iter().map(move |p| ((p.x as i32 + x) as f32 * k, (p.y as i32 + y) as f32 * k, p.on))
    }
}

/// How much of every pixel the shape covers. A line adds what it changes from its pixel on to the right,
/// so the sum along a row is the coverage: exact areas, no sampling.
#[derive(Default)]
struct Ink {
    w: usize,
    h: usize,
    /// Rows of w + 2.
    sums: Vec<f32>,
    /// The faded layer below, done.
    under: Vec<f32>,
}

impl Ink {
    fn start(&mut self, w: usize, h: usize) {
        (self.w, self.h) = (w, h);
        self.sums.clear();
        self.sums.resize((w + 2) * h, 0.0);
        self.under.clear();
        self.under.resize(w * h, 0.0);
    }

    /// The coverage of row `y`.
    fn row(sums: &[f32], w: usize, y: usize) -> impl Iterator<Item = f32> + '_ {
        let mut sum = 0.0;
        sums[y * (w + 2)..][..w].iter().map(move |d| {
            sum += d;
            sum.abs().min(1.0)
        })
    }

    /// What was drawn so far becomes the faded layer.
    fn fade(&mut self, k: f32) {
        if k <= 0.0 {
            return;
        }
        for y in 0..self.h {
            for (u, v) in self.under[y * self.w..].iter_mut().zip(Self::row(&self.sums, self.w, y)) {
                *u = v * k;
            }
        }
        self.sums.fill(0.0);
    }

    /// Two pixels a byte, the first in the high half.
    fn pack(&self, out: &mut Vec<u8>) {
        let mut half = None;
        for y in 0..self.h {
            for (u, v) in self.under[y * self.w..].iter().zip(Self::row(&self.sums, self.w, y)) {
                let n = ((((v + (1.0 - v) * u) * 255.0) as u32 + 8) >> 4).min(15) as u8;
                half = match half {
                    None => Some(n << 4),
                    Some(a) => {
                        out.push(a | n);
                        None
                    }
                };
            }
        }
        out.extend(half);
    }

    /// Lines and quadratic curves through `pts`; between two points off the curve lies one on it.
    fn contour(&mut self, pts: impl Iterator<Item = (f32, f32, bool)> + Clone, x0: f32, y0: f32) {
        let pts = pts.map(|(x, y, on)| (x - x0, y - y0, on));
        let mid = |a: (f32, f32), b: (f32, f32)| ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
        let (Some(first), Some(last)) = (pts.clone().next(), pts.clone().last()) else { return };
        let start = match (first.2, last.2) {
            (true, _) => (first.0, first.1),
            (_, true) => (last.0, last.1),
            _ => mid((first.0, first.1), (last.0, last.1)),
        };
        let (mut at, mut ctrl) = (start, None);
        for (x, y, on) in pts.chain([(start.0, start.1, true)]) {
            let p = (x, y);
            match (ctrl, on) {
                (None, true) => {
                    self.line(at, p);
                    at = p;
                }
                (None, false) => ctrl = Some(p),
                (Some(c), true) => {
                    self.curve(at, c, p);
                    (at, ctrl) = (p, None);
                }
                (Some(c), false) => {
                    let m = mid(c, p);
                    self.curve(at, c, m);
                    (at, ctrl) = (m, Some(p));
                }
            }
        }
    }

    fn curve(&mut self, a: (f32, f32), c: (f32, f32), b: (f32, f32)) {
        // steps so that no line is more than about 1/20 px off the curve
        let bend = (a.0 - 2.0 * c.0 + b.0).hypot(a.1 - 2.0 * c.1 + b.1);
        let n = (bend * 5.0).sqrt() as i32 / 2 + 1;
        let mut at = a;
        for i in 1..=n {
            let t = i as f32 / n as f32;
            let u = 1.0 - t;
            let p = (u * u * a.0 + 2.0 * u * t * c.0 + t * t * b.0, u * u * a.1 + 2.0 * u * t * c.1 + t * t * b.1);
            self.line(at, p);
            at = p;
        }
    }

    fn line(&mut self, a: (f32, f32), b: (f32, f32)) {
        if a.1 == b.1 {
            return;
        }
        let (dir, a, b) = if a.1 < b.1 { (1.0, a, b) } else { (-1.0, b, a) };
        let slope = (b.0 - a.0) / (b.1 - a.1);
        let mut x = a.0;
        for y in a.1.max(0.0) as usize..(b.1.ceil().max(0.0) as usize).min(self.h) {
            let dy = b.1.min((y + 1) as f32) - a.1.max(y as f32);
            let next = x + slope * dy;
            let d = dir * dy;
            let (l, r) = if x < next { (x, next) } else { (next, x) };
            let (l, r) = (l.clamp(0.0, self.w as f32), r.clamp(0.0, self.w as f32));
            let row = &mut self.sums[y * (self.w + 2)..][..self.w + 2];
            let (i, j) = (l as usize, r.ceil() as usize);
            if j <= i + 1 {
                // within one pixel
                let m = (l + r) / 2.0 - i as f32;
                row[i] += d * (1.0 - m);
                row[i + 1] += d * m;
            } else {
                // `done` = the area left of the line in the pixels so far
                let s = d / (r - l);
                let mut done = 0.0;
                for (k, v) in row.iter_mut().enumerate().take(j).skip(i) {
                    // the line reaches from `p` to `q` in this pixel
                    let (p, q) = (l.max(k as f32) - k as f32, r.min((k + 1) as f32) - k as f32);
                    let before = (k > i) as u8 as f32 * s * (k as f32 - l);
                    let area = before + s * ((q - p) * (1.0 - q) + (q - p) * (q - p) / 2.0);
                    *v += area - done;
                    done = area;
                }
                row[j] += d - done;
            }
            x = next;
        }
    }
}
