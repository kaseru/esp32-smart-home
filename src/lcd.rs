//! SPI panel (ST7789 240x240 or ILI9488 480x320, see board.rs) with a PSRAM framebuffer.
//!
//! The framebuffer is RGB565 byte-swapped; `flush` copies a rectangle into two internal-RAM
//! DMA strip buffers (ping-pong: one goes out while the next is filled) and sends them with
//! polling SPI transactions that always give up after SPI_WAIT_MS. The ILI9488 only takes
//! 18-bit colour over SPI, so for it each pixel becomes 3 bytes while the strip is filled.
//!
//! `Panel::Dsi` (P4 7"): the same framebuffer; `flush` copies the rectangle into the DSI panel's own
//! framebuffer instead (src/dsi.rs). If the DSI panel fails to start, drawing still goes to memory
//! (web screenshot works) and nothing is sent anywhere.

use core::ffi::c_void;
use core::ptr;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, TryLockError};
use std::time::Duration;

use esp_idf_svc::sys::*;

use crate::board::{self, Panel};
use crate::gfx::Canvas;

/// Rows per DMA strip; 2 strips live in internal RAM: ST7789 2 x 240 x 16 x 2 = 15 KB,
/// ILI9488 2 x 480 x 8 x 3 = 23 KB.
fn strip_rows(p: Panel) -> i32 {
    match p {
        Panel::St7789 => 16,
        Panel::Ili9488 => 8,
        Panel::Dsi => 0,
    }
}
/// Bytes per pixel on the wire.
fn bpp(p: Panel) -> i32 {
    match p {
        Panel::St7789 => 2,
        Panel::Ili9488 => 3,
        Panel::Dsi => 2,
    }
}
const NBUF: usize = 2;
/// Tile of `flush_changed`.
pub const TILE_W: i32 = 32;
pub const TILE_H: i32 = 16;

pub struct Screen {
    /// The drawing buffer (PSRAM; never freed, the screen lives for good). On the DSI panel it is
    /// the DPI framebuffer itself.
    fb: &'static mut [u16],
    w: i32,
    h: i32,
    panel: Panel,
    dc: i32,
    /// Panel::Dsi: framebuffer only, `dev` is null and nothing goes over SPI.
    headless: bool,
    /// The DSI panel (Panel::Dsi, when it started).
    dsi: Option<crate::dsi::Dsi>,
    /// `fb` is the DSI panel's hidden framebuffer right now (between `begin_back` and `flush_all`).
    on_back: bool,
    /// Bytes of one DMA strip.
    strip_bytes: usize,
    dev: spi_device_handle_t,
    dma: [*mut u8; NBUF],
    /// Internal-RAM DMA buffer for command parameters.
    cmd_buf: *mut u8,
    /// Descriptor of the transfer on the bus; the driver reads it until polling_end.
    trans: spi_transaction_t,
    /// A transfer was started and polling_end has not succeeded yet.
    in_flight: bool,
    /// SPI clock, MHz.
    mhz: i64,
    /// Copy of what is on the glass, for `flush_changed` (empty until it is first used).
    sent: Vec<u16>,
    /// `sent` matches the glass: cleared by every other way of drawing.
    sent_ok: bool,
    madctl: u8,
    /// Offset of the 240x240 glass in the controller's RAM (x, y).
    gap: (i32, i32),
}

/// Size of the command parameter buffer (the ILI9488 gamma tables take 15 bytes).
const CMD_BUF: usize = 16;

// The raw handles are only touched while holding the SCREEN mutex.
unsafe impl Send for Screen {}

static SCREEN: Mutex<Option<Screen>> = Mutex::new(None);

// Who holds the screen and what it is doing, so a hang can be located from the web page.
/// FreeRTOS handle of the task holding the screen (0 = free).
static HOLDER: AtomicUsize = AtomicUsize::new(0);
/// When it took the screen (cam::now_ms).
static HELD_SINCE: AtomicU32 = AtomicU32::new(0);
/// What it is doing: see `STAGES`.
static STAGE: AtomicU8 = AtomicU8::new(0);
const STAGES: [&str; 5] = [
    "đang vẽ (chưa gửi ra màn hình)",
    "vẽ xong, chờ bộ đệm DMA",
    "gửi lệnh SPI",
    "chờ SPI truyền xong",
    "đổi hướng xoay màn hình",
];
fn stage(s: u8) {
    STAGE.store(s, Ordering::Relaxed);
}

