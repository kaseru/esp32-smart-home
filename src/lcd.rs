//! ST7789 240x240 over SPI (esp_lcd) with a PSRAM framebuffer.
//!
//! The framebuffer is RGB565 byte-swapped; `flush` copies a rectangle into two internal-RAM
//! DMA strip buffers (ping-pong) and queues them to the panel.

use core::ffi::c_void;
use core::ptr;
use std::sync::Mutex;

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

/// Run `f` with exclusive access to the screen (framebuffer + panel).
pub fn with<R>(f: impl FnOnce(&mut Screen) -> R) -> R {
    let mut g = SCREEN.lock().unwrap();
    f(g.as_mut().expect("lcd::init not called"))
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

fn sem_take(q: QueueHandle_t) {
    unsafe { xQueueSemaphoreTake(q, TickType_t::MAX) };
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
            sem_take(self.free);
            let dst = self.dma[bi];
            for k in 0..n {
                let src = ((y + r + k) * LCD_W + x) as usize;
                unsafe {
                    ptr::copy_nonoverlapping(self.fb.as_ptr().add(src), dst.add((k * w) as usize), w as usize);
                }
            }
            unsafe {
                esp_lcd_panel_draw_bitmap(self.panel, x, y + r, x + w, y + r + n, dst as *const c_void);
            }
            bi = (bi + 1) % NBUF;
            r += n;
        }
        // Wait until every strip has gone out, then hand the tokens back.
        for _ in 0..NBUF {
            sem_take(self.free);
        }
        for _ in 0..NBUF {
            sem_give(self.free);
        }
    }
}
