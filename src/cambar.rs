//! The bar "‹ name ›" at the middle of the top edge of the live camera (7" grid): the camera on view, and the way to
//! the others. A tap on an arrow or a swipe goes to the next camera the panel can show (cam.rs finds out which).
//!
//! It has no ground: faint letters over the picture, mixed into every picture before that reaches the screen
//! (ppa.rs), so they do not flicker. The camera picked here is not saved: after a restart the panel shows the one of
//! its settings again.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU32, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use serde_json::{json, Value};

use crate::config::{self, Config};
use crate::font::FONT_22;
use crate::gfx::*;
use crate::{cam, grid};

const W: i32 = 264;
const H: i32 = 40;
/// Width of an arrow's part. A finger may also land this far below the bar.
const ARROW: i32 = 60;
const BELOW: i32 = 24;
/// How much of the letters' white covers the picture, and of the dark rim that keeps them readable on a bright one
/// (of 256).
const LIGHT: i32 = 190;
const SHADE: i32 = 120;

type Rect = (i32, i32, i32, i32);

#[derive(Default)]
struct Channel {
    name: String,
    /// The panel can show it.
    ok: bool,
}

/// The bar as it lies on the screen.
pub struct Bar {
    /// Pixels it touches: x, y, white and black to mix in.
    dots: Vec<(i16, i16, u8, u8)>,
    pub gen: u32,
    /// What it shows: name, there are other cameras.
    key: (String, bool),
}

static CHANNELS: Mutex<BTreeMap<u8, Channel>> = Mutex::new(BTreeMap::new());
static BAR: Mutex<Option<Arc<Bar>>> = Mutex::new(None);
/// Channel picked on the screen, 0 = the one of the settings.
static VIEW: AtomicU8 = AtomicU8::new(0);

fn channels() -> MutexGuard<'static, BTreeMap<u8, Channel>> {
    CHANNELS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Channel on the screen.
pub fn channel(c: &Config) -> u8 {
    match VIEW.load(Ordering::Relaxed) {
        0 => c.nvr_channel,
        v => v,
    }
}

/// Show `ch`, 0 = the camera of the settings.
pub fn set_view(ch: u8) {
    VIEW.store(ch, Ordering::Relaxed);
}

pub fn set_names(list: Vec<(u8, String)>) {
    let mut all = channels();
    for (ch, name) in list {
        all.entry(ch).or_default().name = name;
    }
}

pub fn set_ok(ch: u8, ok: bool) {
    let was = std::mem::replace(&mut channels().entry(ch).or_default().ok, ok);
    if was != ok {
        log::info!("camera {ch}: {}", if ok { "can be shown" } else { "cannot be shown" });
    }
}

/// The camera `dir` (+1 / -1) steps from the one on view, round and round; None = there is no other.
pub fn beside(dir: i32) -> Option<u8> {
    let now = channel(&config::get());
    let list: Vec<u8> = channels().iter().filter(|(ch, c)| c.ok || **ch == now).map(|(ch, _)| *ch).collect();
    let at = list.iter().position(|c| *c == now).unwrap_or(0) as i32;
    let next = *list.get((at + dir).rem_euclid(list.len().max(1) as i32) as usize)?;
    (next != now).then_some(next)
}