/// Run `f` with exclusive access to the screen (framebuffer + panel).
pub fn with<R>(f: impl FnOnce(&mut Screen) -> R) -> R {
    let mut g = SCREEN.lock().unwrap();
    stage(0);
    HELD_SINCE.store(crate::cam::now_ms(), Ordering::Relaxed);
    HOLDER.store(unsafe { xTaskGetCurrentTaskHandle() } as usize, Ordering::Relaxed);
    let r = f(g.as_mut().expect("lcd::init not called"));
    HOLDER.store(0, Ordering::Relaxed);
    r
}

/// The screen has been held for more than `min_ms`: (task name, ms held, what it is doing).
pub fn held_too_long(min_ms: u32) -> Option<(String, u32, &'static str)> {
    let h = HOLDER.load(Ordering::Relaxed);
    if h == 0 {
        return None;
    }
    let ms = crate::cam::now_ms().wrapping_sub(HELD_SINCE.load(Ordering::Relaxed));
    if ms <= min_ms {
        return None;
    }
    let name = unsafe { std::ffi::CStr::from_ptr(pcTaskGetName(h as TaskHandle_t)) }.to_string_lossy().into_owned();
    Some((name, ms, STAGES.get(STAGE.load(Ordering::Relaxed) as usize).copied().unwrap_or("?")))
}

/// Set by `screenshot_bmp`: the next `flush` (done by whoever is drawing, under the lock) copies
/// the framebuffer into SHOT and wakes the waiter.
static SHOT_REQ: AtomicBool = AtomicBool::new(false);
static SHOT: Mutex<Option<Vec<u16>>> = Mutex::new(None);
static SHOT_CV: Condvar = Condvar::new();

/// The picture on the panel as a 16-bit BMP (RGB565 bit fields, top-down), for the web page.
/// While video plays the cam task holds the screen most of the time, so instead of grabbing the
/// lock the request is handed to the next frame drawn. Nothing drawn for 1 s = the screen is
/// idle, so the lock is free then. None only when the drawing thread really is stuck (the web
/// server must not hang on it).
pub fn screenshot_bmp() -> Option<Vec<u8>> {
    let mut g = SHOT.lock().unwrap_or_else(|e| e.into_inner());
    *g = None;
    SHOT_REQ.store(true, Ordering::Release);
    let (mut g, _) = SHOT_CV
        .wait_timeout_while(g, Duration::from_secs(1), |s| s.is_none())
        .unwrap_or_else(|e| e.into_inner());
    SHOT_REQ.store(false, Ordering::Release);
    let shot = g.take();
    drop(g); // a drawer may be waiting for SHOT while it holds SCREEN
    let px = match shot {
        Some(px) => Some(px),
        None => match SCREEN.try_lock() {
            Ok(s) => s.as_ref().map(|s| s.fb.to_vec()),
            Err(TryLockError::Poisoned(p)) => p.into_inner().as_ref().map(|s| s.fb.to_vec()),
            Err(TryLockError::WouldBlock) => {
                log::warn!("lcd: screenshot timed out, screen locked by a stuck draw");
                None
            }
        },
    };
    Some(bmp565(&px?, board::w(), board::h()))
}

/// RGB565 pixels as stored in a framebuffer (see gfx::fb_px) -> 16-bit top-down BMP.
pub fn bmp565(px: &[u16], w: i32, h: i32) -> Vec<u8> {
    let (w, h) = (w as u32, h as u32);
    let data = w * h * 2;
    let off = 14 + 40 + 12;
    let mut b = Vec::with_capacity((off + data) as usize);
    b.extend_from_slice(b"BM");
    for v in [off + data, 0, off, 40, w] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    b.extend_from_slice(&(-(h as i32)).to_le_bytes()); // negative height = top-down rows
    b.extend_from_slice(&1u16.to_le_bytes()); // planes
    b.extend_from_slice(&16u16.to_le_bytes()); // bits per pixel
    for v in [3u32 /* BI_BITFIELDS */, data, 2835, 2835, 0, 0, 0xF800, 0x07E0, 0x001F] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    // BMP wants plain RGB565, little-endian
    for p in px {
        b.extend_from_slice(&crate::gfx::fb_px(*p).to_le_bytes());
    }
    b
}

