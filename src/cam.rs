//! Live view of one Dahua NVR channel, decoded with esp_h264 (Baseline only).
//!
//! Source (digest auth), in order of preference:
//! 1. RTSP tunnelled through HTTP on the web port (`/cam/realmonitor?channel=N&subtype=S`, see
//!    `rtsp.rs`): the encoder's own H.264 over RTP. Leaves the stream configuration alone.
//! 2. `/cgi-bin/mjpg/video.cgi?channel=N&subtype=S`: multipart parts that on this NVR carry H.264
//!    access units (with private FF FE segments spliced into the first start code). Asking for it
//!    makes the NVR rewrite the sub-stream to MJPG ("default Config.Save", reverted by the NVR
//!    every 30 min), so it is only used when (1) doesn't work.

use std::io::Read;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock};
use std::thread::Thread;
use std::time::{Duration, Instant};

use esp_idf_svc::sys::h264::*;

use crate::board::MAX_W;
use crate::config::{self, Config};
use crate::{http, rtsp};
use crate::{lcd, net, tune, ui};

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
/// RTSP didn't work on this NVR: use mjpg/video.cgi until the next boot.
static USE_MJPG: AtomicBool = AtomicBool::new(false);
/// Why RTSP was given up (shown in /api/status).
static FALLBACK_WHY: Mutex<String> = Mutex::new(String::new());
/// RTSP attempts in a row that timed out / dropped before showing a picture.
static RTSP_FAILS: AtomicU8 = AtomicU8::new(0);
/// Read buffer of the RTSP tunnel (front of the rx buffer; must hold a 64 KB packet).
const RTSP_RB: usize = 80 * 1024;
/// Time between the last two key frames (IDR) of the stream, ms; 0 = not measured yet.
static KEY_INT_MS: AtomicU32 = AtomicU32::new(0);
/// Average time per decoded picture inside esp_h264_dec_process / per shown picture in
/// show_i420, µs, over the last fps window (the CPU cost of the camera, independent of fps).
static DEC_US: AtomicU32 = AtomicU32::new(0);
static SHOW_US: AtomicU32 = AtomicU32::new(0);
/// The cam task, woken by `restart()` while the camera is hidden.
static TASK: OnceLock<Thread> = OnceLock::new();
/// Time of the last decoded picture, ms since boot (wrapping).
static LAST_FRAME_MS: AtomicU32 = AtomicU32::new(0);
/// Decoded pictures stopped this long while connected: reconnect (key frames come every few
/// seconds even in the "Tiết kiệm" view mode).
const STALL_MS: u32 = 20_000;

/// What the cam task is doing right now, so a hang can be located from /api/status and the
/// flash log (like lcd::STAGE for the screen).
static STEP: AtomicU8 = AtomicU8::new(0);
static STEP_SINCE: AtomicU32 = AtomicU32::new(0);
const STEPS: [&str; 10] = [
    "nghỉ / chờ thử lại",
    "chờ gói RTSP từ đầu thu",
    "ráp gói RTP thành khung",
    "giải mã H.264 (esp_h264_dec_process)",
    "đổi màu và vẽ ra màn hình",
    "chuyển ảnh cho trang web",
    "giải mã ảnh của kênh khác",
    "chờ quyền dùng bộ giải mã",
    "mở kết nối RTSP",
    "mở bộ giải mã",
];
fn step(s: u8) {
    if STEP.swap(s, Ordering::Relaxed) != s {
        STEP_SINCE.store(now_ms(), Ordering::Relaxed);
    }
}
/// (what the cam task is doing, for how many ms).
pub fn step_info() -> (&'static str, u32) {
    let s = STEPS.get(STEP.load(Ordering::Relaxed) as usize).copied().unwrap_or("?");
    (s, now_ms().wrapping_sub(STEP_SINCE.load(Ordering::Relaxed)))
}

static LAST_KICK_MS: AtomicU32 = AtomicU32::new(0);
static KICKS: AtomicU32 = AtomicU32::new(0);

extern "C" {
    fn __real_xTaskGenericNotify(
        t: esp_idf_svc::sys::TaskHandle_t,
        index: esp_idf_svc::sys::UBaseType_t,
        value: u32,
        action: esp_idf_svc::sys::eNotifyAction,
        prev: *mut u32,
    ) -> esp_idf_svc::sys::BaseType_t;
}

