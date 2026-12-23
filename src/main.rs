//! Domus: live view of a Dahua NVR channel + roller-shutter / switch control over Tuya LAN
//! and a Zigbee gateway. Runs on the zhengchen-1.54tft-wifi board (ST7789 240x240, 3 buttons) or
//! an ESP32-S3 with a 3.5" ILI9488 480x320 touch module, chosen at run time (board.rs).

// the /api/status object in web.rs is a long json! literal
#![recursion_limit = "256"]

mod air;
mod battery;
mod board;
mod buttons;
mod cam;
mod cambar;
mod config;
mod dsi;
mod console;
mod detail;
mod font;
mod gfx;
mod grid;
mod history;
mod homekit;
mod http;
mod https;
mod icons;
mod inflate;
mod lcd;
mod lunar;
mod market;
mod net;
mod notify;
mod nvr;
mod motion;
mod outline;
#[cfg(esp32p4)]
mod ppa;
mod presence;
mod printer;
mod quotes;
mod rtsp;
mod rules;
mod session;
mod sysmon;
mod syspaint;
mod sysui;
mod theme;
mod touch;
mod tune;
mod tunnel;
mod tuya;
mod users;
mod ui;
mod web;
mod weather;
mod weblog;
mod flashlog;
mod widgets;
mod zgw;

use std::ffi::CStr;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use esp_idf_svc::eventloop::EspSystemEventLoop;
use esp_idf_svc::hal::cpu::Core;
use esp_idf_svc::hal::peripherals::Peripherals;
use esp_idf_svc::hal::task::thread::{MallocCap, ThreadSpawnConfiguration};
use esp_idf_svc::nvs::EspDefaultNvsPartition;
use esp_idf_svc::sntp::EspSntp;
use esp_idf_svc::sys::*;

use buttons::{Btn, BtnEv, BTN_COUNT};

/// Spawn a std thread with a FreeRTOS name, stack size, priority and optional core pinning.
pub fn spawn(name: &'static CStr, stack: usize, prio: u8, core: Option<u8>, f: impl FnOnce() + Send + 'static) {
    // Internal-RAM stack on both chips: code runs from flash, and a flash write (NVS, flash log, OTA)
    // turns the cache off, which a PSRAM stack cannot survive.
    spawn_with(name, stack, prio, core, false, f)
}

/// Like `spawn`, but the stack lives in PSRAM to keep internal RAM free. Only for threads that
/// never run with the flash cache disabled (no NVS / OTA writes).
pub fn spawn_psram(name: &'static CStr, stack: usize, prio: u8, core: Option<u8>, f: impl FnOnce() + Send + 'static) {
    spawn_with(name, stack, prio, core, true, f)
}

/// Jobs for the main task (internal-RAM stack): threads whose stack is in PSRAM hand their NVS writes here.
static MAIN_JOBS: Mutex<Vec<Box<dyn FnOnce() + Send>>> = Mutex::new(Vec::new());

/// Run `f` on the main task and wait for its result (None after 10 s). For threads with a PSRAM stack that must
/// write NVS / flash (flash writes disable the cache, which a PSRAM stack cannot survive).
pub fn on_main<R: Send + 'static>(f: impl FnOnce() -> R + Send + 'static) -> Option<R> {
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    MAIN_JOBS.lock().unwrap().push(Box::new(move || {
        let _ = tx.send(f());
    }));
    rx.recv_timeout(Duration::from_secs(10)).ok()
}

fn spawn_with(name: &'static CStr, stack: usize, prio: u8, core: Option<u8>, psram: bool, f: impl FnOnce() + Send + 'static) {
    let mut conf = ThreadSpawnConfiguration {
        name: Some(name),
        stack_size: stack,
        priority: prio,
        pin_to_core: core.map(|c| if c == 0 { Core::Core0 } else { Core::Core1 }),
        ..Default::default()
    };
    if psram {
        conf.stack_alloc_caps = MallocCap::Spiram | MallocCap::Cap8bit;
    }
    conf.set().unwrap();
    std::thread::Builder::new().stack_size(stack).spawn(f).unwrap();
    ThreadSpawnConfiguration::default().set().unwrap();
}