pub fn bar() -> Option<Arc<Bar>> {
    BAR.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Name of the camera on view.
pub fn name() -> String {
    let ch = channel(&config::get());
    channels().get(&ch).map(|c| c.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| format!("Kênh {ch}"))
}

/// Make the bar again if anything on it changed.
pub fn tick() {
    let key = (name(), beside(1).is_some());
    let mut cur = BAR.lock().unwrap_or_else(|e| e.into_inner());
    if cur.as_ref().is_some_and(|b| b.key == key) {
        return;
    }
    // white on black = how much each pixel is covered
    let mut px = vec![BLACK; (W * H) as usize];
    let c = &mut Canvas { px: &mut px, w: W, h: H };
    let text = grid::fit(&FONT_22, &key.0, W - 2 * ARROW);
    c.text_center(&FONT_22, W / 2, (H - FONT_22.line_height as i32) / 2, &text, WHITE);
    if key.1 {
        for (x, d) in [(ARROW / 2, -1.0), (W - ARROW / 2, 1.0)] {
            let (x, y) = (x as f32, H as f32 / 2.0);
            c.line(x - 4.0 * d, y - 8.0, x + 4.0 * d, y, 3.0, WHITE);
            c.line(x + 4.0 * d, y, x - 4.0 * d, y + 8.0, 3.0, WHITE);
        }
    }
    let cover = |x: i32, y: i32| if (0..W).contains(&x) && (0..H).contains(&y) { (fb_px(px[(y * W + x) as usize]) >> 5 & 63) as i32 } else { 0 };
    let mut dots = Vec::new();
    for (x, y) in (0..H).flat_map(|y| (0..W).map(move |x| (x, y))) {
        let rim = (-1..=1).flat_map(|dy| (-1..=1).map(move |dx| (dx, dy))).map(|(dx, dy)| cover(x + dx, y + dy)).max().unwrap_or(0);
        if rim > 0 {
            dots.push((x as i16, y as i16, (cover(x, y) * LIGHT / 63) as u8, (rim * SHADE / 63) as u8));
        }
    }
    static GEN: AtomicU32 = AtomicU32::new(1);
    *cur = Some(Arc::new(Bar { dots, gen: GEN.fetch_add(1, Ordering::Relaxed), key }));
    cam::redraw();
}

/// Where the bar lies on a camera picture at `r`.
pub fn at(r: Rect) -> Rect {
    (r.0 + (r.2 - W) / 2, r.1, W, H)
}

impl Bar {
    pub fn draw(&self, c: &mut Canvas, r: Rect) {
        let (x, y, ..) = at(r);
        self.mix(c, x, y);
    }

    /// Over what `c` shows, its corner at (x, y).
    pub fn mix(&self, c: &mut Canvas, x: i32, y: i32) {
        for (dx, dy, light, shade) in &self.dots {
            let (px, py) = (x + *dx as i32, y + *dy as i32);
            if grid::inside(px, py, (0, 0, c.w, c.h)) {
                let p = &mut c.px[(py * c.w + px) as usize];
                *p = mix(mix(*p, BLACK, *shade as i32), WHITE, *light as i32);
            }
        }
    }
}

/// Radius of the turning ring, half the side of the square it is drawn in.
const RING: i32 = 22;
const RING_BOX: i32 = 28;

/// The camera area at `r` until the picture of the camera picked comes: black, its name, the ring.
pub fn paint_loading(c: &mut Canvas, r: Rect, turn: f32) {
    let (x, y, w, h) = r;
    c.fill(x, y, w, h, BLACK);
    let text = grid::fit(&FONT_22, &format!("Đang tải {}…", name()), w - 40);
    c.text_center(&FONT_22, x + w / 2, y + h / 2 + 24, &text, WHITE);
    if let Some(b) = bar() {
        b.draw(c, r);
    }
    paint_ring(c, r, turn);
}

/// Only the ring of `paint_loading`, `turn` = its angle in turns. Returns the area changed.
pub fn paint_ring(c: &mut Canvas, r: Rect, turn: f32) -> Rect {
    const S: i32 = 2 * RING_BOX;
    // made off-screen: the panel shows the framebuffer itself
    let mut px = vec![BLACK; (S * S) as usize];
    let o = &mut Canvas { px: &mut px, w: S, h: S };
    let m = RING_BOX as f32;
    o.arc(m, m, RING as f32, 4.0, 0.0, 1.0, false, PANEL);
    o.arc(m, m, RING as f32, 4.0, turn.fract(), 0.25, true, WHITE);
    let (x, y) = (r.0 + r.2 / 2 - RING_BOX, r.1 + r.3 / 2 - 24 - RING_BOX);
    c.blit(x, y, S, S, &px);
    (x, y, S, S)
}

/// The arrow at (x, y) on a camera picture at `r`: -1, +1.
pub fn hit(r: Rect, x: i32, y: i32) -> Option<i32> {
    let (bx, by, w, h) = at(r);
    [(bx, -1), (bx + w - ARROW, 1)].into_iter().find(|(ax, _)| grid::inside(x, y, (*ax, by, ARROW, h + BELOW))).map(|(_, d)| d)
}

/// The cameras found, for /api/status.
pub fn status_json() -> Value {
    json!(channels().iter().map(|(ch, c)| json!({ "ch": ch, "name": c.name, "ok": c.ok })).collect::<Vec<_>>())
}