/// Linked in place of xTaskGenericNotify (`--wrap`, see build.rs); every other caller passes
/// straight through. libtinyh264 1.5.1 sends h264FilterTask "-1 = new picture" with
/// eSetValueWithoutOverwrite and then waits forever for the answer, ignoring a failed send (a
/// value from an earlier picture still pending). Here a failed send of exactly that is repeated
/// with overwrite, so the start signal always arrives and the decoder never sleeps forever.
/// Not logged: it happens ~1.5 times a minute on a normal stream and costs nothing (v0.7.42).
#[no_mangle]
pub unsafe extern "C" fn __wrap_xTaskGenericNotify(
    t: esp_idf_svc::sys::TaskHandle_t,
    index: esp_idf_svc::sys::UBaseType_t,
    value: u32,
    action: esp_idf_svc::sys::eNotifyAction,
    prev: *mut u32,
) -> esp_idf_svc::sys::BaseType_t {
    let r = __real_xTaskGenericNotify(t, index, value, action, prev);
    if r == 0
        && value == u32::MAX
        && index == 0
        && action == esp_idf_svc::sys::eNotifyAction_eSetValueWithoutOverwrite
        && !t.is_null()
        && core::ffi::CStr::from_ptr(esp_idf_svc::sys::pcTaskGetName(t)) == c"h264FilterTask"
    {
        return __real_xTaskGenericNotify(t, index, value, esp_idf_svc::sys::eNotifyAction_eSetValueWithOverwrite, prev);
    }
    r
}
/// Called once a second by sysmon. The dual-task tinyh264 decoder starts every slice by sending
/// h264FilterTask the value -1 with eSetValueWithoutOverwrite and then waits forever for its
/// answer. When a notification from an earlier, broken picture is still pending, that send fails
/// (it only logs "Fail to sync decoder" on the UART) and both tasks sleep forever. Re-sending the
/// lost -1 with overwrite lets the filter answer and the decoder carries on.
/// Since v0.7.17 `__wrap_xTaskGenericNotify` prevents that at the source; this stays as a backup.
pub fn unstick_decoder() {
    let s = STEP.load(Ordering::Relaxed);
    let (_, ms) = step_info();
    if s != 3 || ms < 2000 || now_ms().wrapping_sub(LAST_KICK_MS.load(Ordering::Relaxed)) < 2000 {
        return;
    }
    LAST_KICK_MS.store(now_ms(), Ordering::Relaxed);
    let t = unsafe { esp_idf_svc::sys::xTaskGetHandle(c"h264FilterTask".as_ptr()) };
    if t.is_null() {
        return;
    }
    unsafe {
        esp_idf_svc::sys::xTaskGenericNotify(
            t,
            0,
            u32::MAX, // -1: "new picture"
            esp_idf_svc::sys::eNotifyAction_eSetValueWithOverwrite,
            core::ptr::null_mut(),
        );
    }
    let n = KICKS.fetch_add(1, Ordering::Relaxed) + 1;
    log::warn!("bộ giải mã H.264 kẹt {} ms, gửi lại tín hiệu cho h264FilterTask (lần {n})", ms);
}

/// Milliseconds since boot (wrapping).
pub fn now_ms() -> u32 {
    (unsafe { esp_idf_svc::sys::esp_timer_get_time() } / 1000) as u32
}
/// Milliseconds since the last decoded picture.
pub fn frame_age_ms() -> u32 {
    now_ms().wrapping_sub(LAST_FRAME_MS.load(Ordering::Relaxed))
}
/// Playing, but no picture decoded for a while.
fn stalled() -> bool {
    state() == CamState::Playing && frame_age_ms() > STALL_MS
}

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
pub fn dec_us() -> (u32, u32) {
    (DEC_US.load(Ordering::Relaxed), SHOW_US.load(Ordering::Relaxed))
}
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

// BT.601 limited-range YUV -> RGB565: `(298*(y-16) + 409*(v-128) + 128) >> 8` etc., computed per
// pixel. Measured for a 240x240 picture (v0.7.41): lookup tables in flash 25 ms, the same tables
// copied to internal RAM 20 ms (+11 KB), this 17 ms.

/// One pixel, RGB565 byte-swapped like the framebuffer (gfx::rgb).
#[inline(always)]
fn yuv_px(y: u8, u: u8, v: u8) -> u16 {
    let c = 298 * (y as i32 - 16) + 128;
    let (du, dv) = (u as i32 - 128, v as i32 - 128);
    let r = ((c + 409 * dv) >> 8).clamp(0, 255);
    let g = ((c - 100 * du - 208 * dv) >> 8).clamp(0, 255);
    let b = ((c + 516 * du) >> 8).clamp(0, 255);
    crate::gfx::fb_px((((r & 0xF8) << 8) | ((g & 0xFC) << 3) | (b >> 3)) as u16)
}


