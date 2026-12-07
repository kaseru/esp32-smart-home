//! Live view of one Dahua NVR channel, decoded with esp_h264 (Baseline only).
//!
//! Source (digest auth), in order of preference:
//! 1. `/cgi-bin/realmonitor.cgi?action=getStream&channel=N&subtype=S`: the encoder's own H.264
//!    in Dahua "DHAV" packets. Leaves the stream configuration alone.
//! 2. `/cgi-bin/mjpg/video.cgi?channel=N&subtype=S`: multipart parts that on this NVR carry H.264
//!    access units (with private FF FE segments spliced into the first start code). Asking for it
//!    makes the NVR rewrite the sub-stream to MJPG ("default Config.Save", reverted by the NVR
//!    every 30 min), so it is only used when the NVR doesn't serve (1).

use std::io::Read;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock};
use std::thread::Thread;
use std::time::{Duration, Instant};

use esp_idf_svc::sys::h264::*;

use crate::board::LCD_W;
use crate::config::{self, Config};
use crate::gfx::{rgb, BLACK};
use crate::http;
use crate::{lcd, net, tune, ui, web};

/// Rows 0..CAM_VIEW_H-1 of the screen belong to the video.
pub const CAM_VIEW_H: i32 = 180;

/// Multipart reassembly buffer (PSRAM).
const RX_CAP: usize = 512 * 1024;
const READ_CHUNK: usize = 8192;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum CamState {
    /// Not configured / waiting for Wi-Fi.
    Off = 0,
    Connecting = 1,
    Playing = 2,
    Error = 3,
}

static STATE: AtomicU8 = AtomicU8::new(CamState::Off as u8);
static MSG: Mutex<String> = Mutex::new(String::new());
static FPS: AtomicU32 = AtomicU32::new(0);
static RESTART: AtomicBool = AtomicBool::new(false);
/// realmonitor.cgi didn't work on this NVR: use mjpg/video.cgi until the next boot.
static USE_MJPG: AtomicBool = AtomicBool::new(false);
/// Why realmonitor.cgi was given up (shown in /api/status).
static DAV_WHY: Mutex<String> = Mutex::new(String::new());
/// Time between the last two key frames (IDR) of the stream, ms; 0 = not measured yet.
static KEY_INT_MS: AtomicU32 = AtomicU32::new(0);
/// The cam task, woken by `restart()` while the camera is hidden.
static TASK: OnceLock<Thread> = OnceLock::new();

pub fn state() -> CamState {
    match STATE.load(Ordering::Relaxed) {
        1 => CamState::Connecting,
        2 => CamState::Playing,
        3 => CamState::Error,
        _ => CamState::Off,
    }
}
/// Human readable status / error (Vietnamese).
pub fn message() -> String {
    let m = MSG.lock().unwrap();
    if m.is_empty() {
        "Chưa cấu hình đầu thu".into()
    } else {
        m.clone()
    }
}
pub fn fps() -> f32 {
    f32::from_bits(FPS.load(Ordering::Relaxed))
}
/// Seconds between key frames as sent by the NVR (0 = unknown): the picture rate of the
/// "Tiết kiệm" view mode.
pub fn key_interval() -> f32 {
    KEY_INT_MS.load(Ordering::Relaxed) as f32 / 1000.0
}
fn set_fps(v: f32) {
    FPS.store(v.to_bits(), Ordering::Relaxed);
}
/// Reconnect (e.g. after a config change).
pub fn restart() {
    RESTART.store(true, Ordering::Relaxed);
    if let Some(t) = TASK.get() {
        t.unpark();
    }
}
fn restarting() -> bool {
    RESTART.load(Ordering::Relaxed)
}

fn set_state(st: CamState, msg: String) {
    if st != state() || st == CamState::Error {
        log::info!("state {:?}: {msg}", st);
    }
    *MSG.lock().unwrap() = msg;
    STATE.store(st as u8, Ordering::Relaxed);
}

