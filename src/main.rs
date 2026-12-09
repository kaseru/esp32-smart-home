//! NVR Panel: live view of a Dahua NVR channel on a 1.54" ST7789 + roller-shutter control over
//! Tuya LAN, for the zhengchen-1.54tft-wifi (ESP32-S3) board.

// the /api/status object in web.rs is a long json! literal
#![recursion_limit = "256"]

mod battery;
mod board;
mod buttons;
mod cam;
mod config;
mod console;
mod font;
mod gfx;
mod http;
mod lcd;
mod net;
mod nvr;
mod rtsp;
mod sysmon;
mod tune;
mod tuya;
mod ui;
mod web;
mod widgets;

use std::ffi::CStr;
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
/// Spawn a std thread with a FreeRTOS name, stack size, priority and optional core pinning.
pub fn spawn(name: &'static CStr, stack: usize, prio: u8, core: Option<u8>, f: impl FnOnce() + Send + 'static) {
    spawn_with(name, stack, prio, core, false, f)
}

/// Like `spawn`, but the stack lives in PSRAM to keep internal RAM free. Only for threads that
/// never run with the flash cache disabled (no NVS / OTA writes).
pub fn spawn_psram(name: &'static CStr, stack: usize, prio: u8, core: Option<u8>, f: impl FnOnce() + Send + 'static) {
    spawn_with(name, stack, prio, core, true, f)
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

fn power_latch() {
    unsafe {
        let io = gpio_config_t {
            pin_bit_mask: 1u64 << board::PIN_PWR_LATCH,
            mode: gpio_mode_t_GPIO_MODE_OUTPUT,
            ..Default::default()
        };
        gpio_config(&io);
        gpio_set_level(board::PIN_PWR_LATCH, 1);
        // Keep the latch high through esp_restart()/OTA reboots, otherwise the board loses power.
        gpio_hold_en(board::PIN_PWR_LATCH);
        let inp = gpio_config_t {
            pin_bit_mask: 1u64 << board::PIN_CHARGING,
            mode: gpio_mode_t_GPIO_MODE_INPUT,
            ..Default::default()
        };
        gpio_config(&inp);
    }
}

fn main() -> anyhow::Result<()> {
    esp_idf_svc::sys::link_patches();
    esp_idf_svc::log::EspLogger::initialize_default();

    power_latch();
    lcd::init()?;
    ui::splash("Xin chào!", Some("Đang khởi động…"));
    lcd::backlight(80);

    let peripherals = Peripherals::take()?;
    let sysloop = EspSystemEventLoop::take()?;
    let nvs = EspDefaultNvsPartition::take()?; // erases + re-inits on version/space mismatch
    config::load(nvs);
    widgets::load();
    tune::apply(&config::get(), false);

    let bq = buttons::start();
    console::start();
    let _net = net::start(peripherals.modem, sysloop)?;
    let _web = web::start()?;
    cam::start();
    tuya::start();
    sysmon::start();
    battery::start();
    tune::wifi_started();
    let _sntp = EspSntp::new_default()?;

    let mut down = [false; BTN_COUNT];
    let mut marked_valid = false;
    ui::draw_bar(&down);
    let mut bar_sig = ui::bar_sig();
    let mut was_video = false;
    let mut last = Instant::now() - Duration::from_secs(1);
    loop {
        let mut dirty = false;
        while let Ok(ev) = bq.recv_timeout(Duration::from_millis(50)) {
            match ev.ev {
                BtnEv::Down => down[ev.id as usize] = true,
                BtnEv::Up => down[ev.id as usize] = false,
                _ => {}
            }
            log::info!("button {:?} event {:?}", ev.id, ev.ev);
            match (ev.id, ev.ev) {
                (Btn::Left, BtnEv::Click) => ui::press(0),
                (Btn::Mid, BtnEv::Click) => ui::press(1),
                (Btn::Mid, BtnEv::Long) => ui::toggle_stats(),
                (Btn::Right, BtnEv::Click) => ui::press(2),
                (Btn::Right, BtnEv::Long) => ui::hold_right(),
                _ => {}
            }
            dirty = true;
        }
        if !marked_valid && net::sta_state() == net::StaState::Connected {
            unsafe { esp_ota_mark_app_valid_cancel_rollback() };
            marked_valid = true;
        }
        if web::REBOOT_PENDING.load(std::sync::atomic::Ordering::Relaxed) {
            ui::splash("Khởi động lại…", None);
            std::thread::sleep(Duration::from_millis(800));
            unsafe { esp_restart() };
        }
        // The cam task reconnects by itself after 20 s without a picture; still "playing" with no
        // picture long after that means the task itself is stuck (the screen would stay frozen).
        if cam::state() == cam::CamState::Playing && cam::frame_age_ms() > 60_000 {
            log::error!("cam task stuck ({} ms without a picture), restarting", cam::frame_age_ms());
            unsafe { esp_restart() };
        }
        // redraw the bar on button changes and when widgets / their reported values change
        let video = cam::state() == cam::CamState::Playing && web::ota_progress() < 0;
        if dirty || bar_sig != ui::bar_sig() || video != was_video {
            bar_sig = ui::bar_sig();
            was_video = video;
            ui::draw_bar(&down);
        }
        if !video && last.elapsed() > Duration::from_millis(500) {
            ui::draw_info();
            last = Instant::now();
        }
    }
}