/// Scale an I420 picture to cover the whole screen (keeping aspect, cropping the overflow on one
/// axis, centred) and push it.
fn show_i420(buf: &[u8], sw: i32, sh: i32) {
    if crate::sysui::owns_screen() || crate::touch::calibrating() {
        return; // boot / OTA / touch calibration screen owns the display
    }
    if crate::tune::asleep() {
        return; // screen resting: key frames are decoded (picture at once on wake) but not drawn
    }
    let (lw, lh) = (crate::board::w(), crate::board::h());
    if ui::grid_mode() {
        // 7" tile grid: the picture goes into the camera tile (or the whole screen when zoomed)
        let Some((x, y, w, h)) = crate::grid::cam_rect(crate::grid::zoomed()) else { return };
        lcd::with(|s| {
            if crate::sysui::owns_screen() {
                return; // came up while this waited for the screen
            }
            scale_i420(buf, sw, sh, &mut s.fb()[(y * lw + x) as usize..], lw, w, h);
            if (w, h) == (lw, lh) {
                ui::overlay(&mut s.canvas(), true);
                s.flush_all();
            } else {
                s.flush(x, y, w, h);
            }
        });
        return;
    }
    lcd::with(|s| {
        if crate::sysui::owns_screen() {
            return;
        }
        scale_i420(buf, sw, sh, s.fb(), lw, lw, lh);
        ui::overlay(&mut s.canvas(), true);
        s.flush_all();
    });
}

/// Scale an I420 picture to cover a `lw` x `lh` RGB565 area whose rows are `stride` pixels apart
/// (aspect kept, overflow cropped on one axis, centred). Nearest neighbour; raw pointers in the inner loop: with bounds checks
/// and slices it took 23 ms for 240x240, 17 ms without (v0.7.41).
fn scale_i420(buf: &[u8], sw: i32, sh: i32, fb: &mut [u16], stride: i32, lw: i32, lh: i32) {
    let (swu, shu) = (sw as usize, sh as usize);
    // Even sizes keep every chroma index inside its plane; the checks make the loop below safe.
    if sw < 2 || sh < 2 || sw % 2 != 0 || sh % 2 != 0 || lw <= 0 || lh <= 0 || lw > 4096 || stride < lw {
        return;
    }
    if buf.len() < swu * shu * 3 / 2 || fb.len() < (stride * (lh - 1) + lw) as usize {
        return;
    }
    let (dw, dh) = if sw * lh >= lw * sh { (sw * lh / sh, lh) } else { (lw, sh * lw / sw) };
    let (cx0, cy0) = ((dw - lw) / 2, (dh - lh) / 2);
    let sx_step = ((sw as u32) << 16) / dw as u32;
    let sy_step = ((sh as u32) << 16) / dh as u32;

    // source column of every screen column: on the stack up to MAX_W, wider (7" grid) on the heap
    let mut xs_stack = [0u16; MAX_W];
    let mut xs_heap = Vec::new();
    let xs: &mut [u16] = if lw as usize <= MAX_W {
        &mut xs_stack[..lw as usize]
    } else {
        xs_heap.resize(lw as usize, 0);
        &mut xs_heap
    };
    for (x, v) in xs.iter_mut().enumerate() {
        *v = (((x as i32 + cx0) as u32 * sx_step + sx_step / 2) >> 16).min(sw as u32 - 1) as u16;
    }

    let y_pl = buf.as_ptr();
    // SAFETY: buf holds the Y plane (sw*sh) then the U and V planes (sw/2 * sh/2 each); sx < sw and
    // sy < sh (clamped above), so sx>>1 < sw/2 and sy>>1 < sh/2; the row of fb is in bounds
    // (y < lh, x < lw, fb.len() >= stride*(lh-1)+lw).
    unsafe {
        let u_pl = y_pl.add(swu * shu);
        let v_pl = u_pl.add((swu / 2) * (shu / 2));
        let mut prev_sy = usize::MAX;
        for y in 0..lh as usize {
            let sy = ((((y as i32 + cy0) as u32) * sy_step + sy_step / 2) >> 16).min(sh as u32 - 1) as usize;
            let dst = fb.as_mut_ptr().add(y * stride as usize);
            if sy == prev_sy {
                // scaling up: same source row as the screen row above (y > 0 here), copy it
                core::ptr::copy_nonoverlapping(dst.sub(stride as usize), dst, lw as usize);
                continue;
            }
            prev_sy = sy;
            let yr = y_pl.add(sy * swu);
            let ur = u_pl.add((sy >> 1) * (swu / 2));
            let vr = v_pl.add((sy >> 1) * (swu / 2));
            // scaling up repeats source columns: convert each one once
            let (mut last_sx, mut last_px) = (u16::MAX, 0u16);
            for (x, &sx) in xs.iter().enumerate() {
                if sx != last_sx {
                    last_sx = sx;
                    let sx = sx as usize;
                    last_px = yuv_px(*yr.add(sx), *ur.add(sx >> 1), *vr.add(sx >> 1));
                }
                *dst.add(x) = last_px;
            }
        }
    }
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
    /// Decode / show time and shown pictures in the current fps window.
    dec_t: Duration,
    show_t: Duration,
    show_n: u32,
}