// ---------------------------------------------------------------- display

// BT.601 limited-range YUV -> RGB565 through lookup tables: the same integer maths as
// `(298*(y-16) + 409*(v-128) + 128) >> 8` etc., but the multiplies, the clamp to 0..255 and the
// RGB565 packing are precomputed. The tables are constants in flash (no internal RAM).

/// `(i - off) * mul + add` for every byte value.
const fn lin_tab(off: i32, mul: i32, add: i32) -> [i32; 256] {
    let mut t = [0i32; 256];
    let mut i = 0;
    while i < 256 {
        t[i] = (i as i32 - off) * mul + add;
        i += 1;
    }
    t
}

/// Index offset of the pack tables: the sums above, shifted by 8, stay within -277..=534.
const PACK_OFF: i32 = 320;
const PACK_LEN: usize = 1024;

/// Clamp `i - PACK_OFF` to 0..255 and place it in one RGB565 channel (0 = R, 1 = G, 2 = B).
const fn pack_tab(ch: u8) -> [u16; PACK_LEN] {
    let mut t = [0u16; PACK_LEN];
    let mut i = 0;
    while i < PACK_LEN {
        let v = i as i32 - PACK_OFF;
        let v = (if v < 0 { 0 } else if v > 255 { 255 } else { v }) as u8;
        t[i] = match ch {
            0 => rgb(v, 0, 0),
            1 => rgb(0, v, 0),
            _ => rgb(0, 0, v),
        };
        i += 1;
    }
    t
}

static Y_T: [i32; 256] = lin_tab(16, 298, 128);
static RV_T: [i32; 256] = lin_tab(128, 409, 0);
static GU_T: [i32; 256] = lin_tab(128, -100, 0);
static GV_T: [i32; 256] = lin_tab(128, -208, 0);
static BU_T: [i32; 256] = lin_tab(128, 516, 0);
static R_T: [u16; PACK_LEN] = pack_tab(0);
static G_T: [u16; PACK_LEN] = pack_tab(1);
static B_T: [u16; PACK_LEN] = pack_tab(2);

/// Pack-table index of a fixed-point channel value (masked so the bounds check disappears).
#[inline(always)]
fn pk(v: i32) -> usize {
    (((v >> 8) + PACK_OFF) as usize) & (PACK_LEN - 1)
}

/// Scale an I420 picture to fit LCD_W x CAM_VIEW_H (keeping aspect) and push it.
fn show_i420(buf: &[u8], sw: i32, sh: i32) {
    if web::ota_progress() >= 0 {
        return; // OTA screen owns the display
    }
    let (mut dw, mut dh) = (LCD_W, sh * LCD_W / sw);
    if dh > CAM_VIEW_H {
        dh = CAM_VIEW_H;
        dw = sw * CAM_VIEW_H / sh;
    }
    let (ox, oy) = ((LCD_W - dw) / 2, (CAM_VIEW_H - dh) / 2);
    let (swu, shu) = (sw as usize, sh as usize);
    let (y_pl, rest) = buf.split_at(swu * shu);
    let (u_pl, v_pl) = rest.split_at((swu / 2) * (shu / 2));
    let sx_step = ((sw as u32) << 16) / dw as u32;
    let sy_step = ((sh as u32) << 16) / dh as u32;

    let mut xs = [0u16; LCD_W as usize];
    for (x, v) in xs.iter_mut().enumerate().take(dw as usize) {
        *v = ((x as u32 * sx_step + sx_step / 2) >> 16) as u16;
    }

    lcd::with(|s| {
        let fb = s.fb();
        for y in 0..dh {
            let sy = ((y as u32 * sy_step + sy_step / 2) >> 16) as usize;
            let yr = &y_pl[sy * swu..];
            let ur = &u_pl[(sy >> 1) * (swu / 2)..];
            let vr = &v_pl[(sy >> 1) * (swu / 2)..];
            let row = ((oy + y) * LCD_W + ox) as usize;
            let dst = &mut fb[row..row + dw as usize];
            for (x, d) in dst.iter_mut().enumerate() {
                let sx = xs[x] as usize;
                let c = Y_T[yr[sx] as usize];
                let (u, v) = (ur[sx >> 1] as usize, vr[sx >> 1] as usize);
                // the byte swap in rgb() is bitwise, so the three channels can simply be OR-ed
                *d = R_T[pk(c + RV_T[v])] | G_T[pk(c + GU_T[u] + GV_T[v])] | B_T[pk(c + BU_T[u])];
            }
        }
        if dh < CAM_VIEW_H || dw < LCD_W {
            // letterbox bars (only needed when the stream is not 4:3)
            for y in 0..CAM_VIEW_H {
                for x in 0..LCD_W {
                    if y < oy || y >= oy + dh || x < ox || x >= ox + dw {
                        fb[(y * LCD_W + x) as usize] = BLACK;
                    }
                }
            }
        }
        ui::overlay(&mut s.canvas(), true);
        s.flush(0, 0, LCD_W, CAM_VIEW_H);
    });
}

