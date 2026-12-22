//! 7" MIPI-DSI panel of the Guition JC1060P470C (ESP32-P4): JD9165, 1024x600, 2 lanes, RGB565 video mode
//! (plans/P4_7INCH_PLAN.md stage 3). Only built into the P4 firmware; on the S3 `init` always fails.
//!
//! esp_lcd does the DSI work (there is no other way to drive DSI): commands go over the DBI interface in
//! low-power mode, then the DPI panel streams its PSRAM framebuffer to the glass by DMA, by itself, forever.
//! `push` copies a rectangle of our own framebuffer (byte-swapped RGB565, like the SPI panels) into it and
//! writes the cache back. Nothing here waits without a time limit: esp_lcd's command writes are polled.
//!
//! The values come from ESPHome's `JC1060P470-V2` model (taken from Guition's JC1060P470C_I_W_Y package).
//! Its init table matches, byte for byte, the one in the firmware this board was sold with (flash dump of
//! 21/12/2026, ~/esp/backup/jc1060p470c-vendor-full.bin: gamma `3F 25 27 35 1D 1B...` at 0x40c00c).

use core::ffi::c_void;

use esp_idf_svc::sys::*;

pub const W: i32 = 1024;
pub const H: i32 = 600;

/// Panel reset (FPC pin 4 on the schematic, per ESPHome's V2 model).
#[cfg(esp32p4)]
const PIN_RST: i32 = 0;
/// Backlight (PWM, active high), used through board::Hw::lcd_bl.
pub const PIN_BL: i32 = 23;

/// JD9165 V2 vendor init: page select (0x30) + panel registers, then sleep out. (cmd, params, delay ms)
#[cfg(esp32p4)]
const INIT: &[(u8, &[u8], u32)] = &[
    (0x30, &[0x00], 0),
    (0xF7, &[0x49, 0x61, 0x02, 0x00], 0),
    (0x30, &[0x01], 0),
    (0x04, &[0x0C], 0),
    (0x05, &[0x08], 0),
    (0x0B, &[0x11], 0),
    (0x20, &[0x04], 0),
    (0x1F, &[0x05], 0),
    (0x23, &[0x38], 0),
    (0x28, &[0x18], 0),
    (0x29, &[0x29], 0),
    (0x2A, &[0x01], 0),
    (0x2B, &[0x29], 0),
    (0x2C, &[0x01], 0),
    (0x30, &[0x02], 0),
    (0x00, &[0x05], 0),
    (0x01, &[0x22], 0),
    (0x02, &[0x08], 0),
    (0x03, &[0x12], 0),
    (0x04, &[0x16], 0),
    (0x05, &[0x64], 0),
    (0x06, &[0x00], 0),
    (0x07, &[0x00], 0),
    (0x08, &[0x78], 0),
    (0x09, &[0x00], 0),
    (0x0A, &[0x04], 0),
    (0x0B, &[0x16, 0x17, 0x0B, 0x0D, 0x0D, 0x0D, 0x11, 0x10, 0x07, 0x07, 0x09], 0),
    (0x0C, &[0x09, 0x1E, 0x1E, 0x1C, 0x1C, 0x0D, 0x0D, 0x0D, 0x0D, 0x0D, 0x0D], 0),
    (0x0D, &[0x0A, 0x05, 0x0B, 0x0D, 0x0D, 0x0D, 0x11, 0x10, 0x06, 0x06, 0x08], 0),
    (0x0E, &[0x08, 0x1F, 0x1F, 0x1D, 0x1D, 0x0D, 0x0D, 0x0D, 0x0D, 0x0D, 0x0D], 0),
    (0x0F, &[0x0A, 0x05, 0x0D, 0x0B, 0x0D, 0x0D, 0x11, 0x10, 0x1D, 0x1D, 0x1F], 0),
    (0x10, &[0x1F, 0x08, 0x08, 0x06, 0x06, 0x0D, 0x0D, 0x0D, 0x0D, 0x0D, 0x0D], 0),
    (0x11, &[0x16, 0x17, 0x0D, 0x0B, 0x0D, 0x0D, 0x11, 0x10, 0x1C, 0x1C, 0x1E], 0),
    (0x12, &[0x1E, 0x09, 0x09, 0x07, 0x07, 0x0D, 0x0D, 0x0D, 0x0D, 0x0D, 0x0D], 0),
    (0x13, &[0x00, 0x00, 0x00, 0x00], 0),
    (0x14, &[0x00, 0x00, 0x41, 0x41], 0),
    (0x15, &[0x00, 0x00, 0x00, 0x00], 0),
    (0x17, &[0x00], 0),
    (0x18, &[0x85], 0),
    (0x19, &[0x06, 0x09], 0),
    (0x1A, &[0x05, 0x08], 0),
    (0x1B, &[0x0A, 0x04], 0),
    (0x26, &[0x00], 0),
    (0x27, &[0x00], 0),
    (0x30, &[0x06], 0),
    (0x12, &[0x3F, 0x25, 0x27, 0x35, 0x1D, 0x1B, 0x1B, 0x1A, 0x18, 0x0A, 0x2A, 0x21, 0x19, 0x30], 0),
    (0x13, &[0x3F, 0x26, 0x27, 0x35, 0x1E, 0x1C, 0x1C, 0x1A, 0x18, 0x0B, 0x2A, 0x21, 0x19, 0x30], 0),
    (0x30, &[0x0A], 0),
    (0x02, &[0x4F], 0),
    (0x0B, &[0x40], 0),
    (0x30, &[0x0D], 0),
    (0x0D, &[0x04], 0),
    (0x10, &[0x05], 0),
    (0x11, &[0x0C], 0),
    (0x12, &[0x05], 0),
    (0x13, &[0x0C], 0),
    (0x30, &[0x00], 0),
    (0x11, &[], 120), // sleep out
];

