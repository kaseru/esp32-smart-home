//! Camera picture -> framebuffer of the 7" panel with the ESP32-P4's picture scaler (PPA), instead of the CPU
//! (cam.rs `scale_i420`, ~49 ms per picture on the grid). The decoder puts out three planes (I420), the PPA
//! reads YUV420 with the colours between the pixels, so the CPU only interleaves the part of the picture that is
//! shown; scaling and colours are done in hardware (components/ppa_shim).

use std::sync::atomic::{AtomicU8, Ordering};

use esp_idf_svc::sys::*;

use crate::dsi;

extern "C" {
    // components/ppa_shim
    fn ppa_shim_open() -> esp_err_t;
    fn ppa_shim_draw(inp: *const u8, iw: u32, ih: u32, bx: u32, by: u32, bw: u32, bh: u32, fb: *mut u16, fw: u32, fh: u32, x: u32, y: u32, sx: u32, sy: u32) -> esp_err_t;
}

const NEW: u8 = 0;
const READY: u8 = 1;
const BROKEN: u8 = 2;
/// BROKEN = it refused a picture or did not answer: the CPU scales until the next start.
static STATE: AtomicU8 = AtomicU8::new(NEW);

/// "ppa" / "cpu", for /api/status.
pub fn label() -> &'static str {
    if STATE.load(Ordering::Relaxed) == READY { "ppa" } else { "cpu" }
}

/// Interleaved picture (PSRAM, whole cache lines). Kept for good: after a time-out the PPA may still read it.
struct Buf {
    p: *mut u8,
    len: usize,
}

impl Buf {
    /// At least `need` bytes. Only while no picture is on its way.
    fn grow(&mut self, need: usize) -> bool {
        if self.len < need {
            // SAFETY: allocated by the same allocator
            unsafe {
                heap_caps_free(self.p.cast());
                self.p = heap_caps_aligned_alloc(128, need, MALLOC_CAP_SPIRAM).cast();
            }
            self.len = if self.p.is_null() { 0 } else { need };
        }
        self.len >= need
    }
}

// the memory belongs to `BUF` alone
unsafe impl Send for Buf {}

/// What to take from the picture and how much to enlarge it (in 1/16, all the PPA can do).
#[derive(Debug, PartialEq)]
struct Fit {
    bx: usize,
    by: usize,
    bw: usize,
    bh: usize,
    scale: usize,
    /// Width on the screen: the area's, or up to a few pixels less.
    ow: usize,
}

/// Cover `lw` x `lh` with a `sw` x `sh` picture, aspect kept, centred, overflow cropped (like `scale_i420`).
fn fit(sw: usize, sh: usize, lw: usize, lh: usize) -> Option<Fit> {
    let scale = (lw * 16).div_ceil(sw).max((lh * 16).div_ceil(sh));
    let bw = (lw * 16 / scale).min(sw) & !1;
    let bh = (lh * 16 / scale).min(sh) & !1;
    if scale < 4 || scale > 16 * 16 || bw < 16 || bh < 16 {
        return None;
    }
    // columns in eights, so `pack` reads whole words
    let (bx, by) = ((sw - bw) / 2 & !7, (sh - bh) / 2 & !1);
    Some(Fit { bx, by, bw, bh, scale, ow: bw * scale / 16 })
}

/// One row: a colour byte before every two pixels.
fn pack_row(y: &[u8], c: &[u8], out: &mut [u8]) {
    let n = y.len() / 8;
    for ((o, y), c) in out.chunks_exact_mut(12).zip(y.chunks_exact(8)).zip(c.chunks_exact(4)) {
        // whole words: far fewer memory accesses than byte by byte
        // SAFETY: the chunks have these sizes; alignment does not matter to read_ / write_unaligned
        unsafe {
            let ya = (y.as_ptr() as *const u32).read_unaligned();
            let yb = (y.as_ptr().add(4) as *const u32).read_unaligned();
            let c = (c.as_ptr() as *const u32).read_unaligned();
            let o = o.as_mut_ptr() as *mut u32;
            o.write_unaligned((c & 0xFF) | (ya & 0xFFFF) << 8 | (c & 0xFF00) << 16);
            o.add(1).write_unaligned(ya >> 16 | (c & 0xFF_0000) | (yb & 0xFF) << 24);
            o.add(2).write_unaligned((yb >> 8 & 0xFF) | (c >> 24) << 8 | (yb >> 16) << 16);
        }
    }
    for ((o, y), c) in out[n * 12..].chunks_exact_mut(3).zip(y[n * 8..].chunks_exact(2)).zip(&c[n * 4..]) {
        o.copy_from_slice(&[*c, y[0], y[1]]);
    }
}

