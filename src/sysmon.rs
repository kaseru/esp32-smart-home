//! System monitor: CPU load per core (idle-task run time), heap and chip temperature,
//! refreshed every second; per-task CPU / stack every 5 s; a 2-hour history (1 sample/min).

use std::collections::VecDeque;
use std::ffi::CStr;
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
    /// Largest contiguous free internal block (what a big allocation can actually get).
    pub ram_largest: usize,
    /// Charging input active (board on USB and battery charging).
    pub charging: bool,
}

/// One task as seen by FreeRTOS over the last ~5 s.
#[derive(Clone, Debug)]
pub struct TaskInfo {
    pub name: String,
    /// % of one core.
    pub cpu: f32,
    pub prio: u32,
    /// Minimum free stack ever seen, bytes.
    pub stack_free: u32,
    /// Stack lives in PSRAM (false = internal RAM).
    pub stack_psram: bool,
}

/// One history point (once per minute).
#[derive(Clone, Copy, Debug)]
pub struct Sample {
    /// Seconds since boot.
    pub t: u32,
    pub temp: f32,
    pub cpu: [u8; 2],
    pub ram_min_kb: u16,
    /// Heat level chosen by the governor (tune.rs), 0..=3.
    pub level: u8,
}

const HISTORY: usize = 120;
static TASKS: Mutex<Vec<TaskInfo>> = Mutex::new(Vec::new());
static HIST: Mutex<VecDeque<Sample>> = Mutex::new(VecDeque::new());

pub fn tasks() -> Vec<TaskInfo> {
    TASKS.lock().unwrap().clone()
}
pub fn history() -> Vec<Sample> {
    HIST.lock().unwrap().iter().copied().collect()
}

/// Internal RAM (S3: DRAM on the data bus; P4: HP L2 memory, 768 KB at 0x4FF0_0000); anything else a
/// stack can live in is PSRAM.
pub fn is_internal(p: usize) -> bool {
    #[cfg(not(esp32p4))]
    return (0x3FC8_8000..0x3FD0_0000).contains(&p);
    #[cfg(esp32p4)]
    return (0x4FF0_0000..0x4FFC_0000).contains(&p);
}

/// Snapshot of all tasks: (task number, name, run-time counter, prio, stack free, stack in PSRAM).
/// Matched between snapshots by task number, not name: two tasks are called "httpd" (web page
/// and HomeKit), and matching by name subtracted one's counter from the other's.
fn task_snapshot() -> (Vec<(u32, String, u32, u32, u32, bool)>, u32) {
    let n = unsafe { uxTaskGetNumberOfTasks() } as usize + 4;
    let mut v: Vec<TaskStatus_t> = vec![Default::default(); n];
    let mut total = 0u32;
    let got = unsafe { uxTaskGetSystemState(v.as_mut_ptr(), n as _, &mut total) } as usize;
    let out = v[..got]
        .iter()
        .map(|t| {
            let name = unsafe { CStr::from_ptr(t.pcTaskName) }.to_string_lossy().into_owned();
            (t.xTaskNumber as u32, name, t.ulRunTimeCounter, t.uxCurrentPriority as u32, t.usStackHighWaterMark, !is_internal(t.pxStackBase as usize))
        })
        .collect();
    (out, total)
}

static MON: Mutex<SysMon> = Mutex::new(SysMon {
    cpu: [0; 2],
    ram_free: 0,
    ram_total: 0,
    ram_min: 0,
    psram_free: 0,
    psram_total: 0,
    temp_c: f32::NAN,
    ram_largest: 0,
    charging: false,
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
    let (mut prev_tasks, mut prev_tt) = task_snapshot();
    let mut tick = 0u32;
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
            m.ram_largest = heap_caps_get_largest_free_block(MALLOC_CAP_INTERNAL | MALLOC_CAP_8BIT);
            m.charging = crate::board::hw().charging >= 0 && gpio_get_level(crate::board::hw().charging) != 0;
            let mut t = 0f32;
            if !ts.is_null() && temperature_sensor_get_celsius(ts, &mut t) == ESP_OK {
                m.temp_c = t;
            }
        }
        *MON.lock().unwrap() = m;
        crate::tune::on_temp(m.temp_c); // heat governor runs on this same 1 s sample
        crate::cam::unstick_decoder();
        crate::check_stuck();
        crate::net::roam_check(); // may block ~2 s while it scans (rarely)

        tick += 1;
        if tick % 5 == 0 {
            // Per-task CPU over the last 5 s (run-time counter is in us; 2 cores).
            let (cur, tt) = task_snapshot();
            let span = tt.wrapping_sub(prev_tt).max(1) as f32;
            let mut list: Vec<TaskInfo> = cur
                .iter()
                .map(|(num, name, rt, prio, free, psram)| {
                    let before = prev_tasks.iter().find(|p| p.0 == *num).map(|p| p.2).unwrap_or(*rt);
                    TaskInfo {
                        name: name.clone(),
                        cpu: rt.wrapping_sub(before) as f32 * 100.0 / span,
                        prio: *prio,
                        stack_free: *free,
                        stack_psram: *psram,
                    }
                })
                .collect();
            list.sort_unstable_by(|a, b| b.cpu.partial_cmp(&a.cpu).unwrap_or(std::cmp::Ordering::Equal));
            *TASKS.lock().unwrap() = list;
            prev_tasks = cur;
            prev_tt = tt;
        }
        if tick % 60 == 0 {
            let mut h = HIST.lock().unwrap();
            if h.len() == HISTORY {
                h.pop_front();
            }
            h.push_back(Sample {
                t: (now / 1_000_000) as u32,
                temp: m.temp_c,
                cpu: [m.cpu[0] as u8, m.cpu[1] as u8],
                ram_min_kb: (m.ram_min / 1024) as u16,
                level: crate::tune::level(),
            });
        }
    }
}

pub fn start() {
    // 6 KB (PSRAM): the heat governor in tune.rs runs on this task and logs level changes
    crate::spawn_psram(c"sysmon", 8192, 2, Some(0), task); // 6 KB left only 280 B free (v0.7.13)
}
