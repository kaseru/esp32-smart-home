//! ST7789 240x240 over SPI (esp_lcd) with a PSRAM framebuffer.
//!
//! The framebuffer is RGB565 byte-swapped; `flush` copies a rectangle into two internal-RAM
//! DMA strip buffers (ping-pong) and queues them to the panel.

use core::ffi::c_void;
use core::ptr;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, TryLockError};
use std::time::Duration;

use esp_idf_svc::sys::*;

use crate::board::*;
use crate::gfx::Canvas;

/// Rows per DMA strip; 2 strips live in internal RAM (2 x 240 x 16 x 2 = 15 KB).
const STRIP_ROWS: i32 = 16;
const NBUF: usize = 2;
const STRIP_BYTES: usize = (LCD_W * STRIP_ROWS * 2) as usize;

pub struct Screen {
    fb: Vec<u16>,
    panel: esp_lcd_panel_handle_t,
    dma: [*mut u16; NBUF],
    /// Counting semaphore: DMA strip buffers available.
    free: QueueHandle_t,
}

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
    "gửi lệnh SPI (esp_lcd_panel_draw_bitmap)",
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
            Ok(s) => s.as_ref().map(|s| s.fb.clone()),
            Err(TryLockError::Poisoned(p)) => p.into_inner().as_ref().map(|s| s.fb.clone()),
            Err(TryLockError::WouldBlock) => {
                log::warn!("lcd: screenshot timed out, screen locked by a stuck draw");
                None
            }
        },
    };
    let px = px?;
    let (w, h) = (LCD_W as u32, LCD_H as u32);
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
    // the framebuffer holds byte-swapped RGB565; BMP wants it little-endian
    for p in px {
        b.extend_from_slice(&p.to_be_bytes());
    }
    Some(b)
}

unsafe extern "C" fn on_trans_done(
    _io: esp_lcd_panel_io_handle_t,
    _e: *mut esp_lcd_panel_io_event_data_t,
    ctx: *mut c_void,
) -> bool {
    let mut woken: BaseType_t = 0;
    xQueueGiveFromISR(ctx as QueueHandle_t, &mut woken);
    woken != 0
}

/// A strip takes < 2 ms on the wire; waiting longer means a transfer-done was lost. Never wait
/// forever: that would freeze every thread that draws (the screen stays on the last picture).
const SEM_WAIT_MS: u32 = 500;

fn sem_take(q: QueueHandle_t) -> bool {
    let ticks = (SEM_WAIT_MS * configTICK_RATE_HZ / 1000).max(1);
    unsafe { xQueueSemaphoreTake(q, ticks) != 0 }
}

fn sem_give(q: QueueHandle_t) {
    unsafe { xQueueGenericSend(q, ptr::null(), 0, 0 /* queueSEND_TO_BACK */) };
}

pub fn backlight(percent: u8) {
    let p = percent.min(100) as u32;
    unsafe {
        ledc_set_duty(ledc_mode_t_LEDC_LOW_SPEED_MODE, ledc_channel_t_LEDC_CHANNEL_0, 1023 * p / 100);
        ledc_update_duty(ledc_mode_t_LEDC_LOW_SPEED_MODE, ledc_channel_t_LEDC_CHANNEL_0);
    }
}

pub fn init() -> Result<(), EspError> {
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
            gpio_num: PIN_LCD_BL,
            speed_mode: ledc_mode_t_LEDC_LOW_SPEED_MODE,
            channel: ledc_channel_t_LEDC_CHANNEL_0,
            timer_sel: ledc_timer_t_LEDC_TIMER_0,
            duty: 0,
            ..Default::default()
        };
        esp!(ledc_channel_config(&ch))?;

        let mut bus: spi_bus_config_t = Default::default();
        bus.__bindgen_anon_1.mosi_io_num = PIN_LCD_MOSI;
        bus.__bindgen_anon_2.miso_io_num = -1;
        bus.sclk_io_num = PIN_LCD_SCLK;
        bus.__bindgen_anon_3.quadwp_io_num = -1;
        bus.__bindgen_anon_4.quadhd_io_num = -1;
        bus.data4_io_num = -1;
        bus.data5_io_num = -1;
        bus.data6_io_num = -1;
        bus.data7_io_num = -1;
        bus.max_transfer_sz = STRIP_BYTES as i32;
        esp!(spi_bus_initialize(spi_host_device_t_SPI3_HOST, &bus, spi_common_dma_t_SPI_DMA_CH_AUTO))?;

        let free = xQueueCreateCountingSemaphore(NBUF as u32, NBUF as u32);
        assert!(!free.is_null());

        let mut io: esp_lcd_panel_io_handle_t = ptr::null_mut();
        let io_cfg = esp_lcd_panel_io_spi_config_t {
            cs_gpio_num: PIN_LCD_CS,
            dc_gpio_num: PIN_LCD_DC,
            spi_mode: 3,
            pclk_hz: 80 * 1000 * 1000,
            trans_queue_depth: NBUF + 2,
            on_color_trans_done: Some(on_trans_done),
            user_ctx: free as *mut c_void,
            lcd_cmd_bits: 8,
            lcd_param_bits: 8,
            ..Default::default()
        };
        esp!(esp_lcd_new_panel_io_spi(
            spi_host_device_t_SPI3_HOST as esp_lcd_spi_bus_handle_t,
            &io_cfg,
            &mut io
        ))?;

        let mut pcfg: esp_lcd_panel_dev_config_t = Default::default();
        pcfg.reset_gpio_num = PIN_LCD_RST;
        pcfg.__bindgen_anon_1.rgb_ele_order = lcd_rgb_element_order_t_LCD_RGB_ELEMENT_ORDER_RGB;
        pcfg.bits_per_pixel = 16;
        let mut panel: esp_lcd_panel_handle_t = ptr::null_mut();
        esp!(esp_lcd_new_panel_st7789(io, &pcfg, &mut panel))?;
        esp!(esp_lcd_panel_reset(panel))?;
        esp!(esp_lcd_panel_init(panel))?;
        esp!(esp_lcd_panel_invert_color(panel, true))?;
        esp!(esp_lcd_panel_disp_on_off(panel, true))?;

        let mut dma = [ptr::null_mut(); NBUF];
        for d in dma.iter_mut() {
            *d = heap_caps_malloc(STRIP_BYTES, MALLOC_CAP_DMA | MALLOC_CAP_INTERNAL) as *mut u16;
            assert!(!d.is_null());
        }
        // > CONFIG_SPIRAM_MALLOC_ALWAYSINTERNAL, so this lands in PSRAM.
        let fb = vec![0u16; (LCD_W * LCD_H) as usize];
        let mut s = Screen { fb, panel, dma, free };
        s.flush_all();
        *SCREEN.lock().unwrap() = Some(s);
    }
    log::info!("ST7789 {}x{} ready", LCD_W, LCD_H);
    Ok(())
}