/// Draw the picture `buf` (I420, sw x sh) over the area (x, y, w, h) of `fb`, one of the panel's framebuffers,
/// with `bar` over it. The part under the bar is made aside and copied in whole: the panel shows `fb` itself, so the
/// bar would flicker if it were added there.
/// False = not done, the CPU has to. Only for the cam task, which holds the screen.
pub fn draw(buf: &[u8], sw: i32, sh: i32, fb: &mut [u16], (x, y, w, h): (i32, i32, i32, i32), bar: Option<&crate::cambar::Bar>) -> bool {
    static BUF: std::sync::Mutex<[Buf; 2]> = std::sync::Mutex::new([const { Buf { p: core::ptr::null_mut(), len: 0 } }; 2]);
    if STATE.load(Ordering::Relaxed) == BROKEN {
        return false;
    }
    let (fw, fh) = (dsi::W as usize, dsi::H as usize);
    if sw < 16 || sh < 16 || sw % 2 != 0 || sh % 2 != 0 || x < 0 || y < 0 || w <= 0 || h <= 0 || x + w > dsi::W || y + h > dsi::H {
        return false;
    }
    let (sw, sh, x, y, w, h) = (sw as usize, sh as usize, x as usize, y as usize, w as usize, h as usize);
    if fb.len() != fw * fh || buf.len() < sw * sh * 3 / 2 {
        return false;
    }
    let Some(f) = fit(sw, sh, w, h) else { return false };
    // the part under the bar: columns left..right and the first rows of the picture, in 16ths so that every edge
    // falls on a whole pixel of the screen
    let (left, right, rows) = match bar {
        None => (0, 0, 0),
        Some(_) => {
            let (hx, _, hw, hh) = crate::cambar::at((0, 0, w as i32, h as i32));
            let past = |px: i32| (px.max(0) as usize * 16).div_ceil(f.scale).next_multiple_of(16);
            (hx.max(0) as usize * 16 / f.scale & !15, past(hx + hw), past(hh))
        }
    };
    if bar.is_some() && (left < 16 || right + 16 > f.bw || rows + 16 > f.bh) {
        return false;
    }
    // where it lies in the area, and the size made aside (whole cache lines)
    let (lx, rx, top) = (left * f.scale / 16, right * f.scale / 16, rows * f.scale / 16);
    let pw = (rx - lx).next_multiple_of(64);
    let mut b = BUF.lock().unwrap_or_else(|e| e.into_inner());
    let need = (f.bw * f.bh * 3 / 2).next_multiple_of(128);
    if !b[0].grow(need) || !b[1].grow(pw * top * 2) {
        return false;
    }
    if STATE.load(Ordering::Relaxed) == NEW {
        let r = unsafe { ppa_shim_open() };
        STATE.store(if r == ESP_OK { READY } else { BROKEN }, Ordering::Relaxed);
        if r != ESP_OK {
            log::error!("ppa: did not start ({r}), the CPU scales the camera picture");
            return false;
        }
        log::info!("ppa: {sw}x{sh} -> {w}x{h}: {f:?}");
    }
    // SAFETY: `need` bytes were allocated
    let out = unsafe { core::slice::from_raw_parts_mut(b[0].p, f.bw * f.bh * 3 / 2) };
    let (y_pl, rest) = buf.split_at(sw * sh);
    let (u_pl, v_pl) = rest.split_at(sw / 2 * (sh / 2));
    for (r, out) in out.chunks_exact_mut(f.bw * 3 / 2).enumerate() {
        let sy = f.by + r;
        let c = if sy % 2 == 0 { u_pl } else { v_pl };
        pack_row(&y_pl[sy * sw + f.bx..][..f.bw], &c[sy / 2 * (sw / 2) + f.bx / 2..][..f.bw / 2], out);
    }
    // SAFETY: `pw * top` pixels were allocated
    let aside: &mut [u16] = if bar.is_some() { unsafe { core::slice::from_raw_parts_mut(b[1].p.cast(), pw * top) } } else { &mut [] };
    let screen = (fb.as_mut_ptr(), fw, fh);
    let pieces = [
        (left, 0, right - left, rows, (aside.as_mut_ptr(), pw, top), 0, 0),
        (0, 0, left, rows, screen, x, y),
        (right, 0, f.bw - right, rows, screen, x + rx, y),
        (0, rows, f.bw, f.bh - rows, screen, x, y + top),
    ];
    for (bx, by, bw, bh, (to, tw, th), x, y) in pieces {
        if bh == 0 {
            continue;
        }
        let r = unsafe {
            ppa_shim_draw(
                b[0].p, f.bw as u32, f.bh as u32, bx as u32, by as u32, bw as u32, bh as u32,
                to, tw as u32, th as u32, x as u32, y as u32, f.scale as u32, f.scale as u32,
            )
        };
        if r != ESP_OK {
            STATE.store(BROKEN, Ordering::Relaxed);
            log::error!("ppa: picture failed ({r}), the CPU scales from now on");
            return false;
        }
    }
    let oh = top + (f.bh - rows) * f.scale / 16;
    // sizes that are no multiple of 1/16 leave a few pixels at the right and at the bottom: repeat the edge
    for row in fb[y * fw..].chunks_mut(fw).take(oh) {
        let row = &mut row[x..x + w];
        let edge = row[f.ow - 1];
        row[f.ow..].fill(edge);
    }
    for r in y + oh..y + h {
        fb.copy_within((y + oh - 1) * fw + x..(y + oh - 1) * fw + x + w, r * fw + x);
    }
    if let Some(bar) = bar {
        let (hx, ..) = crate::cambar::at((0, 0, w as i32, h as i32));
        bar.mix(&mut crate::gfx::Canvas { px: &mut *aside, w: pw as i32, h: top as i32 }, hx - lx as i32, 0);
        for (from, to) in aside.chunks_exact(pw).zip(fb[y * fw..].chunks_mut(fw)) {
            to[x + lx..x + rx].copy_from_slice(&from[..rx - lx]);
        }
    }
    true
}