// ---- SPI transfers. The panel is driven with polling transactions on a device that owns the
// bus for good: no transfer-done interrupt, no transaction queue, and every wait has a time
// limit. (v0.7.7 froze for hours inside esp_lcd: a queued transfer never reported done and
// esp_lcd waits for that with TickType_t::MAX, while holding the screen.)

/// A strip takes < 1 ms on the wire; this long means the bus is not moving.
const SPI_WAIT_MS: u32 = 50;
/// A transfer is still on the bus after SPI_WAIT_MS: drawing is skipped until it finishes.
static SPI_HUNG: AtomicBool = AtomicBool::new(false);
/// How many times that happened since boot.
static SPI_TIMEOUTS: AtomicU32 = AtomicU32::new(0);

/// The panel's SPI bus stopped (a transfer did not finish): number of times since boot, when
/// it is stuck right now.
pub fn spi_hung() -> Option<u32> {
    SPI_HUNG.load(Ordering::Relaxed).then(|| SPI_TIMEOUTS.load(Ordering::Relaxed))
}

fn ms_to_ticks(ms: u32) -> TickType_t {
    (ms * configTICK_RATE_HZ / 1000).max(1)
}

const CMD_SLPIN: u8 = 0x10;
const CMD_SLPOUT: u8 = 0x11;
const CMD_DISPOFF: u8 = 0x28;
const CMD_INVOFF: u8 = 0x20;
const CMD_INVON: u8 = 0x21;
const CMD_DISPON: u8 = 0x29;
const CMD_CASET: u8 = 0x2A;
const CMD_RASET: u8 = 0x2B;
const CMD_RAMWR: u8 = 0x2C;
const CMD_MADCTL: u8 = 0x36;
const CMD_COLMOD: u8 = 0x3A;
const CMD_RAMCTRL: u8 = 0xB0;
const MADCTL_MY: u8 = 0x80;
const MADCTL_MX: u8 = 0x40;
const MADCTL_MV: u8 = 0x20;
const MADCTL_BGR: u8 = 0x08;

/// ILI9488 power-on sequence (lcdwiki MSP3520 / TFT_eSPI), before sleep-out. 0x3A = 0x66:
/// 18-bit pixels, the only depth the chip takes over SPI.
const ILI9488_INIT: &[(u8, &[u8])] = &[
    (0xE0, &[0x00, 0x03, 0x09, 0x08, 0x16, 0x0A, 0x3F, 0x78, 0x4C, 0x09, 0x0A, 0x08, 0x16, 0x1A, 0x0F]),
    (0xE1, &[0x00, 0x16, 0x19, 0x03, 0x0F, 0x05, 0x32, 0x45, 0x46, 0x04, 0x0E, 0x0D, 0x35, 0x37, 0x0F]),
    (0xC0, &[0x17, 0x15]), // power control 1
    (0xC1, &[0x41]),       // power control 2
    (0xC5, &[0x00, 0x12, 0x80]), // VCOM
    (0x3A, &[0x66]),       // pixel format 18 bit
    (0xB0, &[0x00]),       // interface mode
    (0xB1, &[0xA0]),       // frame rate 60 Hz
    (0xB4, &[0x02]),       // 2-dot inversion
    (0xB6, &[0x02, 0x02, 0x3B]), // display function
    (0xB7, &[0xC6]),       // entry mode
    (0xF7, &[0xA9, 0x51, 0x2C, 0x82]), // adjust control 3
];

static BL_ON: AtomicBool = AtomicBool::new(false);
/// The LEDC fade service runs (hardware fades of the backlight).
static BL_FADE: AtomicBool = AtomicBool::new(false);

pub fn backlight(percent: u8) {
    if !BL_ON.load(Ordering::Relaxed) {
        return; // no backlight pin
    }
    let p = percent.min(100) as u32;
    unsafe {
        if BL_FADE.load(Ordering::Relaxed) {
            ledc_fade_stop(ledc_mode_t_LEDC_LOW_SPEED_MODE, ledc_channel_t_LEDC_CHANNEL_0);
        }
        ledc_set_duty(ledc_mode_t_LEDC_LOW_SPEED_MODE, ledc_channel_t_LEDC_CHANNEL_0, 1023 * p / 100);
        ledc_update_duty(ledc_mode_t_LEDC_LOW_SPEED_MODE, ledc_channel_t_LEDC_CHANNEL_0);
    }
}