// ---------------------------------------------------------------- H.264

struct Decoder {
    dec: esp_h264_dec_handle_t,
    have_sps: bool,
    frames: u32,
    fps_t0: Instant,
    fps_n: u32,
    /// Last time a frame was drawn (for the view-fps cap).
    last_show: Option<Instant>,
    /// Dropping non-key frames: eco view mode, or waiting for a key frame after leaving it.
    skip_p: bool,
    last_key: Option<Instant>,
}

impl Decoder {
    fn open() -> Option<Self> {
        let cfg = esp_h264_dec_cfg_sw_t { pic_type: esp_h264_raw_format_t_ESP_H264_RAW_FMT_I420 };
        let mut dec: esp_h264_dec_handle_t = core::ptr::null_mut();
        unsafe {
            if esp_h264_dec_sw_new(&cfg, &mut dec) != esp_h264_err_t_ESP_H264_ERR_OK {
                return None;
            }
            if esp_h264_dec_open(dec) != esp_h264_err_t_ESP_H264_ERR_OK {
                esp_h264_dec_del(dec);
                return None;
            }
        }
        Some(Decoder { dec, have_sps: false, frames: 0, fps_t0: Instant::now(), fps_n: 0, last_show: None, skip_p: false, last_key: None })
    }

    fn resolution(&self) -> (i32, i32) {
        let mut ph: esp_h264_dec_param_sw_handle_t = core::ptr::null_mut();
        let mut res = esp_h264_resolution_t { width: 0, height: 0 };
        unsafe {
            if esp_h264_dec_sw_get_param_hd(self.dec, &mut ph) == esp_h264_err_t_ESP_H264_ERR_OK {
                esp_h264_dec_get_resolution(ph, &mut res);
            }
        }
        (res.width as i32, res.height as i32)
    }

