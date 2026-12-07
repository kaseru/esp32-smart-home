//! System monitor: CPU load per core (idle-task run time), heap and chip temperature,
//! refreshed every second.

use std::sync::Mutex;
use std::time::Duration;

use esp_idf_svc::sys::*;

#[derive(Clone, Copy, Debug)]
pub struct SysMon {
    /// % busy per core.
    pub cpu: [i32; 2],
    /// Internal heap, bytes.
    pub ram_free: usize,
    pub ram_total: usize,
    pub ram_min: usize,
    pub psram_free: usize,
    pub psram_total: usize,
    /// Chip temperature (NaN if unavailable).
    pub temp_c: f32,
}

static MON: Mutex<SysMon> = Mutex::new(SysMon {
    cpu: [0; 2],
    ram_free: 0,
    ram_total: 0,
    ram_min: 0,
    psram_free: 0,
    psram_total: 0,
    temp_c: f32::NAN,
});

pub fn get() -> SysMon {
    *MON.lock().unwrap()
}

fn idle(core: i32) -> u32 {
    unsafe { ulTaskGetIdleRunTimeCounterForCore(core) as u32 }
}

fn task() {
    let mut ts: temperature_sensor_handle_t = core::ptr::null_mut();
    let tc = temperature_sensor_config_t {
        range_min: 20,
        range_max: 100,
        clk_src: soc_periph_temperature_sensor_clk_src_t_TEMPERATURE_SENSOR_CLK_SRC_DEFAULT,
        ..Default::default()
    };
    unsafe {
        if temperature_sensor_install(&tc, &mut ts) == ESP_OK {
            temperature_sensor_enable(ts);
        } else {
            ts = core::ptr::null_mut();
        }
    }

    let mut prev_idle = [idle(0), idle(1)];
    let mut prev_t = unsafe { esp_timer_get_time() };
    loop {
        std::thread::sleep(Duration::from_secs(1));
        let now = unsafe { esp_timer_get_time() };
        let span = (now - prev_t) as u64; // run-time counter is esp_timer (us)
        prev_t = now;
        let mut m = get();
        for c in 0..2 {
            let v = idle(c as i32);
            let d = v.wrapping_sub(prev_idle[c]) as u64;
            prev_idle[c] = v;
            let busy = if span > 0 { 100 - (d * 100 / span) as i32 } else { 0 };
            m.cpu[c] = busy.clamp(0, 100);
        }
        unsafe {
            m.ram_free = heap_caps_get_free_size(MALLOC_CAP_INTERNAL);
            m.ram_total = heap_caps_get_total_size(MALLOC_CAP_INTERNAL);
            m.ram_min = heap_caps_get_minimum_free_size(MALLOC_CAP_INTERNAL);
            m.psram_free = heap_caps_get_free_size(MALLOC_CAP_SPIRAM);
            m.psram_total = heap_caps_get_total_size(MALLOC_CAP_SPIRAM);
            let mut t = 0f32;
            if !ts.is_null() && temperature_sensor_get_celsius(ts, &mut t) == ESP_OK {
                m.temp_c = t;
            }
        }
        *MON.lock().unwrap() = m;
    }
}

pub fn start() {
    crate::spawn_psram(c"sysmon", 4096, 2, Some(0), task);
}
