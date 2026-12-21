//! Hardware description, read once at boot from NVS ("app"/"hw") before any pin is touched.
//!
//! One firmware runs on two kinds of board:
//! - `zc154`: zhengchen-1.54tft-wifi (xiaozhi board): ST7789 240x240, 3 buttons, battery, power latch.
//! - `s3_35`: any ESP32-S3 (N16R8) + 3.5" SPI module ILI9488 480x320 with XPT2046 resistive touch.
//! - `p4_7`: Guition JC1060P470C, ESP32-P4 + 7" MIPI-DSI JD9165 1024x600 + GT911 (P4 build only,
//!   plans/P4_7INCH_PLAN.md). No pin is configurable: the board is fixed.
//!
//! Nothing saved = `zc154` on the S3 build (fixed pins, so panels already in use keep working after OTA),
//! `p4_7` on the P4 build. A board of the other chip is never accepted.

use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Panel {
    /// 240x240, RGB565.
    St7789,
    /// 480x320 landscape, RGB666 (18-bit) over SPI.
    Ili9488,
    /// 7" MIPI-DSI JD9165 1024x600 (P4, src/dsi.rs).
    Dsi,
}

/// Boards of the chip this firmware is built for (the first one is the default).
#[cfg(not(esp32p4))]
pub const BOARDS: &[&str] = &["zc154", "s3_35"];
#[cfg(esp32p4)]
pub const BOARDS: &[&str] = &["p4_7"];

/// Widest screen supported (for fixed-size scratch arrays).
pub const MAX_W: usize = 480;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hw {
    /// "zc154", "s3_35" (S3 build) or "p4_7" (P4 build).
    pub board: String,
    pub lcd_sclk: i32,
    pub lcd_mosi: i32,
    pub lcd_cs: i32,
    pub lcd_dc: i32,
    pub lcd_rst: i32,
    pub lcd_bl: i32,
    /// SPI clock of the panel, MHz.
    pub spi_mhz: u8,
    /// Panel wants BGR instead of RGB (red and blue swapped otherwise).
    pub bgr: bool,
    /// Panel needs colour inversion on.
    pub invert: bool,
    /// XPT2046 touch, bit-banged; -1 = no touch.
    pub t_clk: i32,
    pub t_cs: i32,
    pub t_din: i32,
    pub t_do: i32,
    /// Pen interrupt (low while touched); -1 = poll pressure only.
    pub t_irq: i32,
    /// Left / middle / right buttons, active low; -1 = not fitted.
    pub btn: [i32; 3],
    /// Must be driven high or the board powers off on battery; -1 = none.
    pub pwr_latch: i32,
    /// High while charging; -1 = none.
    pub charging: i32,
    /// Battery voltage on GPIO8 (zhengchen divider).
    pub battery: bool,
}

/// GPIO8: battery ADC of the zhengchen board.
const PIN_BAT_ADC: i32 = 8;

impl Default for Hw {
    fn default() -> Self {
        Self::preset(BOARDS[0]).unwrap()
    }
}

impl Hw {
    /// The board's default setup; None for an unknown board or one of the other chip.
    pub fn preset(board: &str) -> Option<Hw> {
        if !BOARDS.contains(&board) {
            return None;
        }
        Self::any_preset(board)
    }

    /// Like `preset`, whatever chip this build is for (the web preview draws the other boards too).
    pub fn any_preset(board: &str) -> Option<Hw> {
        match board {
            "zc154" => Some(Hw {
                board: "zc154".into(),
                lcd_sclk: 42,
                lcd_mosi: 41,
                lcd_cs: 21,
                lcd_dc: 40,
                lcd_rst: 45,
                lcd_bl: 20,
                spi_mhz: 80,
                bgr: false,
                invert: true,
                t_clk: -1,
                t_cs: -1,
                t_din: -1,
                t_do: -1,
                t_irq: -1,
                // "volume -" (left seen from the screen) / BOOT / "volume +"
                btn: [39, 0, 10],
                pwr_latch: 2,
                charging: 9,
                battery: true,
            }),
            "s3_35" => Some(Hw {
                board: "s3_35".into(),
                lcd_sclk: 12,
                lcd_mosi: 11,
                lcd_cs: 10,
                lcd_dc: 9,
                lcd_rst: 8,
                lcd_bl: 14,
                spi_mhz: 40,
                bgr: true,
                invert: false,
                t_clk: 4,
                t_cs: 5,
                t_din: 6,
                t_do: 7,
                t_irq: 15,
                btn: [16, 17, 18],
                pwr_latch: -1,
                charging: -1,
                battery: false,
            }),
            // The DSI and touch pins are fixed on the board and live in dsi.rs / touch.rs; only the
            // backlight goes through here (lcd.rs drives it like on the S3 boards). The rest stays -1.
            "p4_7" => Some(Hw {
                board: "p4_7".into(),
                lcd_sclk: -1,
                lcd_mosi: -1,
                lcd_cs: -1,
                lcd_dc: -1,
                lcd_rst: -1,
                lcd_bl: crate::dsi::PIN_BL,
                spi_mhz: 40,
                bgr: false,
                invert: false,
                t_clk: -1,
                t_cs: -1,
                t_din: -1,
                t_do: -1,
                t_irq: -1,
                btn: [-1, -1, -1],
                pwr_latch: -1,
                charging: -1,
                battery: false,
            }),
            _ => None,
        }
    }

    pub fn panel(&self) -> Panel {
        match self.board.as_str() {
            "s3_35" => Panel::Ili9488,
            "p4_7" => Panel::Dsi,
            _ => Panel::St7789,
        }
    }

    pub fn size(&self) -> (i32, i32) {
        match self.panel() {
            Panel::St7789 => (240, 240),
            Panel::Ili9488 => (480, 320),
            Panel::Dsi => (crate::dsi::W, crate::dsi::H),
        }
    }