// ---------------------------------------------------------------- stuck detection
//
// Every drawing thread can block inside the LCD driver while holding the screen, and then the
// other drawing thread blocks on the screen lock too: the picture freezes and the buttons stop.
// The check runs on the sysmon thread, which never draws. It only reports (web page + log):
// where the hang is, so it can be fixed.

/// Last pass of the main loop (cam::now_ms).
static MAIN_BEAT: AtomicU32 = AtomicU32::new(0);
/// Main loop silent this long = stuck (it passes at least every 50 ms).
const MAIN_STUCK_MS: u32 = 15_000;
/// Screen held this long by one task = stuck (a frame takes tens of ms).
const LCD_STUCK_MS: u32 = 5_000;
/// Still "playing" with no picture this long = the cam task is stuck (it reconnects after 20 s).
const CAM_STUCK_MS: u32 = 60_000;
/// What is stuck right now ("" = nothing).
static STUCK: Mutex<String> = Mutex::new(String::new());

/// What is stuck right now, in Vietnamese ("" = all fine). Shown on the web page.
pub fn stuck() -> String {
    STUCK.lock().map(|s| s.clone()).unwrap_or_default()
}

/// Reset reason of this boot, for the flash log.
#[allow(non_upper_case_globals)]
pub fn reset_reason() -> &'static str {
    match unsafe { esp_reset_reason() } {
        esp_reset_reason_t_ESP_RST_POWERON => "bật nguồn",
        esp_reset_reason_t_ESP_RST_SW => "khởi động lại bằng phần mềm (web/OTA)",
        esp_reset_reason_t_ESP_RST_PANIC => "LỖI PHẦN MỀM (panic)",
        esp_reset_reason_t_ESP_RST_INT_WDT => "WATCHDOG ngắt",
        esp_reset_reason_t_ESP_RST_TASK_WDT => "WATCHDOG tác vụ",
        esp_reset_reason_t_ESP_RST_WDT => "WATCHDOG",
        esp_reset_reason_t_ESP_RST_BROWNOUT => "SỤT NGUỒN (brownout)",
        esp_reset_reason_t_ESP_RST_EXT => "chân reset",
        _ => "khác",
    }
}

/// Why the device restarted last time, when it was not a normal power-on / requested reboot
/// ("" otherwise). Shown on the web page.
#[allow(non_upper_case_globals)]
pub fn last_reset() -> &'static str {
    match unsafe { esp_reset_reason() } {
        esp_reset_reason_t_ESP_RST_PANIC => "Lần trước khởi động lại vì lỗi phần mềm",
        esp_reset_reason_t_ESP_RST_INT_WDT | esp_reset_reason_t_ESP_RST_TASK_WDT | esp_reset_reason_t_ESP_RST_WDT => {
            "Lần trước khởi động lại vì bị treo (watchdog)"
        }
        esp_reset_reason_t_ESP_RST_BROWNOUT => "Lần trước khởi động lại vì sụt nguồn",
        _ => "",
    }
}

/// Called once a second by the sysmon thread: find out what hangs, log it once and keep it for
/// the web page until it recovers. Never restarts anything.
pub fn check_stuck() {
    if web::ota_progress() >= 0 {
        return; // flash erase / write stalls every task now and then: not a hang
    }
    let mut what: Vec<String> = Vec::new();
    if let Some((task, ms, doing)) = lcd::held_too_long(LCD_STUCK_MS) {
        what.push(format!("Màn hình bị giữ {} s bởi tác vụ \"{task}\", đang {doing}", ms / 1000));
    }
    if let Some(n) = lcd::spi_hung() {
        what.push(format!("Bus SPI màn hình không truyền xong (lần thứ {n} từ khi khởi động), đang tạm dừng vẽ"));
    }
    let main_ms = cam::now_ms().wrapping_sub(MAIN_BEAT.load(Ordering::Relaxed));
    if main_ms > MAIN_STUCK_MS {
        what.push(format!("Vòng lặp chính (nút bấm, màn hình trạng thái) đứng {} s", main_ms / 1000));
    }
    if cam::state() == cam::CamState::Playing && cam::frame_age_ms() > CAM_STUCK_MS {
        let (doing, ms) = cam::step_info();
        what.push(format!(
            "Camera báo đang xem nhưng {} s không ra hình (tác vụ cam đang: {doing}, đã {} s)",
            cam::frame_age_ms() / 1000,
            ms / 1000
        ));
    }
    let now = what.join("; ");
    let Ok(mut s) = STUCK.lock() else { return };
    if now.is_empty() != s.is_empty() {
        if now.is_empty() {
            log::warn!("stuck: recovered");
        } else {
            log::error!("stuck: {now}");
        }
    }
    *s = now;
}

