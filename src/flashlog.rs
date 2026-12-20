//! Debug log kept in flash, so it survives a reset or a power cut (the RAM log of weblog.rs
//! does not). Read with GET /api/log, wiped with POST /api/log/clear once the debugging is done.
//!
//! It lives in flash no partition uses (the partitions end at 0xC20000 of 16 MB; OTA cannot
//! change the partition table): NSECT sectors of 4 KB used as a ring. Each sector starts with a
//! 4-byte sequence number (erased = 0xFFFFFFFF); lines follow as text ending in '\n', and the
//! first 0xFF byte marks the end. Lines are only appended, a sector is erased once per 4 KB of
//! log, so the flash hardly wears.
//!
//! Writing flash stalls the caches, which a task with its stack in PSRAM must not do: the
//! logger only queues lines (any task may log), and the "flog" thread, with an internal-RAM
//! stack, writes them every FLUSH_EVERY.

use std::sync::Mutex;
use std::time::Duration;

use esp_idf_svc::sys::*;

const BASE: u32 = 0xF0_0000;
const SECT: u32 = 4096;
const NSECT: u32 = 16;
const HDR: u32 = 4;
/// Lines waiting for the writer; beyond this they are dropped (and counted).
const PENDING_MAX: usize = 8 * 1024;
const FLUSH_EVERY: Duration = Duration::from_secs(2);

struct Pending {
    buf: Vec<u8>,
    dropped: u32,
}
static PENDING: Mutex<Pending> = Mutex::new(Pending { buf: Vec::new(), dropped: 0 });

/// Write position: sector, offset in it, its sequence number.
#[derive(Clone, Copy)]
struct Pos {
    sect: u32,
    off: u32,
    seq: u32,
}
/// Also serialises every flash access of this module.
static POS: Mutex<Option<Pos>> = Mutex::new(None);

fn chip() -> *mut esp_flash_t {
    unsafe { core::ptr::addr_of!(esp_flash_default_chip).read() }
}

fn addr(sect: u32, off: u32) -> u32 {
    BASE + sect * SECT + off
}

fn read(at: u32, buf: &mut [u8]) -> bool {
    unsafe { esp_flash_read(chip(), buf.as_mut_ptr() as *mut _, at, buf.len() as u32) == ESP_OK }
}

fn write(at: u32, buf: &[u8]) -> bool {
    unsafe { esp_flash_write(chip(), buf.as_ptr() as *const _, at, buf.len() as u32) == ESP_OK }
}

/// Erase `sect` and stamp it with `seq`.
fn start_sector(sect: u32, seq: u32) -> Pos {
    unsafe { esp_flash_erase_region(chip(), addr(sect, 0), SECT) };
    write(addr(sect, 0), &seq.to_le_bytes());
    Pos { sect, off: HDR, seq }
}

/// Sequence number of every sector (None = empty).
fn headers() -> Vec<Option<u32>> {
    (0..NSECT)
        .map(|s| {
            let mut h = [0u8; 4];
            read(addr(s, 0), &mut h);
            let v = u32::from_le_bytes(h);
            (v != u32::MAX).then_some(v)
        })
        .collect()
}

/// Bytes used in `sect` (after the header).
fn used(sect: u32) -> Vec<u8> {
    let mut b = vec![0u8; (SECT - HDR) as usize];
    if !read(addr(sect, HDR), &mut b) {
        return Vec::new();
    }
    let n = b.iter().position(|&c| c == 0xFF).unwrap_or(b.len());
    b.truncate(n);
    b
}

/// Find where the last boot stopped writing.
fn scan() -> Pos {
    let hs = headers();
    match hs.iter().enumerate().filter_map(|(i, h)| h.map(|s| (s, i as u32))).max() {
        None => start_sector(0, 1),
        Some((seq, sect)) => Pos { sect, off: HDR + used(sect).len() as u32, seq },
    }
}

fn append(pos: &mut Pos, mut data: &[u8]) {
    while !data.is_empty() {
        if pos.off >= SECT {
            *pos = start_sector((pos.sect + 1) % NSECT, pos.seq.wrapping_add(1));
        }
        let n = data.len().min((SECT - pos.off) as usize);
        write(addr(pos.sect, pos.off), &data[..n]);
        pos.off += n as u32;
        data = &data[n..];
    }
}

/// Queue one log line for the flash (called by the logger, from any task).
pub fn push(line: &str) {
    let mut p = PENDING.lock().unwrap_or_else(|e| e.into_inner());
    if p.buf.len() + line.len() + 1 > PENDING_MAX {
        p.dropped += 1;
        return;
    }
    // 0xFF would read as the end of the log
    p.buf.extend(line.bytes().map(|c| if c == 0xFF { b'?' } else { c }));
    p.buf.push(b'\n');
}

fn flush() {
    let (buf, dropped) = {
        let mut p = PENDING.lock().unwrap_or_else(|e| e.into_inner());
        (std::mem::take(&mut p.buf), std::mem::take(&mut p.dropped))
    };
    if buf.is_empty() && dropped == 0 {
        return;
    }
    let mut g = POS.lock().unwrap_or_else(|e| e.into_inner());
    let pos = g.get_or_insert_with(scan);
    if dropped > 0 {
        append(pos, format!("(bỏ {dropped} dòng: ghi không kịp)\n").as_bytes());
    }
    append(pos, &buf);
}

/// Start the writer thread (internal-RAM stack: it writes flash).
pub fn start() {
    crate::spawn(c"flog", 3072, 1, None, || loop {
        std::thread::sleep(FLUSH_EVERY);
        flush();
    });
}

/// The whole log, oldest first (also what is still waiting to be written).
pub fn text() -> String {
    let mut out = Vec::new();
    {
        let _g = POS.lock().unwrap_or_else(|e| e.into_inner());
        let mut order: Vec<(u32, u32)> =
            headers().iter().enumerate().filter_map(|(i, h)| h.map(|s| (s, i as u32))).collect();
        order.sort_unstable();
        for (_, sect) in order {
            out.extend(used(sect));
        }
    }
    out.extend_from_slice(&PENDING.lock().unwrap_or_else(|e| e.into_inner()).buf);
    String::from_utf8_lossy(&out).into_owned()
}

/// Erase the whole log.
pub fn clear() {
    let mut g = POS.lock().unwrap_or_else(|e| e.into_inner());
    unsafe { esp_flash_erase_region(chip(), BASE, SECT * NSECT) };
    *g = Some(start_sector(0, 1));
    PENDING.lock().unwrap_or_else(|e| e.into_inner()).buf.clear();
}
