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
        let mut l = LINES.lock().unwrap_or_else(|e| e.into_inner());
        if l.len() == KEEP {
            l.pop_front();
        }
        l.push_back(line);
    }

    fn flush(&self) {}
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