/// Glide to `percent` within `ms` milliseconds (done by the LEDC hardware, returns at once).
pub fn backlight_fade(percent: u8, ms: u32) {
    if !BL_ON.load(Ordering::Relaxed) {
        return;
    }
    if BL_FADE.load(Ordering::Relaxed) {
        let duty = 1023 * percent.min(100) as u32 / 100;
        let ok = unsafe {
            // a fade still running would make the next one wait for its end
            ledc_fade_stop(ledc_mode_t_LEDC_LOW_SPEED_MODE, ledc_channel_t_LEDC_CHANNEL_0);
            ledc_set_fade_time_and_start(
                ledc_mode_t_LEDC_LOW_SPEED_MODE,
                ledc_channel_t_LEDC_CHANNEL_0,
                duty,
                ms,
                ledc_fade_mode_t_LEDC_FADE_NO_WAIT,
            )
        };
        if ok == ESP_OK {
            return;
        }
    }
    backlight(percent);
}

/// Backlight PWM on `pin` (-1 = none: `backlight` does nothing).
fn backlight_init(pin: i32) -> Result<(), EspError> {
    if pin < 0 {
        return Ok(());
    }
    unsafe {
        let t = ledc_timer_config_t {
            speed_mode: ledc_mode_t_LEDC_LOW_SPEED_MODE,
            duty_resolution: ledc_timer_bit_t_LEDC_TIMER_10_BIT,
            timer_num: ledc_timer_t_LEDC_TIMER_0,
            freq_hz: 20000,
            clk_cfg: soc_periph_ledc_clk_src_legacy_t_LEDC_AUTO_CLK,
            ..Default::default()
        };
        esp!(ledc_timer_config(&t))?;
        let ch = ledc_channel_config_t {
            gpio_num: pin,
            speed_mode: ledc_mode_t_LEDC_LOW_SPEED_MODE,
            channel: ledc_channel_t_LEDC_CHANNEL_0,
            timer_sel: ledc_timer_t_LEDC_TIMER_0,
            duty: 0,
            ..Default::default()
        };
        esp!(ledc_channel_config(&ch))?;
        BL_FADE.store(ledc_fade_func_install(0) == ESP_OK, Ordering::Relaxed);
    }
    BL_ON.store(true, Ordering::Relaxed);
    Ok(())
}