/// The running panel. Raw esp_lcd handles: only touched under lcd's SCREEN mutex.
pub struct Dsi {
    io: *mut c_void,
    /// The two DPI framebuffers (PSRAM, RGB565 little-endian, W x H). `front` is read by DMA all the
    /// time and is also lcd's drawing buffer; whole-screen pictures (video, zoom animation) are drawn
    /// into the other one and swapped in between two frames, so they never tear.
    fbs: [*mut u16; 2],
    front: usize,
    #[cfg(esp32p4)]
    panel: esp_lcd_panel_handle_t,
    /// `fw::FRAMES` right after the last swap: until it moves on, the DMA may still read the old buffer.
    #[cfg(esp32p4)]
    swap_at: Option<u32>,
}

#[cfg(esp32p4)]
extern "C" {
    // esp_mm/include/esp_cache.h (not in esp-idf-sys' bindings)
    fn esp_cache_msync(addr: *mut c_void, size: usize, flags: core::ffi::c_int) -> esp_err_t;
}
#[cfg(esp32p4)]
const MSYNC_C2M_UNALIGNED: core::ffi::c_int = (1 << 2) | (1 << 1);

/// The DBI command handle, for `on_restart` (set once the panel is up).
#[cfg(esp32p4)]
static IO: core::sync::atomic::AtomicPtr<c_void> = core::sync::atomic::AtomicPtr::new(core::ptr::null_mut());

/// Runs inside esp_restart (OTA, reboot from the web, watchdog restart; not a panic and not a reset from
/// esptool): backlight off, then display off + sleep in, so the JD9165 goes dark instead of showing
/// green when the video stream stops.
#[cfg(esp32p4)]
unsafe extern "C" fn on_restart() {
    ledc_stop(ledc_mode_t_LEDC_LOW_SPEED_MODE, ledc_channel_t_LEDC_CHANNEL_0, 0);
    let io: esp_lcd_panel_io_handle_t = IO.load(core::sync::atomic::Ordering::Relaxed).cast();
    if io.is_null() {
        return;
    }
    esp_lcd_panel_io_tx_param(io, 0x28, core::ptr::null(), 0); // display off
    esp_rom_delay_us(20_000);
    esp_lcd_panel_io_tx_param(io, 0x10, core::ptr::null(), 0); // sleep in
    esp_rom_delay_us(60_000); // the panel needs a few frames to blank before the stream dies
}

// ---------------------------------------------------------------- frame watch
//
// The DPI DMA sends one frame and stops; an interrupt at its end starts the next one. When that interrupt
// comes late, the panel gets no picture for a while and the whole screen blinks. Two things held it back:
// the task list of sysmon.rs (interrupts off while it counts stack bytes, every 5 s; v0.7.73 only does it
// for /api/diag), and flash erases (cache off; CONFIG_LCD_DSI_ISR_CACHE_SAFE since v0.7.71). esp_lcd says
// nothing about it (its "underrun" message and the bridge's raw underrun flag both stayed silent through 80
// lost frames), so `on_frame` measures the time between frame ends.