    /// Returns false on a fatal stream problem (message already set).
    fn feed(&mut self, au: &mut [u8]) -> bool {
        // Find the first NAL; wait for an SPS before feeding anything.
        if !self.have_sps {
            let len = au.len();
            for i in 0..len.saturating_sub(4) {
                if au[i] == 0 && au[i + 1] == 0 && au[i + 2] == 1 && au[i + 3] & 0x1f == 7 {
                    let profile = au[i + 4];
                    let cflags = if i + 5 < len { au[i + 5] } else { 0 };
                    // tinyH264 only does (constrained) Baseline: profile 66, or any profile
                    // flagged with constraint_set0/1 (= decodable by a Baseline decoder).
                    if profile != 66 && cflags & 0xC0 == 0 {
                        let p = match profile {
                            77 => "Main",
                            100 => "High",
                            _ => "?",
                        };
                        set_state(CamState::Error, format!("Luồng là H.264 {p}, cần đổi sang H.264B"));
                        return false;
                    }
                    self.have_sps = true;
                    break;
                }
            }
            if !self.have_sps {
                return true;
            }
        }

        // Eco view mode: only key frames (IDR) reach the decoder. A dropped P-frame breaks every
        // frame after it, so once dropping starts it continues until the next key frame, also
        // after the mode is switched back.
        match first_slice(au) {
            Some(5) => {
                let now = Instant::now();
                if let Some(t) = self.last_key.replace(now) {
                    KEY_INT_MS.store((now - t).as_millis() as u32, Ordering::Relaxed);
                }
                self.skip_p = tune::eco();
            }
            Some(_) => {
                if tune::eco() {
                    self.skip_p = true;
                }
                if self.skip_p {
                    return true;
                }
            }
            None => {} // parameter sets / SEI only: cheap, the decoder needs them
        }

        let mut inp = esp_h264_dec_in_frame_t {
            raw_data: esp_h264_pkt_t { buffer: au.as_mut_ptr(), len: au.len() as u32 },
            consume: 0,
            dts: 0,
            pts: 0,
        };
        while inp.raw_data.len > 0 {
            let mut out: esp_h264_dec_out_frame_t = unsafe { core::mem::zeroed() };
            let r = unsafe { esp_h264_dec_process(self.dec, &mut inp, &mut out) };
            if r != esp_h264_err_t_ESP_H264_ERR_OK {
                log::warn!("decode err {r}");
                self.have_sps = false; // resync on next IDR
                return true;
            }
            if inp.consume == 0 {
                break;
            }
            unsafe { inp.raw_data.buffer = inp.raw_data.buffer.add(inp.consume as usize) };
            inp.raw_data.len -= inp.consume;
            if out.out_size > 0 {
                let (w, h) = self.resolution();
                if w >= 16 && h >= 16 && out.out_size as i32 >= w * h * 3 / 2 {
                    // Every frame must be decoded (P-frames depend on it), but converting and
                    // pushing it to the panel can be skipped to save CPU / SPI time.
                    let cap = tune::view_fps();
                    let due = cap == 0
                        || self.frames == 0
                        || self.last_show.map_or(true, |t| t.elapsed() >= Duration::from_micros((1_000_000 / cap as u64).saturating_sub(5_000)));
                    if due {
                        let pic = unsafe { core::slice::from_raw_parts(out.outbuf, out.out_size as usize) };
                        show_i420(pic, w, h);
                        self.last_show = Some(Instant::now());
                    }
                    self.frames += 1;
                    self.fps_n += 1;
                    if self.frames == 1 {
                        set_state(CamState::Playing, format!("{w}x{h}"));
                        log::info!("first frame {w}x{h}");
                    }
                }
            }
        }
        let el = self.fps_t0.elapsed();
        if el >= Duration::from_secs(2) {
            set_fps(self.fps_n as f32 / el.as_secs_f32());
            self.fps_n = 0;
            self.fps_t0 = Instant::now();
        }
        true
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        unsafe {
            esp_h264_dec_close(self.dec);
            esp_h264_dec_del(self.dec);
        }
    }
}

/// NAL type of the first slice in an access unit: 5 = key frame (IDR), 1..=4 = other picture.
fn first_slice(au: &[u8]) -> Option<u8> {
    let mut i = 0;
    while i + 3 < au.len() {
        if au[i] == 0 && au[i + 1] == 0 && au[i + 2] == 1 {
            let t = au[i + 3] & 0x1f;
            if (1..=5).contains(&t) {
                return Some(t);
            }
            i += 4;
        } else {
            i += 1;
        }
    }
    None
}