pub fn init() -> Result<(), EspError> {
    let hw = board::hw();
    let panel = hw.panel();
    let (w, h) = hw.size();
    if panel == Panel::Dsi {
        backlight_init(hw.lcd_bl)?;
        let dsi = crate::dsi::init().map_err(|e| log::error!("dsi: panel did not start ({e}), drawing to memory only")).ok();
        let n = (w * h) as usize;
        let fb: &'static mut [u16] = match dsi.as_ref().map(|d| d.fb_ptr()).filter(|p| !p.is_null()) {
            // SAFETY: the DPI framebuffer is W x H pixels (board::Panel::Dsi size), allocated by
            // esp_lcd for good, and only written here, under the SCREEN mutex.
            Some(p) if (w, h) == (crate::dsi::W, crate::dsi::H) => unsafe { core::slice::from_raw_parts_mut(p, n) },
            _ => Vec::leak(vec![0u16; n]), // PSRAM
        };
        *SCREEN.lock().unwrap() = Some(Screen {
            fb,
            w,
            h,
            panel,
            dc: -1,
            headless: true,
            dsi,
            on_back: false,
            strip_bytes: 0,
            dev: ptr::null_mut(),
            dma: [ptr::null_mut(); NBUF],
            cmd_buf: ptr::null_mut(),
            trans: Default::default(),
            in_flight: false,
            mhz: 1,
            sent: Vec::new(),
            sent_ok: false,
            madctl: 0,
            gap: (0, 0),
        });
        log::info!("{panel:?} {w}x{h} ready");
        return Ok(());
    }
    let strip_bytes = (w * strip_rows(panel) * bpp(panel)) as usize;
    backlight_init(hw.lcd_bl)?;
    unsafe {

        let mut bus: spi_bus_config_t = Default::default();
        bus.__bindgen_anon_1.mosi_io_num = hw.lcd_mosi;
        bus.__bindgen_anon_2.miso_io_num = -1;
        bus.sclk_io_num = hw.lcd_sclk;
        bus.__bindgen_anon_3.quadwp_io_num = -1;
        bus.__bindgen_anon_4.quadhd_io_num = -1;
        bus.data4_io_num = -1;
        bus.data5_io_num = -1;
        bus.data6_io_num = -1;
        bus.data7_io_num = -1;
        bus.max_transfer_sz = strip_bytes as i32;
        esp!(spi_bus_initialize(spi_host_device_t_SPI3_HOST, &bus, spi_common_dma_t_SPI_DMA_CH_AUTO))?;

        let outs = [hw.lcd_dc, hw.lcd_rst].iter().filter(|p| **p >= 0).fold(0u64, |m, p| m | 1u64 << p);
        let io = gpio_config_t { pin_bit_mask: outs, mode: gpio_mode_t_GPIO_MODE_OUTPUT, ..Default::default() };
        esp!(gpio_config(&io))?;
        let dev_cfg = spi_device_interface_config_t {
            flags: SPI_DEVICE_HALFDUPLEX,
            clock_speed_hz: hw.spi_mhz as i32 * 1000 * 1000,
            // the ILI9488 samples on the rising edge with the clock idle low
            mode: if panel == Panel::Ili9488 { 0 } else { 3 },
            spics_io_num: hw.lcd_cs,
            queue_size: 1,
            ..Default::default()
        };
        let mut dev: spi_device_handle_t = ptr::null_mut();
        esp!(spi_bus_add_device(spi_host_device_t_SPI3_HOST, &dev_cfg, &mut dev))?;
        // The panel is the only device on SPI3: keep the bus for good (also needed to hold CS low
        // across a command and its data).
        esp!(spi_device_acquire_bus(dev, TickType_t::MAX))?;

        let mut dma = [ptr::null_mut(); NBUF];
        for d in dma.iter_mut() {
            *d = heap_caps_malloc(strip_bytes, MALLOC_CAP_DMA | MALLOC_CAP_INTERNAL) as *mut u8;
            assert!(!d.is_null());
        }
        let cmd_buf = heap_caps_malloc(CMD_BUF, MALLOC_CAP_DMA | MALLOC_CAP_INTERNAL) as *mut u8;
        assert!(!cmd_buf.is_null());
        // > CONFIG_SPIRAM_MALLOC_ALWAYSINTERNAL (16 B), so this lands in PSRAM.
        let fb = Vec::leak(vec![0u16; (w * h) as usize]);
        let mut s = Screen {
            fb,
            w,
            h,
            panel,
            dc: hw.lcd_dc,
            headless: false,
            dsi: None,
            on_back: false,
            strip_bytes,
            dev,
            dma,
            cmd_buf,
            trans: Default::default(),
            in_flight: false,
            mhz: (hw.spi_mhz as i64).max(1),
            sent: Vec::new(),
            sent_ok: false,
            madctl: 0,
            gap: (0, 0),
        };

        if hw.lcd_rst >= 0 {
            gpio_set_level(hw.lcd_rst, 0);
            vTaskDelay(ms_to_ticks(10));
            gpio_set_level(hw.lcd_rst, 1);
            vTaskDelay(ms_to_ticks(if panel == Panel::Ili9488 { 120 } else { 10 }));
        }
        let inv = if hw.invert { CMD_INVON } else { CMD_INVOFF };
        match panel {
            Panel::St7789 => {
                // Same sequence as esp_lcd's ST7789 driver: sleep out, 16-bit colour,
                // big-endian pixels, inverted colours, display on.
                s.cmd(CMD_SLPOUT, &[]);
                vTaskDelay(ms_to_ticks(100));
                s.cmd(CMD_MADCTL, &[0]);
                s.cmd(CMD_COLMOD, &[0x55]);
                s.cmd(CMD_RAMCTRL, &[0x00, 0xF0]);
                s.cmd(inv, &[]);
            }
            Panel::Ili9488 => {
                for (c, p) in ILI9488_INIT {
                    s.cmd(*c, p);
                }
                s.cmd(inv, &[]);
                s.madctl = s.ili_madctl(0);
                s.cmd(CMD_MADCTL, &[s.madctl]);
                s.cmd(CMD_SLPOUT, &[]);
                vTaskDelay(ms_to_ticks(120));
            }
            Panel::Dsi => unreachable!("handled above"),
        }
        s.cmd(CMD_DISPON, &[]);
        s.flush_all();
        *SCREEN.lock().unwrap() = Some(s);
    }
    log::info!("{:?} {}x{} ready, SPI {} MHz", panel, w, h, hw.spi_mhz);
    Ok(())
}

/// Time to push the last full frame, ms (shown in diagnostics).
static FRAME_MS: AtomicU32 = AtomicU32::new(0);

