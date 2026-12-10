//! Logger: prints to the UART console like before and keeps the last lines in RAM, so the web
//! page can show them (the board is usually not on a USB cable).

use std::collections::VecDeque;
use std::sync::Mutex;

use log::{Level, LevelFilter, Log, Metadata, Record};

const KEEP: usize = 120;
static LINES: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());

struct WebLog;
static LOGGER: WebLog = WebLog;

impl Log for WebLog {
    fn enabled(&self, m: &Metadata) -> bool {
        m.level() <= Level::Info
    }

    fn log(&self, r: &Record) {
        if !self.enabled(r.metadata()) {
            return;
        }
        let lv = match r.level() {
            Level::Error => 'E',
            Level::Warn => 'W',
            Level::Info => 'I',
            Level::Debug => 'D',
            Level::Trace => 'V',
        };
        let ms = unsafe { esp_idf_svc::sys::esp_log_timestamp() };
        let target = r.target().strip_prefix("nvr_panel::").unwrap_or(r.target());
        let line = format!("{lv} ({ms}) {target}: {}", r.args());
        println!("{line}");
        // The flash log keeps what helps debugging across resets: not the framework's chatter
        // (esp_idf_svc registers ~25 web handlers at every boot).
        if !target.starts_with("esp_idf_svc") {
            crate::flashlog::push(&format!("{} {line}", clock()));
        }
        let mut l = LINES.lock().unwrap_or_else(|e| e.into_inner());
        if l.len() == KEEP {
            l.pop_front();
        }
        l.push_back(line);
    }

    fn flush(&self) {}
}

/// Wall-clock time in Vietnam (UTC+7) once SNTP has set it, else "--:--:--".
fn clock() -> String {
    let t = unsafe { esp_idf_svc::sys::time(core::ptr::null_mut()) } as i64;
    if t < 1_700_000_000 {
        return "--/-- --:--:--".into();
    }
    let t = t + 7 * 3600;
    let (days, s) = (t / 86400, t % 86400);
    // civil date from days since 1970-01-01 (Howard Hinnant's algorithm)
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    format!("{d:02}/{m:02} {:02}:{:02}:{:02}", s / 3600, s % 3600 / 60, s % 60)
}

/// "HH:MM:SS" in Vietnam time once SNTP has set the clock, else the time since boot (it still
/// ticks, which is what the on-screen clock is for).
pub fn hms() -> String {
    let t = unsafe { esp_idf_svc::sys::time(core::ptr::null_mut()) } as i64;
    let s = if t >= 1_700_000_000 {
        (t + 7 * 3600) % 86400
    } else {
        (unsafe { esp_idf_svc::sys::esp_timer_get_time() } / 1_000_000) % 360_000
    };
    format!("{:02}:{:02}:{:02}", s / 3600, s % 3600 / 60, s % 60)
}

/// Install as the `log` logger (instead of EspLogger).
pub fn init() {
    if log::set_logger(&LOGGER).is_ok() {
        log::set_max_level(LevelFilter::Info);
    }
}

/// The kept lines, oldest first.
pub fn lines() -> Vec<String> {
    LINES.lock().unwrap_or_else(|e| e.into_inner()).iter().cloned().collect()
}
