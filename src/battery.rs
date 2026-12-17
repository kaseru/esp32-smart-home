//! Battery gauge: Li-ion voltage on GPIO8 (ADC1 channel 7, 1:2 divider) + charger status pin.
//!
//! The raw-ADC → % table and the +80 offset come from the vendor firmware for this board
//! (xiaozhi `power_manager.h`). Readings are averaged over ~20 s; voltage rises while charging,
//! so the % reads a little high on the charger.

use std::sync::Mutex;
use std::time::Duration;

use esp_idf_svc::sys::*;


const UNIT: adc_unit_t = adc_unit_t_ADC_UNIT_1;
const CHAN: adc_channel_t = adc_channel_t_ADC_CHANNEL_7; // GPIO8
const ATTEN: adc_atten_t = adc_atten_t_ADC_ATTEN_DB_12;
const RAW_OFFSET: i32 = 80;
/// (raw ADC incl. offset, %) - vendor calibration.
const LEVELS: [(i32, i32); 6] = [(2030, 0), (2134, 20), (2252, 40), (2370, 60), (2488, 80), (2606, 100)];
/// Below this (≈2.4 V at the cell) there is no battery: a Li-ion pack cuts off near 2.5 V.
const RAW_ABSENT: i32 = 1500;
/// Without a cell the charger keeps restarting its cycle, so the status pin flaps.
const FLAPS_ABSENT: usize = 6;
pub const LOW_LEVEL: u8 = 20;

const TICK: Duration = Duration::from_secs(2);
const AVG_TICKS: usize = 10; // 20 s moving average
const FLAP_WINDOW: usize = 30; // 60 s

#[derive(Clone, Copy, Debug, Default)]
pub struct Battery {
    /// A battery is connected (and the first readings are in).
    pub present: bool,
    /// 0..=100.
    pub level: u8,
    /// Cell voltage in mV, or -1 if the ADC calibration is unavailable.
    pub mv: i32,
    /// Charger reports charging.
    pub charging: bool,
}

static BAT: Mutex<Battery> = Mutex::new(Battery { present: false, level: 0, mv: -1, charging: false });

pub fn get() -> Battery {
    *BAT.lock().unwrap()
}

fn level_of(raw: i32) -> u8 {
    let (lo, hi) = (LEVELS[0], LEVELS[LEVELS.len() - 1]);
    if raw <= lo.0 {
        return 0;
    }
    if raw >= hi.0 {
        return 100;
    }
    for w in LEVELS.windows(2) {
        let ((a, la), (b, lb)) = (w[0], w[1]);
        if raw < b {
            return (la + (raw - a) * (lb - la) / (b - a)) as u8;
        }
    }
    100
}

fn task() {
    let mut adc: adc_oneshot_unit_handle_t = core::ptr::null_mut();
    let mut cali: adc_cali_handle_t = core::ptr::null_mut();
    unsafe {
        let ucfg = adc_oneshot_unit_init_cfg_t { unit_id: UNIT, ulp_mode: adc_ulp_mode_t_ADC_ULP_MODE_DISABLE, ..Default::default() };
        if adc_oneshot_new_unit(&ucfg, &mut adc) != ESP_OK {
            log::warn!("battery: ADC unit unavailable");
            return;
        }
        let ccfg = adc_oneshot_chan_cfg_t { atten: ATTEN, bitwidth: adc_bitwidth_t_ADC_BITWIDTH_12 };
        adc_oneshot_config_channel(adc, CHAN, &ccfg);
        let kcfg = adc_cali_curve_fitting_config_t {
            unit_id: UNIT,
            chan: CHAN,
            atten: ATTEN,
            bitwidth: adc_bitwidth_t_ADC_BITWIDTH_12,
        };
        if adc_cali_create_scheme_curve_fitting(&kcfg, &mut cali) != ESP_OK {
            cali = core::ptr::null_mut();
        }
    }

    let mut hist: Vec<i32> = Vec::with_capacity(AVG_TICKS);
    let mut flaps: Vec<bool> = Vec::with_capacity(FLAP_WINDOW);
    let mut last_pin = charging_pin();
    let mut logged = Battery::default();
    // Level shown to the user; None until a battery has been seen.
    let mut shown: Option<u8> = None;
    let mut prev_present = false;
    loop {
        // 8 samples per tick to smooth out Wi-Fi / backlight noise.
        let mut sum = 0;
        let mut n = 0;
        for _ in 0..8 {
            let mut v = 0;
            if unsafe { adc_oneshot_read(adc, CHAN, &mut v) } == ESP_OK {
                sum += v;
                n += 1;
            }
        }
        if n > 0 {
            if hist.len() == AVG_TICKS {
                hist.remove(0);
            }
            hist.push(sum / n);
        }
        let pin = charging_pin();
        if flaps.len() == FLAP_WINDOW {
            flaps.remove(0);
        }
        flaps.push(pin != last_pin);
        last_pin = pin;

        if !hist.is_empty() {
            let raw = hist.iter().sum::<i32>() / hist.len() as i32;
            let mv = if cali.is_null() {
                -1
            } else {
                let mut v = 0;
                // divider halves the cell voltage
                if unsafe { adc_cali_raw_to_voltage(cali, raw, &mut v) } == ESP_OK { v * 2 } else { -1 }
            };
            let present = raw >= RAW_ABSENT && flaps.iter().filter(|&&f| f).count() < FLAPS_ABSENT;
            if present != prev_present {
                // battery plugged / removed: old samples belong to another circuit state
                prev_present = present;
                shown = None;
                hist.clear();
                hist.push(raw);
            }
            let level = if present {
                let target = level_of(raw + RAW_OFFSET);
                // Voltage sags under load and rises on the charger: only move the % the way the
                // battery really goes (up while charging, down otherwise), 1 % per tick.
                let cur = shown.unwrap_or(target);
                let next = if target > cur && pin { cur + 1 } else if target < cur && !pin { cur - 1 } else { cur };
                let next = if shown.is_none() { target } else { next };
                shown = Some(next);
                next
            } else {
                shown = None;
                0
            };
            let b = Battery { present, level, mv, charging: pin };
            *BAT.lock().unwrap() = b;
            if b.present != logged.present || b.charging != logged.charging || b.level.abs_diff(logged.level) >= 5 {
                log::info!("battery: raw {raw} {} mV {}% present {} charging {}", b.mv, b.level, b.present, b.charging);
                logged = b;
            }
        }
        std::thread::sleep(TICK);
    }
}

/// The charger's status pin is high (false when the board has none).
fn charging_pin() -> bool {
    let p = crate::board::hw().charging;
    p >= 0 && unsafe { gpio_get_level(p) } != 0
}

/// Only on boards with the battery divider (zhengchen); elsewhere `present` stays false.
pub fn start() {
    if !crate::board::hw().battery {
        return;
    }
    crate::spawn_psram(c"battery", 3072, 2, Some(0), task);
}
