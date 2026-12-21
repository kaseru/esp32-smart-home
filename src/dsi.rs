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
    /// The DPI framebuffer (PSRAM, RGB565 little-endian, W x H), read by DMA all the time; it is
    /// also lcd's drawing buffer.
    fb: *mut u16,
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

        let mut d = Dsi { io: io.cast(), fb: core::ptr::null_mut() };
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
        pc.dpi_clock_freq_mhz = 52.0;
        pc.pixel_format = lcd_color_rgb_pixel_format_t_LCD_COLOR_PIXEL_FORMAT_RGB565;
        pc.num_fbs = 1;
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
        let mut fb: *mut c_void = core::ptr::null_mut();
        esp!(esp_lcd_dpi_panel_get_frame_buffer(panel, 1, &mut fb))?;
        // black before the video stream starts, so no PSRAM garbage shows
        core::ptr::write_bytes(fb as *mut u8, 0, (W * H * 2) as usize);
        esp_cache_msync(fb, (W * H * 2) as usize, MSYNC_C2M_UNALIGNED);
        esp!(esp_lcd_panel_init(panel))?; // starts the DPI stream
        d.fb = fb.cast();
        d.cmd(0x29, &[]); // display on
        ms(20);
        IO.store(io.cast(), core::sync::atomic::Ordering::Relaxed);
        if esp_register_shutdown_handler(Some(on_restart)) != ESP_OK {
            log::warn!("dsi: no shutdown handler, the panel will flash on reboot");
        }
        log::warn!("dsi: JD9165 {W}x{H} on, 2 lanes 750 Mbps, pixel clock 52 MHz");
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

    /// The DPI framebuffer itself (W x H, native-endian RGB565, PSRAM): lcd draws straight into
    /// it, so no second 1.2 MB buffer and no copy per frame. Null when the panel did not start.
    pub fn fb_ptr(&self) -> *mut u16 {
        self.fb
    }

    /// Write rectangle (x, y, w, h) (already clipped) back from the cache, so the DMA sees it.
    pub fn sync(&mut self, x: i32, y: i32, w: i32, h: i32) {
        if self.fb.is_null() || w <= 0 || h <= 0 {
            return;
        }
        #[cfg(esp32p4)]
        unsafe {
            let start = self.fb.add(y as usize * W as usize + x as usize);
            let len = ((h as usize - 1) * W as usize + w as usize) * 2;
            esp_cache_msync(start.cast(), len, MSYNC_C2M_UNALIGNED);
        }
        #[cfg(not(esp32p4))]
        let _ = (x, y);
    }
}