/// Pixel clock (measured: a frame takes 16.4 ms, 61 Hz).
#[cfg(esp32p4)]
const PCLK_MHZ: u32 = 52;
/// One frame with its blanking, us (16412).
#[cfg(esp32p4)]
const FRAME_US: u32 = (W as u32 + 24 + 136 + 160) * (H as u32 + 2 + 21 + 12) / PCLK_MHZ;
/// The next frame started later than the vertical blanking (35 lines, ~900 us) can hide.
#[cfg(esp32p4)]
const LATE_US: u32 = FRAME_US + 800;
/// At least one whole frame missing.
#[cfg(esp32p4)]
const LOST_US: u32 = FRAME_US * 3 / 2;

#[cfg(esp32p4)]
mod fw {
    use core::sync::atomic::AtomicU32;
    /// Written by the interrupt: end of the last frame (us), frames, longest gap since the last check,
    /// gaps over LATE_US, gaps over LOST_US.
    pub static LAST: AtomicU32 = AtomicU32::new(0);
    pub static FRAMES: AtomicU32 = AtomicU32::new(0);
    pub static MAX: AtomicU32 = AtomicU32::new(0);
    pub static LATE: AtomicU32 = AtomicU32::new(0);
    pub static LOST: AtomicU32 = AtomicU32::new(0);
    /// Written by `check_frames`: longest gap since boot.
    pub static MAX_EVER: AtomicU32 = AtomicU32::new(0);
}

/// End of a frame (DMA interrupt). In IRAM and touching nothing in flash: it also runs with the cache off.
#[cfg(esp32p4)]
#[link_section = ".iram1.dsi_on_frame"]
#[inline(never)]
unsafe extern "C" fn on_frame(_: esp_lcd_panel_handle_t, _: *mut esp_lcd_dpi_panel_event_data_t, _: *mut c_void) -> bool {
    use core::sync::atomic::Ordering::Relaxed;
    let now = esp_timer_get_time() as u32;
    let last = fw::LAST.load(Relaxed);
    fw::LAST.store(now, Relaxed);
    fw::FRAMES.fetch_add(1, Relaxed);
    if last != 0 {
        let gap = now.wrapping_sub(last);
        fw::MAX.fetch_max(gap, Relaxed);
        if gap > LOST_US {
            fw::LOST.fetch_add(1, Relaxed);
        } else if gap > LATE_US {
            fw::LATE.fetch_add(1, Relaxed);
        }
    }
    false
}

/// Wait (50 ms at most) until a frame has just started: whatever keeps interrupts off next has ~14 ms before
/// the next frame end needs its interrupt. No-op without a DSI panel.
pub fn wait_frame_start() {
    #[cfg(esp32p4)]
    if DSI_UP.load(core::sync::atomic::Ordering::Relaxed) {
        for _ in 0..50 {
            let now = unsafe { esp_timer_get_time() } as u32;
            if now.wrapping_sub(fw::LAST.load(core::sync::atomic::Ordering::Relaxed)) < 2000 {
                return;
            }
            ms(1);
        }
    }
}

/// Frame counters since boot for /api/diag (null without a DSI panel).
pub fn stats() -> serde_json::Value {
    #[cfg(esp32p4)]
    {
        use core::sync::atomic::Ordering::Relaxed;
        if DSI_UP.load(Relaxed) {
            return serde_json::json!({
                "frames": fw::FRAMES.load(Relaxed),
                "late": fw::LATE.load(Relaxed),
                "lost": fw::LOST.load(Relaxed),
                "max_gap_us": fw::MAX_EVER.load(Relaxed).max(fw::MAX.load(Relaxed)),
                "frame_us": FRAME_US,
            });
        }
    }
    serde_json::Value::Null
}