pub fn frame_ms() -> u32 {
    FRAME_MS.load(Ordering::Relaxed)
}

impl Screen {
    /// ILI9488 MADCTL for rotation `rot` (landscape only: 0 / 180°).
    fn ili_madctl(&self, rot: u8) -> u8 {
        let bgr = if board::hw().bgr { MADCTL_BGR } else { 0 };
        if rot & 2 != 0 {
            MADCTL_MY | MADCTL_MX | MADCTL_MV | bgr
        } else {
            MADCTL_MV | bgr
        }
    }

    /// Wait for the transfer on the bus (if any). False = it did not finish in time; it stays
    /// pending and is checked again before the next transfer.
    fn finish(&mut self) -> bool {        if !self.in_flight {
            return true;
        }
        let hung = SPI_HUNG.load(Ordering::Relaxed);
        // Once hung, only peek (1 tick) so callers are not held up on every frame.
        let wait = if hung { 1 } else { ms_to_ticks(SPI_WAIT_MS) };
        if unsafe { spi_device_polling_end(self.dev, wait) } != ESP_OK {
            if !hung {
                let n = SPI_TIMEOUTS.fetch_add(1, Ordering::Relaxed) + 1;
                SPI_HUNG.store(true, Ordering::Relaxed);
                log::error!("lcd: SPI transfer not finished after {SPI_WAIT_MS} ms (#{n}), drawing paused");
            }
            return false;
        }
        self.in_flight = false;
        if hung {
            SPI_HUNG.store(false, Ordering::Relaxed);
            log::warn!("lcd: SPI transfer finished late, drawing resumed");
        }
        true
    }

    /// Start sending `len` bytes at `buf` (DMA-capable) with D/C = `data`; CS stays low
    /// afterwards when `keep_cs`. False = the previous transfer is still stuck.
    fn start(&mut self, data: bool, buf: *const u8, len: usize, keep_cs: bool) -> bool {
        if !self.finish() {
            return false;
        }
        self.trans = spi_transaction_t {
            flags: if keep_cs { SPI_TRANS_CS_KEEP_ACTIVE } else { 0 },
            length: len * 8,
            ..Default::default()
        };
        self.trans.__bindgen_anon_1.tx_buffer = buf as *const c_void;
        unsafe {
            gpio_set_level(self.dc, data as u32);
            let e = spi_device_polling_start(self.dev, &mut self.trans, TickType_t::MAX);
            if e != ESP_OK {
                log::warn!("lcd: spi_device_polling_start failed ({e})");
                return false;
            }
        }
        self.in_flight = true;
        true
    }

    /// Send a command and its parameters (up to CMD_BUF bytes) and wait for it.
    fn cmd(&mut self, c: u8, params: &[u8]) -> bool {
        if self.headless {
            return self.dsi.as_mut().is_none_or(|d| d.cmd(c, params));
        }
        let params = &params[..params.len().min(CMD_BUF)];
        unsafe { *self.cmd_buf = c };
        if !self.start(false, self.cmd_buf, 1, !params.is_empty()) || !self.finish() {
            return false;
        }
        if params.is_empty() {
            return true;
        }
        unsafe { ptr::copy_nonoverlapping(params.as_ptr(), self.cmd_buf, params.len()) };
        self.start(true, self.cmd_buf, params.len(), false) && self.finish()
    }

    /// Rotate the picture by `rot` x 90° and redraw. ST7789: the 240x240 glass is the part of the
    /// controller's 240x320 RAM that starts at row 0, so whenever the 320-long axis (rows, MY)
    /// runs backwards the picture is 80 pixels in: that offset goes on x when x/y are swapped.
    /// ILI9488: landscape only, 90 / 270 are taken as 0 / 180.
    pub fn set_rotation(&mut self, rot: u8) {
        stage(4);
        if self.headless {
            return;
        }
        if self.panel == Panel::Ili9488 {
            self.madctl = self.ili_madctl(rot);
            self.cmd(CMD_MADCTL, &[self.madctl]);
            self.gap = (0, 0);
            self.flush_all();
            return;
        }
        let (swap, mx, my) = match rot {
            1 => (true, true, false),
            2 => (false, true, true),
            3 => (true, false, true),
            _ => (false, false, false),
        };
        let gap = if my { 80 } else { 0 };
        self.madctl = if swap { MADCTL_MV } else { 0 } | if mx { MADCTL_MX } else { 0 } | if my { MADCTL_MY } else { 0 };
        self.cmd(CMD_MADCTL, &[self.madctl]);
        self.gap = if swap { (gap, 0) } else { (0, gap) };
        self.flush_all();
    }