extern "C" {
    /// components/esp_h264/port/src/tinyh264_psram.c: links tinyh264's PSRAM-first allocators (no-op).
    fn tinyh264_psram_link();
}

impl Decoder {
    fn open() -> Option<Self> {
        unsafe { tinyh264_psram_link() };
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
        Some(Decoder { dec, have_sps: false, frames: 0, fps_t0: Instant::now(), fps_n: 0, last_show: None, skip_p: false, last_key: None, dec_t: Duration::ZERO, show_t: Duration::ZERO, show_n: 0 })
    }

    /// Decode another channel's key frame for a thumbnail. Only one esp_h264 decoder may exist
    /// at a time (a second one froze the live view), so the live one is closed, the picture
    /// decoded, and the live one reopened; it then waits for the next key frame of its own
    /// stream. False = the live decoder could not be reopened.
    fn decode_foreign(&mut self, mut key: Vec<u8>) -> bool {
        unsafe {
            esp_h264_dec_close(self.dec);
            esp_h264_dec_del(self.dec);
        }
        let r = decode_bmp(&mut key);
        *FOREIGN_RES.lock().unwrap_or_else(|e| e.into_inner()) = Some(r);
        FOREIGN_CV.notify_all();
        match Decoder::open() {
            Some(mut d) => {
                self.dec = d.dec;
                d.dec = core::ptr::null_mut();
                core::mem::forget(d);
                self.have_sps = false;
                self.skip_p = false;
                true
            }
            None => {
                self.dec = core::ptr::null_mut();
                false
            }
        }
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
        // (taken out first: the lock must not be held while decoding)
        let foreign = FOREIGN.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(key) = foreign {
            step(6);
            if !self.decode_foreign(key) {
                set_state(CamState::Error, "Không mở lại được bộ giải mã".into());
                return false;
            }
        }
        // Find the first NAL; wait for an SPS before feeding anything.
        if !self.have_sps {
            match sps_profile(au) {
                None => return true,
                Some(Err(p)) => {
                    set_state(CamState::Error, format!("Luồng là H.264 {p}, cần đổi sang H.264B"));
                    return false;
                }
                Some(Ok(())) => self.have_sps = true,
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
            step(3);
            let t0 = Instant::now();
            let r = unsafe { esp_h264_dec_process(self.dec, &mut inp, &mut out) };
            self.dec_t += t0.elapsed();
            step(2); // out of the decoder (unstick_decoder only acts inside it)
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
                    step(5);
                    hand_over(unsafe { core::slice::from_raw_parts(out.outbuf, out.out_size as usize) }, w, h);
                    let cap = tune::view_fps();
                    let due = cap == 0
                        || self.frames == 0
                        || self.last_show.map_or(true, |t| t.elapsed() >= Duration::from_micros((1_000_000 / cap as u64).saturating_sub(5_000)));
                    if due {
                        let pic = unsafe { core::slice::from_raw_parts(out.outbuf, out.out_size as usize) };
                        step(4);
                        let t0 = Instant::now();
                        show_i420(pic, w, h);
                        self.show_t += t0.elapsed();
                        self.show_n += 1;
                        self.last_show = Some(Instant::now());
                    }
                    self.frames += 1;
                    self.fps_n += 1;
                    LAST_FRAME_MS.store(now_ms(), Ordering::Relaxed);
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
            if self.fps_n > 0 {
                DEC_US.store((self.dec_t.as_micros() / self.fps_n as u128) as u32, Ordering::Relaxed);
            }
            if self.show_n > 0 {
                SHOW_US.store((self.show_t.as_micros() / self.show_n as u128) as u32, Ordering::Relaxed);
            }
            (self.dec_t, self.show_t, self.show_n) = (Duration::ZERO, Duration::ZERO, 0);
            self.fps_n = 0;
            self.fps_t0 = Instant::now();
        }
        true
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        if self.dec.is_null() {
            return;
        }
        unsafe {
            esp_h264_dec_close(self.dec);
            esp_h264_dec_del(self.dec);
        }
    }
}

/// The SPS in `au`, if any: Ok when tinyH264 can decode the stream, else the profile name.
/// tinyH264 only does (constrained) Baseline: profile 66, or any profile flagged with
/// constraint_set0/1 (= decodable by a Baseline decoder).
fn sps_profile(au: &[u8]) -> Option<Result<(), &'static str>> {
    let len = au.len();
    let i = (0..len.saturating_sub(4)).find(|&i| au[i] == 0 && au[i + 1] == 0 && au[i + 2] == 1 && au[i + 3] & 0x1f == 7)?;
    let profile = au[i + 4];
    let cflags = if i + 5 < len { au[i + 5] } else { 0 };
    if profile != 66 && cflags & 0xC0 == 0 {
        return Some(Err(match profile {
            77 => "Main",
            100 => "High",
            _ => "?",
        }));
    }
    Some(Ok(()))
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

/// Which endpoint the stream comes from ("rtsp" or "mjpg"), for /api/status.
pub fn source() -> &'static str {
    if USE_MJPG.load(Ordering::Relaxed) {
        "mjpg"
    } else {
        "rtsp"
    }
}