/// Log missed frames and link errors (sysmon, once a second). At most one frame line per 10 s: a log line
/// is itself a flash write.
pub fn check_frames() {
    #[cfg(esp32p4)]
    {
        use core::sync::atomic::{AtomicU32, Ordering::Relaxed};
        if DSI_UP.load(Relaxed) {
            static WAIT: AtomicU32 = AtomicU32::new(0);
            static SEEN: [AtomicU32; 2] = [AtomicU32::new(0), AtomicU32::new(0)];
            let wait = WAIT.load(Relaxed);
            if wait > 0 {
                WAIT.store(wait - 1, Relaxed);
            } else {
                let now = [fw::LOST.load(Relaxed), fw::LATE.load(Relaxed)];
                let max = fw::MAX.swap(0, Relaxed);
                fw::MAX_EVER.fetch_max(max, Relaxed);
                let old = [0, 1].map(|i| SEEN[i].swap(now[i], Relaxed));
                if now != old {
                    log::warn!(
                        "dsi: screen blinked: {} gaps with lost frames, {} late frames, longest gap {}.{} ms (a frame is {}.{} ms)",
                        now[0] - old[0], now[1] - old[1],
                        max / 1000, max / 100 % 10, FRAME_US / 1000, FRAME_US / 100 % 10
                    );
                    WAIT.store(9, Relaxed);
                }
            }
        }
        // DSI host error flags (read clears them; esp_lcd never reads them): link-level trouble the
        // panel can show as a flash (lost HS sync, ECC / CRC errors, DPI payload FIFO under/overflow)
        if DSI_UP.load(Relaxed) {
            const HOST: usize = 0x500A_0000; // DR_REG_DSI_HOST_BASE
            let st0 = unsafe { core::ptr::read_volatile((HOST + 0xbc) as *const u32) }; // INT_ST0: ack errors, D-PHY errors
            let st1 = unsafe { core::ptr::read_volatile((HOST + 0xc0) as *const u32) }; // INT_ST1: timeouts, ECC/CRC, FIFO
            if st0 != 0 || st1 != 0 {
                let mut what = Vec::new();
                if st0 & 0xFFFF != 0 {
                    what.push("panel ack lỗi");
                }
                if st0 & 0x1F_0000 != 0 {
                    what.push("D-PHY lỗi");
                }
                for (bit, name) in [
                    (0, "hết giờ HS TX"),
                    (1, "hết giờ LP RX"),
                    (2, "ECC 1 bit"),
                    (3, "ECC nhiều bit"),
                    (4, "CRC"),
                    (5, "sai cỡ gói"),
                    (6, "EoTp"),
                    (7, "tràn FIFO DPI"),
                    (8, "tràn FIFO lệnh"),
                    (9, "tràn FIFO dữ liệu lệnh"),
                    (10, "gửi dữ liệu lệnh lỗi"),
                    (11, "đọc FIFO lệnh lỗi"),
                    (12, "nhận dữ liệu lệnh lỗi"),
                    (19, "thiếu dữ liệu DPI"),
                ] {
                    if st1 & (1 << bit) != 0 {
                        what.push(name);
                    }
                }
                log::warn!("dsi: host error st0={st0:#x} st1={st1:#x} ({})", what.join(", "));
            }
        }
    }
}

/// The DSI host is clocked and set up (its registers can be read).
#[cfg(esp32p4)]
static DSI_UP: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

#[cfg(esp32p4)]
fn ms(ms: u32) {
    unsafe { vTaskDelay((ms * configTICK_RATE_HZ / 1000).max(1)) };
}

#[cfg(not(esp32p4))]
pub fn init() -> Result<Dsi, EspError> {
    Err(EspError::from_infallible::<ESP_ERR_NOT_SUPPORTED>())
}

