//! Who pressed which widget from the web page (GET /api/history), kept in flash across reboots.
//!
//! Fixed size, so it never fills anything up: NSECT sectors of 4 KB that no partition uses
//! (after the flash log of flashlog.rs, below the end of the 16 MB chip), used as a ring. Each
//! sector starts with a 4-byte sequence number (erased = 0xFFFFFFFF), then PER_SECT records of
//! REC bytes. A record is only appended, and a sector is erased once per PER_SECT records, so
//! the flash hardly wears (100 000 erases per sector = tens of millions of presses).
//! Capacity: when the ring wraps the oldest sector is erased, so between (NSECT-1)*PER_SECT and
//! NSECT*PER_SECT of the newest records are kept (765..816). No RAM is held: reads go to flash.
//!
//! Record (REC = 80 bytes): unix time u32 LE (0 = clock not set yet), action u8, flags u8
//! (bit0 ok, bit1 through the tunnel), magic 0x5A 0xA5, user name (24 bytes, zero padded), widget
//! name (48 bytes, zero padded). Unwritten = 0xFF.
//!
//! Writing flash stalls the caches: append() is called from the web server task, whose stack is
//! in internal RAM.

use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use esp_idf_svc::sys::*;
use serde_json::{json, Value};

use crate::widgets::Act;

const BASE: u32 = 0xF2_0000;
const SECT: u32 = 4096;
const NSECT: u32 = 16;
const HDR: u32 = 4;
const REC: u32 = 80;
const PER_SECT: u32 = (SECT - HDR) / REC;
const USER_LEN: usize = crate::users::NAME_MAX;
const WIDGET_LEN: usize = 48;
const MAGIC: [u8; 2] = [0x5A, 0xA5];

/// Next free record: sector, slot in it, its sequence number. Also serialises flash access.
#[derive(Clone, Copy)]
struct Pos {
    sect: u32,
    slot: u32,
    seq: u32,
}
static POS: Mutex<Option<Pos>> = Mutex::new(None);

fn chip() -> *mut esp_flash_t {
    unsafe { core::ptr::addr_of!(esp_flash_default_chip).read() }
}

fn at(sect: u32, slot: u32) -> u32 {
    BASE + sect * SECT + HDR + slot * REC
}

fn read(addr: u32, buf: &mut [u8]) -> bool {
    unsafe { esp_flash_read(chip(), buf.as_mut_ptr() as *mut _, addr, buf.len() as u32) == ESP_OK }
}

fn write(addr: u32, buf: &[u8]) -> bool {
    unsafe { esp_flash_write(chip(), buf.as_ptr() as *const _, addr, buf.len() as u32) == ESP_OK }
}

fn start_sector(sect: u32, seq: u32) -> Pos {
    unsafe { esp_flash_erase_region(chip(), BASE + sect * SECT, SECT) };
    write(BASE + sect * SECT, &seq.to_le_bytes());
    Pos { sect, slot: 0, seq }
}

fn headers() -> Vec<Option<u32>> {
    (0..NSECT)
        .map(|s| {
            let mut h = [0u8; 4];
            read(BASE + s * SECT, &mut h);
            let v = u32::from_le_bytes(h);
            (v != u32::MAX).then_some(v)
        })
        .collect()
}

/// Records written in `sect` (they are contiguous from slot 0).
fn used(sect: u32) -> u32 {
    let mut r = [0u8; 8];
    (0..PER_SECT)
        .find(|&i| {
            read(at(sect, i), &mut r);
            r[6..8] != MAGIC
        })
        .unwrap_or(PER_SECT)
}

/// Sectors newest first.
fn order() -> Vec<u32> {
    let h = headers();
    let mut s: Vec<(u32, u32)> = h.iter().enumerate().filter_map(|(i, v)| v.map(|v| (v, i as u32))).collect();
    s.sort_unstable_by(|a, b| b.0.cmp(&a.0));
    s.into_iter().map(|(_, i)| i).collect()
}