    pub fn has_touch(&self) -> bool {
        // p4_7: GT911 capacitive on fixed pins (touch.rs)
        self.board == "p4_7" || self.t_clk >= 0 && self.t_cs >= 0 && self.t_din >= 0 && self.t_do >= 0
    }

    /// Every pin in use, with what it does (for the duplicate check).
    fn used(&self) -> Vec<(i32, &'static str)> {
        let mut v = vec![
            (self.lcd_sclk, "SCK màn hình"),
            (self.lcd_mosi, "SDI (MOSI) màn hình"),
            (self.lcd_cs, "CS màn hình"),
            (self.lcd_dc, "DC màn hình"),
            (self.lcd_rst, "RESET màn hình"),
            (self.lcd_bl, "LED (đèn nền)"),
            (self.t_clk, "T_CLK"),
            (self.t_cs, "T_CS"),
            (self.t_din, "T_DIN"),
            (self.t_do, "T_DO"),
            (self.t_irq, "T_IRQ"),
            (self.btn[0], "nút trái"),
            (self.btn[1], "nút giữa"),
            (self.btn[2], "nút phải"),
            (self.pwr_latch, "chốt nguồn"),
            (self.charging, "báo sạc"),
        ];
        if self.battery {
            v.push((PIN_BAT_ADC, "đo pin"));
        }
        v.retain(|(p, _)| *p >= 0);
        v
    }

    /// Why this setup cannot be used (Vietnamese, for the web page), or None.
    pub fn problem(&self) -> Option<String> {
        if Hw::preset(&self.board).is_none() {
            return Some(format!("Loại bo không hợp lệ: \"{}\"", self.board));
        }
        if self.board == "p4_7" {
            // fixed board: the pins of the S3 boards must all stay unused
            return (self != &Hw::preset("p4_7").unwrap()).then(|| "Bo 7\" không chỉnh chân được".into());
        }
        if self.lcd_sclk < 0 || self.lcd_mosi < 0 || self.lcd_dc < 0 {
            return Some("Màn hình cần ít nhất chân SCK, SDI (MOSI) và DC".into());
        }
        let touch = [self.t_clk, self.t_cs, self.t_din, self.t_do];
        if touch.iter().any(|p| *p >= 0) && touch.iter().any(|p| *p < 0) {
            return Some("Cảm ứng cần đủ 4 chân T_CLK, T_CS, T_DIN, T_DO (hoặc để trống cả 4)".into());
        }
        if !(10..=80).contains(&self.spi_mhz) {
            return Some("Tốc độ SPI phải từ 10 đến 80 MHz".into());
        }
        let used = self.used();
        for (i, (p, what)) in used.iter().enumerate() {
            if *p > 48 || (22..=25).contains(p) {
                return Some(format!("GPIO{p} ({what}) không có trên ESP32-S3"));
            }
            if (26..=37).contains(p) {
                return Some(format!("GPIO{p} ({what}) đang nối flash / PSRAM, dùng vào là treo máy"));
            }
            if *p == 43 || *p == 44 {
                return Some(format!("GPIO{p} ({what}) là cổng serial xuất log"));
            }
            if let Some((_, other)) = used[..i].iter().find(|(q, _)| q == p) {
                return Some(format!("GPIO{p} được dùng cho cả {other} và {what}"));
            }
        }
        None
    }

    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }
}

static HW: OnceLock<Hw> = OnceLock::new();

/// Read the saved setup (config::load must have run). Invalid / missing = BOARDS[0].
pub fn load() {
    let hw = match crate::config::load_str("hw").map(|s| serde_json::from_str::<Hw>(&s)) {
        Some(Ok(h)) => match h.problem() {
            None => h,
            Some(p) => {
                log::error!("hw: saved setup unusable ({p}), using {}", BOARDS[0]);
                Hw::default()
            }
        },
        Some(Err(e)) => {
            log::error!("hw: bad json ({e}), using {}", BOARDS[0]);
            Hw::default()
        }
        None => Hw::default(),
    };
    log::warn!("hw: board {} ({}x{}), touch {}", hw.board, hw.size().0, hw.size().1, hw.has_touch());
    let _ = HW.set(hw);
}

/// The setup in force since boot.
pub fn hw() -> &'static Hw {
    HW.get_or_init(Hw::default)
}

/// Screen width / height in pixels (after rotation: always landscape or square).
pub fn w() -> i32 {
    hw().size().0
}
pub fn h() -> i32 {
    hw().size().1
}

/// Check, save (takes effect after a reboot). Err = reason in Vietnamese.
pub fn save(j: &Value) -> Result<Hw, String> {
    let hw: Hw = serde_json::from_value(j.clone()).map_err(|e| format!("Dữ liệu không hợp lệ: {e}"))?;
    if let Some(p) = hw.problem() {
        return Err(p);
    }
    if !crate::config::save_str("hw", &hw.to_json().to_string()) {
        return Err("Lỗi lưu NVS".into());
    }
    log::warn!("hw: saved {}", hw.to_json());
    Ok(hw)
}

/// For GET /api/hw: saved setup (= in force unless changed since boot) + the presets.
pub fn status_json() -> Value {
    let saved = crate::config::load_str("hw")
        .and_then(|s| serde_json::from_str::<Hw>(&s).ok())
        .unwrap_or_else(|| hw().clone());
    json!({
        "active": hw().to_json(),
        "saved": saved.to_json(),
        "presets": BOARDS.iter().map(|b| (b.to_string(), Hw::preset(b).unwrap().to_json())).collect::<serde_json::Map<_, _>>(),
        "pending": &saved != hw(),
    })
}