#[cfg(esp32p4)]
pub fn init() -> Result<Dsi, EspError> {
    unsafe {
        // The MIPI D-PHY is powered from the chip's LDO channel 3 at 2.5 V. The handle is kept for good.
        let mut ldo: esp_ldo_channel_handle_t = core::ptr::null_mut();
        let lc = esp_ldo_channel_config_t { chan_id: 3, voltage_mv: 2500, ..Default::default() };
        esp!(esp_ldo_acquire_channel(&lc, &mut ldo))?;

        let mut bc: esp_lcd_dsi_bus_config_t = core::mem::zeroed();
        bc.bus_id = 0;
        bc.num_data_lanes = 2;
        bc.phy_clk_src = soc_periph_mipi_dsi_phy_pllref_clk_src_t_MIPI_DSI_PHY_PLLREF_CLK_SRC_DEFAULT;
        bc.lane_bit_rate_mbps = 750.0;
        let mut bus: esp_lcd_dsi_bus_handle_t = core::ptr::null_mut();
        esp!(esp_lcd_new_dsi_bus(&bc, &mut bus))?;

        let ioc = esp_lcd_dbi_io_config_t { virtual_channel: 0, lcd_cmd_bits: 8, lcd_param_bits: 8 };
        let mut io: esp_lcd_panel_io_handle_t = core::ptr::null_mut();
        esp!(esp_lcd_new_panel_io_dbi(bus, &ioc, &mut io))?;

        let rst = gpio_config_t { pin_bit_mask: 1u64 << PIN_RST, mode: gpio_mode_t_GPIO_MODE_OUTPUT, ..Default::default() };
        esp!(gpio_config(&rst))?;
        // same pulse as Espressif's esp_lcd_jd9165 driver
        gpio_set_level(PIN_RST, 1);
        ms(5);
        gpio_set_level(PIN_RST, 0);
        ms(10);
        gpio_set_level(PIN_RST, 1);
        ms(120);

        let mut d = Dsi { io: io.cast(), fbs: [core::ptr::null_mut(); 2], front: 0, panel: core::ptr::null_mut(), swap_at: None };
        // pixel order RGB, 16-bit pixels (the DPI side sets the real format; this keeps the chip consistent)
        d.cmd(0x36, &[0x00]);
        d.cmd(0x3A, &[0x55]);
        for (c, p, wait) in INIT {
            if !d.cmd(*c, p) {
                log::error!("dsi: init command 0x{c:02X} failed");
            }
            if *wait > 0 {
                ms(*wait);
            }
        }

        let mut pc: esp_lcd_dpi_panel_config_t = core::mem::zeroed();
        pc.virtual_channel = 0;
        pc.dpi_clk_src = soc_periph_mipi_dsi_dpi_clk_src_t_MIPI_DSI_DPI_CLK_SRC_DEFAULT;
        pc.dpi_clock_freq_mhz = PCLK_MHZ as f32;
        pc.pixel_format = lcd_color_rgb_pixel_format_t_LCD_COLOR_PIXEL_FORMAT_RGB565;
        pc.num_fbs = 2;
        // Low-power entry in the blanking stays ON: with disable_lp the JD9165 shows a skewed,
        // torn picture (tried v0.7.65 against an occasional whole-screen blink).
        pc.video_timing = esp_lcd_video_timing_t {
            h_size: W as u32,
            v_size: H as u32,
            hsync_pulse_width: 24,
            hsync_back_porch: 136,
            hsync_front_porch: 160,
            vsync_pulse_width: 2,
            vsync_back_porch: 21,
            vsync_front_porch: 12,
        };
        let mut panel: esp_lcd_panel_handle_t = core::ptr::null_mut();
        esp!(esp_lcd_new_panel_dpi(bus, &pc, &mut panel))?;
        let (mut fb, mut fb2): (*mut c_void, *mut c_void) = (core::ptr::null_mut(), core::ptr::null_mut());
        esp!(esp_lcd_dpi_panel_get_frame_buffer(panel, 2, &mut fb, &mut fb2))?;
        // black before the video stream starts, so no PSRAM garbage shows
        for b in [fb, fb2] {
            core::ptr::write_bytes(b as *mut u8, 0, (W * H * 2) as usize);
            esp_cache_msync(b, (W * H * 2) as usize, MSYNC_C2M_UNALIGNED);
        }
        esp!(esp_lcd_panel_init(panel))?; // starts the DPI stream
        // host error flags left over from the init commands: read (clears), report once, then watch
        let st1 = core::ptr::read_volatile(0x500A_00c0 as *const u32);
        let st0 = core::ptr::read_volatile(0x500A_00bc as *const u32);
        log::info!("dsi: host error flags after init st0={st0:#x} st1={st1:#x}");
        DSI_UP.store(true, core::sync::atomic::Ordering::Relaxed);
        // frame watch (see above)
        let mut cb: esp_lcd_dpi_panel_event_callbacks_t = core::mem::zeroed();
        cb.__bindgen_anon_1.on_frame_buf_complete = Some(on_frame);
        if esp_lcd_dpi_panel_register_event_callbacks(panel, &cb, core::ptr::null_mut()) != ESP_OK {
            log::error!("dsi: no frame watch");
        }
        d.fbs = [fb.cast(), fb2.cast()];
        d.panel = panel;
        d.cmd(0x29, &[]); // display on
        ms(20);
        IO.store(io.cast(), core::sync::atomic::Ordering::Relaxed);
        if esp_register_shutdown_handler(Some(on_restart)) != ESP_OK {
            log::warn!("dsi: no shutdown handler, the panel will flash on reboot");
        }
        log::warn!("dsi: JD9165 {W}x{H} on, 2 lanes 750 Mbps, pixel clock {PCLK_MHZ} MHz");
        Ok(d)
    }
}