    /// Panel off (sleep in: the glass is no longer driven, so the liquid crystal rests; the
    /// display RAM is kept) or back on. Both controllers want 120 ms after sleep out.
    pub fn set_panel_off(&mut self, off: bool) {
        stage(2);
        if off {
            self.cmd(CMD_DISPOFF, &[]);
            self.cmd(CMD_SLPIN, &[]);
        } else {
            self.cmd(CMD_SLPOUT, &[]);
            unsafe { vTaskDelay(ms_to_ticks(120)) };
            self.cmd(CMD_DISPON, &[]);
        }
    }

    /// Draw the next whole picture out of sight: `fb` / `canvas` are the hidden framebuffer until
    /// `flush_all` swaps it in between two frames of the panel. Every pixel must be drawn (it holds
    /// the picture before the one on view). Waits for the panel, so a loop runs at its frame rate at
    /// most. Does nothing on SPI panels, which have their own memory.
    pub fn begin_back(&mut self) {
        let n = (self.w * self.h) as usize;
        if let Some(p) = self.dsi.as_mut().map(|d| d.back_ptr()).filter(|p| !p.is_null()) {
            // SAFETY: as in `init`: a W x H framebuffer that lives for good, used under the SCREEN mutex
            self.fb = unsafe { core::slice::from_raw_parts_mut(p, n) };
            self.on_back = true;
        }
    }