/// Why the fallback source is in use ("" while on RTSP).
pub fn source_why() -> String {
    FALLBACK_WHY.lock().map(|w| w.clone()).unwrap_or_default()
}

fn give_up_rtsp(why: &str) {
    log::warn!("rtsp: {why}; falling back to mjpg/video.cgi until reboot");
    if let Ok(mut w) = FALLBACK_WHY.lock() {
        *w = why.chars().take(160).collect();
    }
    USE_MJPG.store(true, Ordering::Relaxed);
}

/// A timeout / drop before any picture: give RTSP up after 3 in a row.
fn rtsp_flaky(e: &rtsp::Error) -> bool {
    let n = RTSP_FAILS.fetch_add(1, Ordering::Relaxed) + 1;
    log::warn!("rtsp: {e:?} ({n}/3)");
    if n >= 3 {
        give_up_rtsp(&format!("{e:?}"));
        return true;
    }
    set_state(CamState::Error, "Mất luồng RTSP, thử lại…".into());
    false
}

/// Returns true when the caller should reconnect right away (switched to the fallback source).
fn stream_rtsp(d: &mut Decoder, rx: &mut [u8], cfg: &Config, port: u16) -> bool {
    let path = format!("/cam/realmonitor?channel={}&subtype={}", cfg.nvr_channel, cfg.nvr_subtype);
    let cred = http::Credentials { user: &cfg.nvr_user, pass: &cfg.nvr_pass };
    let (rb, au) = rx.split_at_mut(RTSP_RB);
    step(8);
    let mut sess = match rtsp::Session::open(&cfg.nvr_host, port, &path, &cred, rb, Duration::from_secs(6)) {
        Ok(s) => s,
        Err(rtsp::Error::Connect(e)) => {
            log::warn!("connect: {e}");
            set_state(CamState::Error, format!("Không kết nối được {}", cfg.nvr_host));
            return false;
        }
        Err(rtsp::Error::Rtsp(_, 401)) | Err(rtsp::Error::Http(401)) => {
            set_state(CamState::Error, "Sai tài khoản/mật khẩu đầu thu".into());
            return false;
        }
        Err(e @ rtsp::Error::Io(_)) => return rtsp_flaky(&e),
        Err(e) => {
            give_up_rtsp(&format!("{e:?}"));
            return true;
        }
    };
    set_state(CamState::Connecting, "Đang chờ khung hình…".into());
    let mut dep = rtsp::Depack::new();
    let mut shown = false;
    while !restarting() {
        step(1);
        let (at, len) = match sess.next_rtp() {
            Ok(p) => p,
            Err(e) => {
                if !shown {
                    return rtsp_flaky(&e);
                }
                log::warn!("rtsp: {e:?}");
                set_state(CamState::Error, "Mất luồng RTSP".into());
                return false;
            }
        };
        step(2);
        if !dep.push(sess.packet(at, len), au, sess.pt, &sess.sps_pps) {
            continue;
        }
        if !d.feed(&mut au[..dep.len]) {
            sess.close();
            return false;
        }
        if stalled() {
            log::warn!("rtsp: no picture for {} ms, reconnecting", frame_age_ms());
            set_state(CamState::Error, "Đầu thu ngừng gửi hình, kết nối lại…".into());
            sess.close();
            return false;
        }
        if !shown && state() == CamState::Playing {
            shown = true;
            RTSP_FAILS.store(0, Ordering::Relaxed);
        }
    }
    sess.close();
    false
}