impl Dsi {
    /// One DCS / generic command with its parameters (low-power mode). False = esp_lcd refused it.
    pub fn cmd(&mut self, c: u8, params: &[u8]) -> bool {
        #[cfg(esp32p4)]
        unsafe {
            let p = if params.is_empty() { core::ptr::null() } else { params.as_ptr().cast() };
            esp_lcd_panel_io_tx_param(self.io.cast(), c as i32, p, params.len()) == ESP_OK
        }
        #[cfg(not(esp32p4))]
        {
            let _ = (c, params, self.io);
            false
        }
    }

    /// The framebuffer on the glass (W x H, native-endian RGB565, PSRAM): lcd draws straight into
    /// it, no copy per frame. Null when the panel did not start.
    pub fn fb_ptr(&self) -> *mut u16 {
        self.fbs[self.front]
    }

    /// The hidden framebuffer, once the DMA has let go of it (at most one frame after a swap).
    pub fn back_ptr(&mut self) -> *mut u16 {
        #[cfg(esp32p4)]
        if let Some(at) = self.swap_at.take() {
            for _ in 0..50 {
                if fw::FRAMES.load(core::sync::atomic::Ordering::Relaxed) != at {
                    break;
                }
                ms(1);
            }
        }
        self.fbs[1 - self.front]
    }

    /// Show the hidden framebuffer from the next frame on; the old one becomes the hidden one.
    pub fn swap(&mut self) {
        self.front = 1 - self.front;
        #[cfg(esp32p4)]
        unsafe {
            // a pointer inside a framebuffer: esp_lcd writes the cache back and switches to it
            let r = esp_lcd_panel_draw_bitmap(self.panel, 0, 0, W, H, self.fbs[self.front].cast());
            if r != ESP_OK {
                log::error!("dsi: framebuffer swap failed ({r})");
            }
            // read after the switch: the next frame end is sure to take the new buffer
            self.swap_at = Some(fw::FRAMES.load(core::sync::atomic::Ordering::Relaxed));
        }
    }

    /// Write rectangle (x, y, w, h) (already clipped) back from the cache, so the DMA sees it.
    pub fn sync(&mut self, x: i32, y: i32, w: i32, h: i32) {
        if self.fb_ptr().is_null() || w <= 0 || h <= 0 {
            return;
        }
        #[cfg(esp32p4)]
        unsafe {
            let start = self.fb_ptr().add(y as usize * W as usize + x as usize);
            let len = ((h as usize - 1) * W as usize + w as usize) * 2;
            esp_cache_msync(start.cast(), len, MSYNC_C2M_UNALIGNED);
        }
        #[cfg(not(esp32p4))]
        let _ = (x, y);
    }
}

// ---------------------------------------------------------------- strips

/// Writes whole rows into a framebuffer without the CPU touching PSRAM: a strip is composed in internal
/// RAM while the DMA copies the one before it. Measured for the zoom animation: writing the rows with the
/// CPU took 43 ms per picture (v0.7.80 test build).
/// Holds 32 KB of internal RAM, so it only lives as long as an animation.
pub struct Strips {
    buf: [*mut u16; 2],
    #[cfg(esp32p4)]
    mcp: *mut c_void,
    /// Copies finished (counted by the DMA interrupt).
    #[cfg(esp32p4)]
    done: Box<core::sync::atomic::AtomicU32>,
}

// The buffers and the DMA channel belong to one `Strips`.
unsafe impl Send for Strips {}

/// Rows per strip: both strips (32 KB) stay inside the CPU's 64 KB data cache.
#[cfg(esp32p4)]
const STRIP_ROWS: usize = 8;

#[cfg(esp32p4)]
mod mcp {
    use super::*;
    /// esp_hw_support/include/esp_async_memcpy.h (not in esp-idf-sys' bindings)
    #[repr(C)]
    pub struct Config {
        pub backlog: u32,
        pub sram_trans_align: usize,
        pub dma_burst_size: usize,
        pub flags: u32,
    }
    pub type Done = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> bool;
    extern "C" {
        pub fn esp_async_memcpy_install_gdma_axi(c: *const Config, mcp: *mut *mut c_void) -> esp_err_t;
        pub fn esp_async_memcpy_uninstall(mcp: *mut c_void) -> esp_err_t;
        pub fn esp_async_memcpy(mcp: *mut c_void, dst: *mut c_void, src: *mut c_void, n: usize, cb: Option<Done>, arg: *mut c_void) -> esp_err_t;
    }
    #[link_section = ".iram1.dsi_on_copied"]
    #[inline(never)]
    pub unsafe extern "C" fn on_copied(_: *mut c_void, _: *mut c_void, done: *mut c_void) -> bool {
        (*(done as *const core::sync::atomic::AtomicU32)).fetch_add(1, core::sync::atomic::Ordering::Release);
        false
    }
}