fn pos(p: &mut Option<Pos>) -> Pos {
    if let Some(p) = *p {
        return p;
    }
    let found = match order().first() {
        Some(&sect) => {
            let seq = headers()[sect as usize].unwrap_or(0);
            Pos { sect, slot: used(sect), seq }
        }
        None => start_sector(0, 0),
    };
    *p = Some(found);
    found
}

fn act_code(a: Act) -> u8 {
    match a {
        Act::Open => 0,
        Act::Stop => 1,
        Act::Close => 2,
        Act::Toggle => 3,
        Act::On => 4,
        Act::Off => 5,
    }
}

fn act_text(c: u8) -> &'static str {
    ["Mở", "Dừng", "Đóng", "Đảo trạng thái", "Bật", "Tắt"].get(c as usize).copied().unwrap_or("?")
}

/// `s` cut to `n` bytes on a char boundary, zero padded.
fn field<const N: usize>(s: &str) -> [u8; N] {
    let mut end = s.len().min(N);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    let mut b = [0u8; N];
    b[..end].copy_from_slice(&s.as_bytes()[..end]);
    b
}

fn text(b: &[u8]) -> String {
    let n = b.iter().position(|&c| c == 0 || c == 0xFF).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..n]).into_owned()
}

/// One press from the web page: by `user` ("" = nobody signed in, the page is open) on `widget`.
pub fn append(user: &str, widget: &str, a: Act, ok: bool, remote: bool) {
    let t = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let t = if t < 1_700_000_000 { 0 } else { t as u32 };
    let mut r = [0u8; REC as usize];
    r[0..4].copy_from_slice(&t.to_le_bytes());
    r[4] = act_code(a);
    r[5] = ok as u8 | (remote as u8) << 1;
    r[6..8].copy_from_slice(&MAGIC);
    r[8..8 + USER_LEN].copy_from_slice(&field::<USER_LEN>(user));
    r[8 + USER_LEN..].copy_from_slice(&field::<WIDGET_LEN>(widget));
    let mut g = POS.lock().unwrap_or_else(|e| e.into_inner());
    let mut p = pos(&mut g);
    if p.slot >= PER_SECT {
        p = start_sector((p.sect + 1) % NSECT, p.seq.wrapping_add(1));
    }
    if !write(at(p.sect, p.slot), &r) {
        log::warn!("lịch sử widget: không ghi được flash");
    }
    p.slot += 1;
    *g = Some(p);
}

/// Newest first, at most `max`, only `user`'s when given: [{"t", "user", "widget", "act", "ok",
/// "remote"}] ("t" = unix time, 0 = the clock was not set). Also the capacity, for the page.
pub fn json(max: usize, user: Option<&str>) -> Value {
    let _g = POS.lock().unwrap_or_else(|e| e.into_inner());
    let mut out = Vec::new();
    let mut r = [0u8; REC as usize];
    'all: for sect in order() {
        for slot in (0..used(sect)).rev() {
            if !read(at(sect, slot), &mut r) {
                continue;
            }
            let who = text(&r[8..8 + USER_LEN]);
            if user.is_some_and(|u| !u.eq_ignore_ascii_case(&who)) {
                continue;
            }
            out.push(json!({
                "t": u32::from_le_bytes([r[0], r[1], r[2], r[3]]),
                "act": act_text(r[4]),
                "ok": r[5] & 1 != 0,
                "remote": r[5] & 2 != 0,
                "user": who,
                "widget": text(&r[8 + USER_LEN..]),
            }));
            if out.len() >= max {
                break 'all;
            }
        }
    }
    json!({ "items": out, "keep": (NSECT - 1) * PER_SECT })
}

/// Wipe the whole history.
pub fn clear() {
    let mut g = POS.lock().unwrap_or_else(|e| e.into_inner());
    for s in 0..NSECT {
        unsafe { esp_flash_erase_region(chip(), BASE + s * SECT, SECT) };
    }
    *g = Some(start_sector(0, 0));
}