/// Returns true when the caller should reconnect right away (switched to the fallback source).
fn stream_once(d: &mut Decoder, rx: &mut [u8], cfg: &Config) -> bool {
    let port = if cfg.nvr_port != 0 { cfg.nvr_port } else { 80 };
    if !USE_MJPG.load(Ordering::Relaxed) {
        return stream_rtsp(d, rx, cfg, port);
    }
    let path = format!("/cgi-bin/mjpg/video.cgi?channel={}&subtype={}", cfg.nvr_channel, cfg.nvr_subtype);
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
        s => {
            set_state(CamState::Error, format!("Đầu thu trả lỗi HTTP {s}"));
            return false;
        }
    }
    log::debug!("content-type {:?}", resp.header("Content-Type"));

    set_state(CamState::Connecting, "Đang chờ khung hình…".into());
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
        if stalled() {
            log::warn!("mjpg: no picture for {} ms, reconnecting", frame_age_ms());
            set_state(CamState::Error, "Đầu thu ngừng gửi hình, kết nối lại…".into());
            return false;
        }
        if pos > 0 {
            rx.copy_within(pos..have, 0);
            have -= pos;
        }
    }
    false
}

fn sleep_ms(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

fn task() {
    let mut rx = vec![0u8; RX_CAP]; // > SPIRAM_MALLOC_ALWAYSINTERNAL (16 B) -> PSRAM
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
        step(7);
        let slot = DEC_SLOT.lock().unwrap_or_else(|e| e.into_inner());
        step(9);
        let Some(mut d) = Decoder::open() else {
            drop(slot);
            set_state(CamState::Error, "Không mở được bộ giải mã".into());
            sleep_ms(5000);
            continue;
        };
        let t0 = Instant::now();
        let again = stream_once(&mut d, &mut rx, &cfg);
        drop(d);
        drop(slot);
        step(0);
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

// ---------------------------------------------------------------- picture of a channel
//
// The NVR refuses snapshot.cgi to an account that may still watch the stream, so the web page's
// camera thumbnails come from the stream itself:
// - the channel on screen: the next picture the live decoder puts out (handed over like
//   lcd::screenshot_bmp);
// - any other channel: the first key frame of its sub-stream over RTSP. Only one esp_h264
//   decoder may exist at a time (a second instance next to the live one froze the live view
//   for good, v0.7.9), so whoever holds DEC_SLOT decodes it: the cam task between two of its
//   own frames, or the grab thread itself when no live decoder is open.

/// Held for as long as a decoder instance exists.
static DEC_SLOT: Mutex<()> = Mutex::new(());
/// Set by `grab_bmp`: the live decoder converts its next picture into GRAB.
static GRAB_REQ: AtomicBool = AtomicBool::new(false);
static GRAB: Mutex<Option<Vec<u8>>> = Mutex::new(None);
static GRAB_CV: std::sync::Condvar = std::sync::Condvar::new();
/// Another channel's key frame waiting for the cam task, and the result.
static FOREIGN: Mutex<Option<Vec<u8>>> = Mutex::new(None);
static FOREIGN_RES: Mutex<Option<Result<Vec<u8>, String>>> = Mutex::new(None);
static FOREIGN_CV: std::sync::Condvar = std::sync::Condvar::new();
/// One grab of another channel at a time (each holds an RTSP session and ~0.3 MB of PSRAM).
static GRAB_BUSY: AtomicBool = AtomicBool::new(false);
/// Access-unit buffer of a grab: a sub-stream key frame is well under this.
const GRAB_AU: usize = 192 * 1024;
/// Width of the picture returned (scaled down, aspect kept).
const GRAB_W: usize = 320;
/// Give up when no key frame has arrived by then (they come every 1-4 s).
const GRAB_WAIT: Duration = Duration::from_secs(8);

/// Called by the live decoder for every picture.
fn hand_over(pic: &[u8], w: i32, h: i32) {
    if GRAB_REQ.swap(false, Ordering::AcqRel) {
        *GRAB.lock().unwrap_or_else(|e| e.into_inner()) = Some(i420_to_bmp(pic, w as usize, h as usize));
        GRAB_CV.notify_all();
    }
    let size = PREV_REQ.swap(0, Ordering::AcqRel);
    if size != 0 {
        let (pw, ph) = ((size >> 16) as i32, (size & 0xFFFF) as i32);
        let mut px = vec![0u16; (pw * ph) as usize]; // PSRAM
        scale_i420(pic, w, h, &mut px, pw, pw, ph);
        *PREV.lock().unwrap_or_else(|e| e.into_inner()) = Some(px);
        PREV_CV.notify_all();
    }
}

/// Set by `frame_for`: the live decoder scales its next picture to this size (w << 16 | h).
static PREV_REQ: AtomicU32 = AtomicU32::new(0);
static PREV: Mutex<Option<Vec<u16>>> = Mutex::new(None);
static PREV_CV: std::sync::Condvar = std::sync::Condvar::new();

/// The picture on view right now, scaled to cover `w` x `h` the way the screen shows it
/// (RGB565 as in the framebuffer). None = no video playing / no picture within 3 s.
pub fn frame_for(w: i32, h: i32) -> Option<Vec<u16>> {
    if state() != CamState::Playing {
        return None;
    }
    let mut g = PREV.lock().unwrap_or_else(|e| e.into_inner());
    *g = None;
    PREV_REQ.store(((w as u32) << 16) | h as u32, Ordering::Release);
    let (mut g, _) = PREV_CV
        .wait_timeout_while(g, Duration::from_secs(3), |b| b.is_none())
        .unwrap_or_else(|e| e.into_inner());
    PREV_REQ.store(0, Ordering::Release);
    g.take()
}

/// A picture of channel `ch` (1-based) as a 24-bit BMP, at most GRAB_W wide.
pub fn grab_bmp(ch: u8) -> Result<Vec<u8>, String> {
    let cfg = config::get();
    if ch == cfg.nvr_channel && cfg.show_cam != 0 {
        if state() != CamState::Playing {
            return Err(format!("Kênh {ch} đang xem nhưng chưa có hình ({})", message()));
        }
        let mut g = GRAB.lock().unwrap_or_else(|e| e.into_inner());
        *g = None;
        GRAB_REQ.store(true, Ordering::Release);
        let (mut g, _) = GRAB_CV
            .wait_timeout_while(g, Duration::from_secs(5), |b| b.is_none())
            .unwrap_or_else(|e| e.into_inner());
        GRAB_REQ.store(false, Ordering::Release);
        return g.take().ok_or_else(|| "Không lấy được khung hình đang xem".into());
    }
    if GRAB_BUSY.swap(true, Ordering::Acquire) {
        return Err("Đang chụp kênh khác".into());
    }
    let (tx, rx) = std::sync::mpsc::channel();
    // own thread with a PSRAM stack: the RTSP client and the decoder are too deep for the web
    // server's stack
    crate::spawn_psram(c"grab", 12 * 1024, 4, None, move || {
        let r = grab_other(&cfg, ch);
        if let Err(e) = &r {
            log::warn!("grab ch{ch}: {e}");
        }
        GRAB_BUSY.store(false, Ordering::Release);
        let _ = tx.send(r);
    });
    rx.recv_timeout(GRAB_WAIT + Duration::from_secs(15))
        .unwrap_or_else(|_| Err("Hết thời gian chờ ảnh".into()))
}

fn grab_other(cfg: &Config, ch: u8) -> Result<Vec<u8>, String> {
    let key = key_frame(cfg, ch)?;
    // No live decoder open: decode here.
    if let Ok(_slot) = DEC_SLOT.try_lock() {
        let mut key = key;
        return decode_bmp(&mut key);
    }
    // The live decoder takes it between two of its own frames.
    let mut res = FOREIGN_RES.lock().unwrap_or_else(|e| e.into_inner());
    *res = None;
    *FOREIGN.lock().unwrap_or_else(|e| e.into_inner()) = Some(key);
    let (mut res, _) = FOREIGN_CV
        .wait_timeout_while(res, Duration::from_secs(8), |r| r.is_none())
        .unwrap_or_else(|e| e.into_inner());
    FOREIGN.lock().unwrap_or_else(|e| e.into_inner()).take(); // not picked up: withdraw it
    res.take().unwrap_or_else(|| Err("Bộ giải mã đang bận, thử lại sau".into()))
}

/// The first key frame (with SPS/PPS) of channel `ch`'s sub-stream, Annex-B.
fn key_frame(cfg: &Config, ch: u8) -> Result<Vec<u8>, String> {
    let port = if cfg.nvr_port != 0 { cfg.nvr_port } else { 80 };
    let path = format!("/cam/realmonitor?channel={ch}&subtype=1");
    let cred = http::Credentials { user: &cfg.nvr_user, pass: &cfg.nvr_pass };
    let mut buf = vec![0u8; RTSP_RB + GRAB_AU]; // PSRAM
    let (rb, au) = buf.split_at_mut(RTSP_RB);
    let mut sess = rtsp::Session::open(&cfg.nvr_host, port, &path, &cred, rb, Duration::from_secs(6)).map_err(|e| match e {
        rtsp::Error::Rtsp(_, 401) | rtsp::Error::Http(401) => "Sai tài khoản/mật khẩu đầu thu".to_string(),
        rtsp::Error::Io(_) => format!("Đầu thu không trả lời luồng phụ kênh {ch} (camera mất kết nối?)"),
        e => format!("Không mở được luồng phụ kênh {ch} ({e:?})"),
    })?;
    if let Some(Err(p)) = sps_profile(&sess.sps_pps) {
        sess.close();
        return Err(format!("Luồng phụ kênh {ch} là H.264 {p}; thiết bị chỉ giải mã được H.264B (đổi trên đầu thu)"));
    }
    let t0 = Instant::now();
    let mut dep = rtsp::Depack::new();
    let res = loop {
        if t0.elapsed() > GRAB_WAIT {
            break Err(format!("Kênh {ch}: không nhận được khung hình chính sau {} s", GRAB_WAIT.as_secs()));
        }
        let (at, len) = match sess.next_rtp() {
            Ok(p) => p,
            Err(e) => break Err(format!("Mất luồng phụ kênh {ch} ({e:?})")),
        };
        if dep.push(sess.packet(at, len), au, sess.pt, &sess.sps_pps) && first_slice(&au[..dep.len]) == Some(5) {
            break Ok(au[..dep.len].to_vec());
        }
    };
    sess.close();
    res
}

/// Decode one key frame (the caller holds DEC_SLOT) and turn it into a BMP.
fn decode_bmp(au: &mut [u8]) -> Result<Vec<u8>, String> {
    if let Some(Err(p)) = sps_profile(au) {
        return Err(format!("Luồng phụ là H.264 {p}; thiết bị chỉ giải mã được H.264B (đổi trên đầu thu)"));
    }
    let d = Decoder::open().ok_or("Không mở được bộ giải mã")?;
    let mut inp = esp_h264_dec_in_frame_t {
        raw_data: esp_h264_pkt_t { buffer: au.as_mut_ptr(), len: au.len() as u32 },
        consume: 0,
        dts: 0,
        pts: 0,
    };
    while inp.raw_data.len > 0 {
        let mut out: esp_h264_dec_out_frame_t = unsafe { core::mem::zeroed() };
        if unsafe { esp_h264_dec_process(d.dec, &mut inp, &mut out) } != esp_h264_err_t_ESP_H264_ERR_OK {
            return Err("Khung hình chính bị lỗi, không giải mã được".into());
        }
        if out.out_size > 0 {
            let (w, h) = d.resolution();
            if w >= 16 && h >= 16 && out.out_size as i32 >= w * h * 3 / 2 {
                let pic = unsafe { core::slice::from_raw_parts(out.outbuf, out.out_size as usize) };
                return Ok(i420_to_bmp(pic, w as usize, h as usize));
            }
        }
        if inp.consume == 0 {
            break;
        }
        unsafe { inp.raw_data.buffer = inp.raw_data.buffer.add(inp.consume as usize) };
        inp.raw_data.len -= inp.consume;
    }
    Err("Bộ giải mã không trả ra hình".into())
}

/// I420 picture -> 24-bit top-down BMP, scaled (nearest) to at most GRAB_W wide.
fn i420_to_bmp(pic: &[u8], w: usize, h: usize) -> Vec<u8> {
    let ow = w.min(GRAB_W);
    let oh = (h * ow / w).max(1);
    let stride = (ow * 3 + 3) & !3;
    let data = stride * oh;
    let mut b = Vec::with_capacity(54 + data);
    b.extend_from_slice(b"BM");
    for v in [(54 + data) as u32, 0, 54, 40, ow as u32] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    b.extend_from_slice(&(-(oh as i32)).to_le_bytes()); // negative height = top-down rows
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&24u16.to_le_bytes());
    for v in [0u32, data as u32, 2835, 2835, 0, 0] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    let (y_pl, rest) = pic.split_at(w * h);
    let (u_pl, v_pl) = rest.split_at((w / 2) * (h / 2));
    let clamp = |v: i32| (v >> 8).clamp(0, 255) as u8;
    for y in 0..oh {
        let sy = y * h / oh;
        for x in 0..ow {
            let sx = x * w / ow;
            let c = 298 * (y_pl[sy * w + sx] as i32 - 16) + 128;
            let ci = (sy / 2) * (w / 2) + sx / 2;
            let (u, v) = (u_pl[ci] as i32 - 128, v_pl[ci] as i32 - 128);
            b.extend_from_slice(&[clamp(c + 516 * u), clamp(c - 100 * u - 208 * v), clamp(c + 409 * v)]);
        }
        b.resize(b.len() + stride - ow * 3, 0);
    }
    b
}

pub fn start() {
    // Decoder is CPU heavy: core 1, below Wi-Fi/lwIP (which live on core 0).
    crate::spawn_psram(c"cam", 12 * 1024, 5, Some(1), task);
}