impl Strips {
    #[cfg(not(esp32p4))]
    pub fn new() -> Option<Strips> {
        None
    }

    #[cfg(esp32p4)]
    pub fn new() -> Option<Strips> {
        let mut s = Strips { buf: [core::ptr::null_mut(); 2], mcp: core::ptr::null_mut(), done: Default::default() };
        for b in s.buf.iter_mut() {
            *b = unsafe { heap_caps_aligned_alloc(64, STRIP_ROWS * W as usize * 2, MALLOC_CAP_DMA | MALLOC_CAP_INTERNAL) }.cast();
            if b.is_null() {
                return None; // Drop frees what there is
            }
        }
        let c = mcp::Config { backlog: 2, sram_trans_align: 0, dma_burst_size: 64, flags: 0 };
        let r = unsafe { mcp::esp_async_memcpy_install_gdma_axi(&c, &mut s.mcp) };
        if r != ESP_OK {
            log::warn!("dsi: no DMA for the animation ({r})");
            return None;
        }
        Some(s)
    }

    /// Fill rows `y0..y1` of `fb` (rows of `w` pixels): `paint(first row, strip)` draws whole rows.
    #[cfg(not(esp32p4))]
    pub fn write(&mut self, _: &mut [u16], _: usize, _: usize, _: usize, _: impl FnMut(usize, &mut [u16])) {
        let _ = self.buf;
    }

    /// Fill rows `y0..y1` of `fb` (rows of `w` pixels): `paint(first row, strip)` draws whole rows.
    #[cfg(esp32p4)]
    pub fn write(&mut self, fb: &mut [u16], w: usize, y0: usize, y1: usize, mut paint: impl FnMut(usize, &mut [u16])) {
        use core::sync::atomic::Ordering::Acquire;
        assert!(w <= W as usize && y1 * w <= fb.len());
        let done: &core::sync::atomic::AtomicU32 = &self.done;
        let start = done.load(Acquire);
        let mut sent = 0u32;
        // a strip takes ~0.2 ms; the limit only keeps a dead DMA from hanging the panel
        let wait = |n: u32| {
            let t0 = unsafe { esp_timer_get_time() };
            while (done.load(Acquire).wrapping_sub(start) as i32) < n as i32 {
                if unsafe { esp_timer_get_time() } - t0 > 50_000 {
                    log::error!("dsi: strip copy did not finish");
                    return;
                }
                core::hint::spin_loop();
            }
        };
        let mut y = y0;
        while y < y1 {
            let n = STRIP_ROWS.min(y1 - y) * w;
            // the strip sent two rounds ago must be out before its buffer is drawn on again
            wait(sent.saturating_sub(1));
            let src = self.buf[sent as usize % 2];
            // SAFETY: n <= STRIP_ROWS * W pixels were allocated, and the DMA is done with them
            paint(y, unsafe { core::slice::from_raw_parts_mut(src, n) });
            let dst = fb[y * w..][..n].as_mut_ptr();
            if unsafe { mcp::esp_async_memcpy(self.mcp, dst.cast(), src.cast(), n * 2, Some(mcp::on_copied), done as *const _ as *mut c_void) } == ESP_OK {
                sent += 1;
            }
            y += STRIP_ROWS;
        }
        wait(sent);
        // forget what the cache still holds of these rows (clean: `swap` wrote everything back)
        unsafe { esp_cache_msync(fb[y0 * w..].as_mut_ptr().cast(), (y1 - y0) * w * 2, 1 << 3 /* memory to cache */) };
    }
}

impl Drop for Strips {
    fn drop(&mut self) {
        unsafe {
            #[cfg(esp32p4)]
            if !self.mcp.is_null() {
                mcp::esp_async_memcpy_uninstall(self.mcp);
            }
            for b in self.buf {
                heap_caps_free(b.cast());
            }
        }
    }
}