/// Dahua puts "00 00" + N x (FF FE len16 payload) + "00 01 ..." — splice the private segments
/// out so the part becomes a normal Annex-B access unit. Returns the new length.
fn strip_private(b: &mut [u8]) -> usize {
    let len = b.len();
    if len < 6 || b[0] != 0 || b[1] != 0 || b[2] != 0xFF || b[3] != 0xFE {
        return len;
    }
    let mut p = 2;
    while p + 4 <= len && b[p] == 0xFF && b[p + 1] == 0xFE {
        p += 2 + (((b[p + 2] as usize) << 8) | b[p + 3] as usize);
    }
    if p > len {
        return 0;
    }
    b.copy_within(p..len, 2);
    len - (p - 2)
}

// ---------------------------------------------------------------- multipart

fn find(h: &[u8], n: &[u8]) -> Option<usize> {
    h.windows(n.len()).position(|w| w == n)
}

fn find_content_length(hdr: &[u8]) -> Option<usize> {
    const K: &[u8] = b"content-length:";
    (0..hdr.len().saturating_sub(K.len())).find_map(|i| {
        if !hdr[i..i + K.len()].eq_ignore_ascii_case(K) {
            return None;
        }
        let v = &hdr[i + K.len()..];
        let s: String = v
            .iter()
            .skip_while(|c| c.is_ascii_whitespace())
            .take_while(|c| c.is_ascii_digit())
            .map(|&c| c as char)
            .collect();
        Some(s.parse().unwrap_or(0))
    })
}

/// Which endpoint the stream comes from ("dav" or "mjpg"), for /api/status.
pub fn source() -> &'static str {
    if USE_MJPG.load(Ordering::Relaxed) {
        "mjpg"
    } else {
        "dav"
    }
}

/// Why the fallback source is in use ("" while on realmonitor.cgi).
pub fn source_why() -> String {
    DAV_WHY.lock().map(|w| w.clone()).unwrap_or_default()
}

fn give_up_dav(why: &str) {
    log::warn!("realmonitor.cgi: {why}; falling back to mjpg/video.cgi until reboot");
    if let Ok(mut w) = DAV_WHY.lock() {
        *w = why.chars().take(160).collect();
    }
    USE_MJPG.store(true, Ordering::Relaxed);
}