impl Screen {
    /// Rotate the picture by `rot` x 90° and redraw. The 240x240 glass is the part of the
    /// controller's 240x320 RAM that starts at row 0, so whenever the 320-long axis (rows, MY)
    /// runs backwards the picture is 80 pixels in: that offset goes on x when x/y are swapped.
    pub fn set_rotation(&mut self, rot: u8) {
        let (swap, mx, my) = match rot {
            1 => (true, true, false),
            2 => (false, true, true),
            3 => (true, false, true),
            _ => (false, false, false),
        };
        let gap = if my { 80 } else { 0 };
        stage(4);
        unsafe {
            esp_lcd_panel_swap_xy(self.panel, swap);
            esp_lcd_panel_mirror(self.panel, mx, my);
            if swap { esp_lcd_panel_set_gap(self.panel, gap, 0) } else { esp_lcd_panel_set_gap(self.panel, 0, gap) };
        }
        self.flush_all();
    }

    pub fn canvas(&mut self) -> Canvas<'_> {
        Canvas { px: &mut self.fb }
    }

    /// Raw framebuffer access (row-major, LCD_W stride).
    pub fn fb(&mut self) -> &mut [u16] {
        &mut self.fb
    }

    pub fn flush_all(&mut self) {
        self.flush(0, 0, LCD_W, LCD_H);
    }

    /// Push a rectangle of the framebuffer to the panel (blocks until transferred).
    pub fn flush(&mut self, mut x: i32, mut y: i32, mut w: i32, mut h: i32) {
        if x < 0 {
            w += x;
            x = 0;
        }
        if y < 0 {
            h += y;
            y = 0;
        }
        w = w.min(LCD_W - x);
        h = h.min(LCD_H - y);
        if w <= 0 || h <= 0 {
            return;
        }
        let rows_per = (LCD_W * STRIP_ROWS) / w;
        let mut bi = 0;
        let mut r = 0;
        while r < h {
            let n = (h - r).min(rows_per);
            stage(1);
            if !sem_take(self.free) {
                log::warn!("lcd: DMA strip not released after {SEM_WAIT_MS} ms");
            }
            let dst = self.dma[bi];
            for k in 0..n {
                let src = ((y + r + k) * LCD_W + x) as usize;
                unsafe {
                    ptr::copy_nonoverlapping(self.fb.as_ptr().add(src), dst.add((k * w) as usize), w as usize);
                }
            }
            stage(2);
            let e = unsafe { esp_lcd_panel_draw_bitmap(self.panel, x, y + r, x + w, y + r + n, dst as *const c_void) };
            if e != ESP_OK {
                // nothing was queued, so no transfer-done will hand this strip back
                log::warn!("lcd: draw_bitmap failed ({e})");
                sem_give(self.free);
            }
            bi = (bi + 1) % NBUF;
            r += n;
        }
        stage(3);
        // Wait until every strip has gone out, then hand the tokens back (a give beyond the
        // count of NBUF is refused, so a lost token can't leave the count short or too high).
        for _ in 0..NBUF {
            if !sem_take(self.free) {
                log::warn!("lcd: flush not finished after {SEM_WAIT_MS} ms");
            }
        }
        for _ in 0..NBUF {
            sem_give(self.free);
        }
        if SHOT_REQ.swap(false, Ordering::AcqRel) {
            *SHOT.lock().unwrap_or_else(|e| e.into_inner()) = Some(self.fb.clone());
            SHOT_CV.notify_all();
        }
        stage(0);
    }
}