    pub fn canvas(&mut self) -> Canvas<'_> {
        Canvas { px: &mut *self.fb, w: self.w, h: self.h }
    }

    /// Raw framebuffer access (row-major, `width()` stride).
    pub fn fb(&mut self) -> &mut [u16] {
        &mut *self.fb
    }

    pub fn flush_all(&mut self) {
        self.flush(0, 0, self.w, self.h);
    }

    /// Copy rows `r..r + n` of the rectangle into DMA strip `bi` (as 3-byte RGB666 for the ILI9488).
    fn fill_strip(&mut self, bi: usize, x: i32, y: i32, w: i32, r: i32, n: i32) {
        let dst = self.dma[bi];
        for k in 0..n {
            let src = &self.fb[((y + r + k) * self.w + x) as usize..][..w as usize];
            match self.panel {
                Panel::St7789 => unsafe {
                    ptr::copy_nonoverlapping(src.as_ptr(), (dst as *mut u16).add((k * w) as usize), w as usize)
                },
                Panel::Dsi => {}
                Panel::Ili9488 => {
                    let out = unsafe { core::slice::from_raw_parts_mut(dst.add((k * w * 3) as usize), w as usize * 3) };
                    for (o, p) in out.chunks_exact_mut(3).zip(src) {
                        let v = crate::gfx::fb_px(*p); // framebuffer order -> plain RGB565
                        // the panel uses the top 6 bits of each byte
                        o[0] = (v >> 8) as u8 & 0xF8;
                        o[1] = (v >> 3) as u8 & 0xFC;
                        o[2] = (v << 3) as u8;
                    }
                }
            }
        }
    }

    /// Push a rectangle of the framebuffer to the panel. Returns when it is out, or at once
    /// when the bus is stuck (the rectangle is dropped; the next flush tries again).
    pub fn flush(&mut self, mut x: i32, mut y: i32, mut w: i32, mut h: i32) {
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
        self.sent_ok = false;
        let full = w == self.w && h == self.h;
        let t0 = unsafe { esp_timer_get_time() };
        self.send_rect(x, y, w, h);
        if full {
            FRAME_MS.store(((unsafe { esp_timer_get_time() } - t0) / 1000) as u32, Ordering::Relaxed);
        }
        self.hand_shot();
        stage(0);
    }

    /// Push only the TILE_W x TILE_H tiles of the framebuffer that differ from what is on the glass.
    /// Returns the share of the screen sent, in percent.
    pub fn flush_changed(&mut self) -> u32 {
        let (w, h) = (self.w, self.h);
        if self.sent.len() != self.fb.len() {
            self.sent = vec![0; self.fb.len()]; // PSRAM
            self.sent_ok = false;
        }
        let all = !self.sent_ok;
        let mut area = 0;
        let mut y = 0;
        while y < h {
            let th = TILE_H.min(h - y);
            // neighbouring tiles go out as one rectangle: x0..x1 is the run being collected
            let mut run: Option<(i32, i32)> = None;
            let mut x = 0;
            while x < w {
                let tw = TILE_W.min(w - x);
                let mut diff = all;
                for r in y..y + th {
                    let at = (r * w + x) as usize;
                    let (new, old) = (&self.fb[at..at + tw as usize], &mut self.sent[at..at + tw as usize]);
                    if diff || new != &*old {
                        diff = true; // rows above this one were equal: nothing to copy there
                        old.copy_from_slice(new);
                    }
                }
                if diff {
                    run = Some((run.map_or(x, |r| r.0), x + tw));
                } else if let Some((x0, x1)) = run.take() {
                    self.send_rect(x0, y, x1 - x0, th);
                    area += (x1 - x0) * th;
                }
                x += tw;
            }
            if let Some((x0, x1)) = run {
                self.send_rect(x0, y, x1 - x0, th);
                area += (x1 - x0) * th;
            }
            y += th;
        }
        // a stuck bus drops rectangles: send everything once it moves again
        self.sent_ok = !SPI_HUNG.load(Ordering::Relaxed);
        self.hand_shot();
        stage(0);
        (area * 100 / (w * h)) as u32
    }

    /// Give a waiting `screenshot_bmp` the framebuffer.
    fn hand_shot(&self) {
        if SHOT_REQ.swap(false, Ordering::AcqRel) {
            *SHOT.lock().unwrap_or_else(|e| e.into_inner()) = Some(self.fb.to_vec());
            SHOT_CV.notify_all();
        }
    }

    fn send_rect(&mut self, x: i32, y: i32, w: i32, h: i32) {
        if self.headless {
            if let Some(d) = self.dsi.as_mut() {
                stage(2);
                if std::mem::take(&mut self.on_back) {
                    d.swap();
                } else {
                    d.sync(x, y, w, h); // drawn in place: only the cache write-back is left
                }
            }
            return;
        }
        stage(2);
        let (x0, y0) = (x + self.gap.0, y + self.gap.1);
        let (x1, y1) = (x0 + w - 1, y0 + h - 1);
        if !self.cmd(CMD_CASET, &[(x0 >> 8) as u8, x0 as u8, (x1 >> 8) as u8, x1 as u8])
            || !self.cmd(CMD_RASET, &[(y0 >> 8) as u8, y0 as u8, (y1 >> 8) as u8, y1 as u8])
        {
            return;
        }
        unsafe { *self.cmd_buf = CMD_RAMWR };
        if !self.start(false, self.cmd_buf, 1, true) {
            return;
        }
        // The pixels follow RAMWR in strips, CS held low until the last one.
        let bpp = bpp(self.panel);
        let rows_per = (self.strip_bytes as i32 / bpp) / w;
        let mut bi = 0;
        let mut r = 0;
        let mut n = h.min(rows_per);
        stage(1);
        self.fill_strip(bi, x, y, w, r, n);
        loop {
            let last = r + n >= h;
            let len = (n * w * bpp) as usize;
            stage(2);
            if !self.start(true, self.dma[bi] as *const u8, len, !last) {
                return;
            }
            let sent_at = unsafe { esp_timer_get_time() };
            if last {
                // asleep for the whole ticks left, `finish` waits out the rest
                let left = len as i64 * 8 / self.mhz - unsafe { esp_timer_get_time() - sent_at };
                if left >= 1000 {
                    unsafe { vTaskDelay(ms_to_ticks((left / 1000) as u32)) };
                }
                break;
            }
            // fill the other strip while this one goes out
            let next_r = r + n;
            let next_n = (h - next_r).min(rows_per);
            bi = (bi + 1) % NBUF;
            stage(1);
            self.fill_strip(bi, x, y, w, next_r, next_n);
            r = next_r;
            n = next_n;
            // Sleep while the strip is on the wire (0.8 ms ST7789 at 80 MHz, 6 ms ILI9488 at
            // 15 MHz) instead of spinning in polling_end; whole ticks only, so never too long.
            if len >= self.strip_bytes / 2 {
                let left = len as i64 * 8 / self.mhz - unsafe { esp_timer_get_time() - sent_at };
                unsafe { vTaskDelay(ms_to_ticks((left / 1000).max(1) as u32)) };
            }
        }
        stage(3);
        self.finish();
    }
}