/// Returns true when the caller should reconnect right away (switched to the fallback source).
fn stream_once(d: &mut Decoder, rx: &mut [u8], cfg: &Config) -> bool {
    let port = if cfg.nvr_port != 0 { cfg.nvr_port } else { 80 };
    let mjpg = USE_MJPG.load(Ordering::Relaxed);
    let (ch, sub) = (cfg.nvr_channel, cfg.nvr_subtype);
    let path = if mjpg {
        format!("/cgi-bin/mjpg/video.cgi?channel={ch}&subtype={sub}")
    } else {
        format!("/cgi-bin/realmonitor.cgi?action=getStream&channel={ch}&subtype={sub}")
    };
    let cred = http::Credentials { user: &cfg.nvr_user, pass: &cfg.nvr_pass };
    let mut resp = match http::get(&cfg.nvr_host, port, &path, &cred, Duration::from_secs(6), false) {
        Ok(r) => r,
        Err(http::Error::Connect(e)) => {
            log::warn!("connect: {e}");
            set_state(CamState::Error, format!("Không kết nối được {}", cfg.nvr_host));
            return false;
        }
        Err(e) => {
            log::warn!("http: {e:?}");
            set_state(CamState::Error, format!("Không kết nối được {}", cfg.nvr_host));
            return false;
        }
    };
    match resp.status {
        200 => {}
        401 => {
            set_state(CamState::Error, "Sai tài khoản/mật khẩu đầu thu".into());
            return false;
        }
        // older firmware without realmonitor.cgi
        400 | 403 | 404 | 405 | 501 if !mjpg => {
            give_up_dav(&format!("HTTP {}", resp.status));
            return true;
        }
        s => {
            set_state(CamState::Error, format!("Đầu thu trả lỗi HTTP {s}"));
            return false;
        }
    }
    log::info!("{path}: content-type {:?}", resp.header("Content-Type"));

    set_state(CamState::Connecting, "Đang chờ khung hình…".into());
    if !mjpg {
        let ctype = resp.header("Content-Type").unwrap_or("-").to_string();
        return stream_dav(d, rx, &mut resp, &ctype);
    }
    let mut have = 0usize;
    while !restarting() {
        if have + READ_CHUNK > RX_CAP {
            log::warn!("rx overflow, resync");
            have = 0;
        }
        match resp.read(&mut rx[have..have + READ_CHUNK]) {
            Ok(0) => {
                set_state(CamState::Error, "Mất luồng (0)".into());
                return false;
            }
            Ok(n) => have += n,
            Err(e) => {
                log::warn!("read: {e}");
                set_state(CamState::Error, "Mất luồng (-1)".into());
                return false;
            }
        }
        // consume complete parts: headers ... \r\n\r\n <Content-Length bytes>
        let mut pos = 0;
        while let Some(hlen) = find(&rx[pos..have], b"\r\n\r\n") {
            let clen = find_content_length(&rx[pos..pos + hlen]);
            let body = pos + hlen + 4;
            let Some(clen) = clen else {
                pos = body; // e.g. the leading blank line
                continue;
            };
            if clen > RX_CAP / 2 {
                set_state(CamState::Error, format!("Khung hình quá lớn ({clen})"));
                return false;
            }
            if body + clen > have {
                break;
            }
            let l = strip_private(&mut rx[body..body + clen]);
            if l > 0 && !d.feed(&mut rx[body..body + l]) {
                return false;
            }
            pos = body + clen;
        }
        if pos > 0 {
            rx.copy_within(pos..have, 0);
            have -= pos;
        }
    }
    false
}

// ---------------------------------------------------------------- DHAV (realmonitor.cgi)
//
// Packet: "DHAV" type(1) subtype(1) channel(1) subnumber(1) number(u32 LE) length(u32 LE, whole
// packet) date(u32) timestamp(u16) ext_len(1) checksum(1) | ext_len bytes | payload |
// "dhav" length(u32 LE). Video types: 0xFD key frame, 0xFC / 0xFB other frames; payload is
// Annex-B H.264. Anything between packets (multipart headers on some firmware) is skipped.

const DHAV_HDR: usize = 24;
const DHAV_TRAILER: usize = 8;
/// No valid packet in this many bytes: the endpoint isn't sending DHAV.
const DHAV_PROBE: usize = 256 * 1024;

/// Feed every complete DHAV video packet in `buf`. Returns (bytes consumed, packets seen),
/// or None on a fatal decoder problem (message already set).
fn dav_packets(d: &mut Decoder, buf: &mut [u8]) -> Option<(usize, usize)> {
    let (mut pos, mut seen) = (0, 0);
    loop {
        let Some(off) = find(&buf[pos..], b"DHAV") else {
            // keep a possible partial magic at the end
            return Some((buf.len().saturating_sub(3).max(pos), seen));
        };
        let p = pos + off;
        if buf.len() - p < DHAV_HDR {
            return Some((p, seen));
        }
        let len = u32::from_le_bytes([buf[p + 12], buf[p + 13], buf[p + 14], buf[p + 15]]) as usize;
        let ext = buf[p + 22] as usize;
        if len < DHAV_HDR + ext + DHAV_TRAILER || len > RX_CAP / 2 {
            pos = p + 4; // "DHAV" inside payload bytes: resync
            continue;
        }
        if buf.len() - p < len {
            return Some((p, seen));
        }
        if &buf[p + len - DHAV_TRAILER..p + len - DHAV_TRAILER + 4] != b"dhav" {
            pos = p + 4;
            continue;
        }
        seen += 1;
        if matches!(buf[p + 4], 0xFB..=0xFD) {
            let (start, end) = (p + DHAV_HDR + ext, p + len - DHAV_TRAILER);
            let l = strip_private(&mut buf[start..end]);
            if l > 0 && !d.feed(&mut buf[start..start + l]) {
                return None;
            }
        }
        pos = p + len;
    }
}