fn power_latch() {
    let hw = board::hw();
    unsafe {
        if hw.pwr_latch >= 0 {
            let io = gpio_config_t {
                pin_bit_mask: 1u64 << hw.pwr_latch,
                mode: gpio_mode_t_GPIO_MODE_OUTPUT,
                ..Default::default()
            };
            gpio_config(&io);
            gpio_set_level(hw.pwr_latch, 1);
            // Keep the latch high through esp_restart()/OTA reboots, otherwise the board loses power.
            gpio_hold_en(hw.pwr_latch);
        }
        if hw.charging >= 0 {
            let inp = gpio_config_t {
                pin_bit_mask: 1u64 << hw.charging,
                mode: gpio_mode_t_GPIO_MODE_INPUT,
                ..Default::default()
            };
            gpio_config(&inp);
        }
    }
}

fn main() -> anyhow::Result<()> {
    esp_idf_svc::sys::link_patches();
    weblog::init();
    flashlog::start();
    log::warn!("=== khởi động v{}, lý do: {} ===", env!("CARGO_PKG_VERSION"), reset_reason());

    MAIN_BEAT.store(cam::now_ms(), Ordering::Relaxed);
    // The board (pins, screen) is saved in NVS: read it before touching any pin.
    let nvs = EspDefaultNvsPartition::take()?; // erases + re-inits on version/space mismatch
    config::load(nvs);
    users::load(); // after the config: moves an old admin account into the user table
    board::load();
    power_latch();
    lcd::init()?;
    sysui::boot_start();
    lcd::backlight(80);

    let peripherals = Peripherals::take()?;
    let sysloop = EspSystemEventLoop::take()?;
    widgets::load();
    notify::load();
    rules::load();
    grid::load();
    homekit::load();
    tune::apply(&config::get(), false);

    sysui::boot_step(30, "Đang bật Wi-Fi…");
    let bq = buttons::start();
    let tq = touch::start();
    console::start();
    let _net = net::start(peripherals.modem, sysloop)?;
    sysui::boot_step(65, "Đang mở trang web…");
    let _web = web::start()?;
    sysui::boot_step(80, "Đang kết nối thiết bị…");
    homekit::start();
    cam::start();
    tuya::start();
    zgw::start();
    sysmon::read_flash();
    sysmon::start();
    battery::start();
    notify::start();
    rules::start();
    weather::start();
    market::start();
    tunnel::start();
    tune::wifi_started();
    let _sntp = EspSntp::new_default()?;

    let mut down = [false; BTN_COUNT];
    // bar slot under the finger right now (drawn pressed like a held button)
    let mut touch_slot: Option<usize> = None;
    // the touch / press that woke the resting screen (its events are dropped)
    let mut touch_wake = false;
    let mut btn_wake = [false; BTN_COUNT];
    let mut rested = false;
    let mut marked_valid = false;
    sysui::boot_done();
    // the boot / update screen is up; everything is redrawn when it goes away
    let mut covered = true;
    let mut bar_sig = ui::bar_sig();
    let mut was_video = false;
    let mut last = Instant::now() - Duration::from_secs(1);
    loop {
        MAIN_BEAT.store(cam::now_ms(), Ordering::Relaxed);
        let jobs = std::mem::take(&mut *MAIN_JOBS.lock().unwrap());
        for job in jobs {
            job();
        }
        let mut dirty = false;
        while let Ok(ev) = bq.recv_timeout(Duration::from_millis(50)) {
            // a press on a resting screen only wakes it: its click / hold is dropped
            let b = ev.id as usize;
            if ev.ev == BtnEv::Down {
                ui::show_buttons();
            }
            if ev.ev == BtnEv::Down && tune::wake("nút") {
                btn_wake[b] = true;
            }
            if btn_wake[b] {
                if ev.ev == BtnEv::Up {
                    btn_wake[b] = false;
                }
                dirty = true;
                continue;
            }
            match ev.ev {
                BtnEv::Down => down[ev.id as usize] = true,
                BtnEv::Up => down[ev.id as usize] = false,
                _ => {}
            }
            log::info!("button {:?} event {:?}", ev.id, ev.ev);
            dirty = true;
            if sysui::owns_screen() {
                continue; // boot / update screen: there are no buttons to press
            }
            match (ev.id, ev.ev) {
                (Btn::Left, BtnEv::Click) => ui::press(0),
                (Btn::Mid, BtnEv::Click) => ui::press(1),
                (Btn::Mid, BtnEv::Long) => ui::toggle_stats(),
                (Btn::Right, BtnEv::Click) => ui::press(2),
                (Btn::Right, BtnEv::Long) => ui::hold_right(),
                _ => {}
            }
        }
        while let Some(ev) = tq.as_ref().and_then(|q| q.try_recv().ok()) {
            log::info!("touch {ev:?}");
            // a touch on a resting screen only wakes it: everything up to the next finger down
            // is dropped (the touch task sends Up before the Tap / Swipe of the same touch)
            if let touch::TouchEv::Down(..) = ev {
                if tune::asleep() {
                    ui::show_buttons(); // waking touch: the buttons are there for the next one
                }
                touch_wake = tune::wake("chạm");
            }
            if touch_wake || sysui::owns_screen() {
                touch_slot = None;
                dirty = true;
                continue;
            }
            match ev {
                touch::TouchEv::Down(x, y) => touch_slot = ui::touch_down(x, y),
                touch::TouchEv::Up => touch_slot = None,
                touch::TouchEv::Tap(x, y) => ui::tap(x, y),
                touch::TouchEv::Long(x, y) => ui::long_press(x, y),
                touch::TouchEv::Swipe(d) => ui::swipe(d),
            }
            dirty = true;
        }
        if touch::take_redraw() {
            dirty = true;
            last = Instant::now() - Duration::from_secs(1);
        }
        if !marked_valid && net::sta_state() == net::StaState::Connected {
            unsafe { esp_ota_mark_app_valid_cancel_rollback() };
            marked_valid = true;
        }
        if web::REBOOT_PENDING.load(std::sync::atomic::Ordering::Relaxed) {
            sysui::before_restart();
            unsafe { esp_restart() };
        }
        tune::idle_tick();
        if tune::asleep() {
            rested = true;
            continue; // resting: nothing is drawn
        }
        if rested {
            // just woke up: redraw everything
            rested = false;
            dirty = true;
            last = Instant::now() - Duration::from_secs(1);
            sysui::invalidate();
        }
        if sysui::owns_screen() {
            sysui::tick();
            covered = true;
            continue;
        }
        if covered {
            covered = false;
            dirty = true;
            last = Instant::now() - Duration::from_secs(1);
            grid::invalidate();
        }
        // redraw the bar on button changes and when widgets / their reported values change
        let video = cam::state() == cam::CamState::Playing;
        if dirty || bar_sig != ui::bar_sig() || video != was_video {
            bar_sig = ui::bar_sig();
            was_video = video;
            let mut d = down;
            if let Some(i) = touch_slot {
                d[i] = true;
            }
            ui::draw_bar(&d);
        }
        // the 7" grid keeps its tiles live beside the video and shows a tap at once
        let grid = ui::grid_mode();
        if (!video || grid) && (last.elapsed() > Duration::from_millis(500) || (grid && (dirty || grid::zoom_pending() || grid::second_tick()))) {
            ui::draw_info();
            last = Instant::now();
        }
    }
}
