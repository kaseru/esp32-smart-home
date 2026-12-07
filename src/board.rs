//! zhengchen-1.54tft-wifi (xiaozhi board) pin map.

/// Must be driven high or the board powers off on battery.
pub const PIN_PWR_LATCH: i32 = 2;
/// High while charging.
pub const PIN_CHARGING: i32 = 9;

pub const PIN_LCD_MOSI: i32 = 41;
pub const PIN_LCD_SCLK: i32 = 42;
pub const PIN_LCD_CS: i32 = 21;
pub const PIN_LCD_DC: i32 = 40;
pub const PIN_LCD_RST: i32 = 45;
pub const PIN_LCD_BL: i32 = 20;
pub const LCD_W: i32 = 240;
pub const LCD_H: i32 = 240;

/// "volume -" (left when viewed from the screen side) -> open
pub const PIN_BTN_LEFT: i32 = 39;
/// BOOT -> stop
pub const PIN_BTN_MID: i32 = 0;
/// "volume +" (right when viewed from the screen side) -> close (hold)
pub const PIN_BTN_RIGHT: i32 = 10;

#[allow(dead_code)]
pub const PIN_SPK_DOUT: i32 = 7;
#[allow(dead_code)]
pub const PIN_SPK_BCLK: i32 = 15;
#[allow(dead_code)]
pub const PIN_SPK_LRCK: i32 = 16;