fn stream_dav(d: &mut Decoder, rx: &mut [u8], resp: &mut http::Response, ctype: &str) -> bool {
    let (mut have, mut total, mut seen) = (0usize, 0usize, 0usize);
    let mut head = String::new(); // first bytes, hex, for the fallback reason
    while !restarting() {
        if have + READ_CHUNK > RX_CAP {
            log::warn!("rx overflow, resync");
            have = 0;
        }
        match resp.read(&mut rx[have..have + READ_CHUNK]) {
            Ok(0) => {
                set_state(CamState::Error, "Mất luồng (0)".into());
                return false;
            }
            Ok(n) => {
                if head.len() < 48 {
                    let take = (24 - head.len() / 2).min(n);
                    head.extend(rx[have..have + take].iter().map(|b| format!("{b:02x}")));
                }
                have += n;
                total += n;
            }
            Err(e) => {
                log::warn!("read: {e}");
                set_state(CamState::Error, "Mất luồng (-1)".into());
                return false;
            }
        }
        let Some((used, n)) = dav_packets(d, &mut rx[..have]) else { return false };
        seen += n;
        if seen == 0 && total > DHAV_PROBE {
            give_up_dav(&format!("no DHAV in 256 KB, type {ctype}, data {head}"));
            return true;
        }
        if used > 0 {
            rx.copy_within(used..have, 0);
            have -= used;
        }
    }
    false
}

fn sleep_ms(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

fn task() {
    let mut rx = vec![0u8; RX_CAP]; // > SPIRAM_MALLOC_ALWAYSINTERNAL -> PSRAM
    let mut backoff: u64 = 1000;
    let _ = TASK.set(std::thread::current());
    loop {
        RESTART.store(false, Ordering::Relaxed);
        let cfg = config::get();
        if cfg.show_cam == 0 {
            // Hidden from the web page: no stream, no decoder; sleep until restart() is called.
            set_state(CamState::Off, "Camera đang tắt".into());
            set_fps(0.0);
            while !restarting() {
                std::thread::park();
            }
            continue;
        }
        if cfg.nvr_host.is_empty() {
            set_state(CamState::Off, "Chưa cấu hình đầu thu".into());
            sleep_ms(1000);
            continue;
        }
        if net::sta_state() != net::StaState::Connected {
            set_state(CamState::Off, "Chờ Wi-Fi…".into());
            sleep_ms(500);
            continue;
        }
        set_state(CamState::Connecting, "Đang kết nối camera…".into());
        let Some(mut d) = Decoder::open() else {
            set_state(CamState::Error, "Không mở được bộ giải mã".into());
            sleep_ms(5000);
            continue;
        };
        let t0 = Instant::now();
        let again = stream_once(&mut d, &mut rx, &cfg);
        drop(d);
        set_fps(0.0);
        if restarting() || again {
            backoff = 1000;
            continue;
        }
        if matches!(state(), CamState::Playing | CamState::Connecting) {
            set_state(CamState::Error, "Mất kết nối, thử lại…".into());
        }
        // Back off on repeated failures, reset after a long successful session.
        if t0.elapsed() > Duration::from_secs(60) {
            backoff = 1000;
        }
        for _ in 0..backoff / 100 {
            if restarting() {
                break;
            }
            sleep_ms(100);
        }
        if backoff < 15000 {
            backoff *= 2;
        }
    }
}

pub fn start() {
    // Decoder is CPU heavy: core 1, below Wi-Fi/lwIP (which live on core 0).
    crate::spawn_psram(c"cam", 12 * 1024, 5, Some(1), task);
}
