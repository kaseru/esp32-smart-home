//! Automation rules ("Tự động"): when <trigger> [if <conditions>] then <steps>.
//!
//! Rules are one JSON string in NVS ("app"/"rules"), applied live. One task (PSRAM stack, never
//! writes flash) checks the triggers every 200 ms and runs the steps through the same paths as the
//! web page: widget commands go to the Tuya / gateway queues (never block).
//!
//! Time is Vietnam time (UTC+7) from SNTP. Before the clock is set nothing time-based runs, and a
//! schedule missed while the panel was off or had no clock is skipped, never run late.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::config;
use crate::widgets::{self, Act, Kind};

const NVS_KEY: &str = "rules";
pub const MAX_RULES: usize = 24;
const MAX_STEPS: usize = 4;
/// Saved JSON size limit (an NVS string holds up to 4000 bytes).
const MAX_JSON: usize = 3900;
/// Runs kept for the web page.
const HISTORY: usize = 30;
/// A rule runs at most once in this time (loops, chattering sensors).
const COOLDOWN: Duration = Duration::from_secs(10);
/// Vietnam time.
const TZ_OFFSET: i64 = 7 * 3600;

// ---------------------------------------------------------------- model

/// What starts a rule.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum Trigger {
    /// Every chosen weekday at `at` (minutes after midnight).
    Time {
        at: u16,
        /// Bit 0 = Monday … bit 6 = Sunday.
        #[serde(default = "all_days")]
        days: u8,
    },
}

/// One thing to do.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum Step {
    /// Command to a widget (by id): open / stop / close / on / off / toggle.
    W { w: String, a: String },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rule {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default = "yes")]
    pub on: bool,
    pub when: Trigger,
    #[serde(rename = "do", default)]
    pub steps: Vec<Step>,
}

fn yes() -> bool {
    true
}
fn all_days() -> u8 {
    0x7f
}

static RULES: Mutex<Vec<Rule>> = Mutex::new(Vec::new());
static GEN: AtomicU32 = AtomicU32::new(0);

pub fn get() -> Vec<Rule> {
    RULES.lock().unwrap().clone()
}

// ---------------------------------------------------------------- time

/// Seconds since 1970 in Vietnam time, None until SNTP has set the clock.
pub fn local_now() -> Option<i64> {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64;
    (t > 1_700_000_000).then_some(t + TZ_OFFSET)
}

/// Weekday of a local time: 0 = Monday … 6 = Sunday (1970-01-01 was a Thursday).
fn weekday(local: i64) -> u8 {
    ((local.div_euclid(86_400) + 3) % 7) as u8
}

/// Minutes after local midnight.
fn minute_of_day(local: i64) -> u16 {
    (local.rem_euclid(86_400) / 60) as u16
}

fn hhmm(m: u16) -> String {
    format!("{}:{:02}", m / 60, m % 60)
}

fn days_text(d: u8) -> String {
    const N: [&str; 7] = ["T2", "T3", "T4", "T5", "T6", "T7", "CN"];
    match d & 0x7f {
        0x7f => "hằng ngày".into(),
        0x1f => "T2–T6".into(),
        0x60 => "T7, CN".into(),
        d => (0..7).filter(|i| d & (1 << i) != 0).map(|i| N[i]).collect::<Vec<_>>().join(", "),
    }
}

// ---------------------------------------------------------------- load / save / check

fn new_id(taken: &[Rule]) -> String {
    loop {
        let id = format!("{:06x}", unsafe { esp_idf_svc::sys::esp_random() } & 0xff_ffff);
        if !taken.iter().any(|r| r.id == id) {
            return id;
        }
    }
}

fn clip(s: &str, max: usize) -> String {
    let s = s.trim();
    let mut end = s.len().min(max);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}

/// Commands a widget kind takes.
fn act_ok(kind: Kind, a: Act) -> bool {
    match kind {
        Kind::Shutter => matches!(a, Act::Open | Act::Stop | Act::Close),
        Kind::Switch => matches!(a, Act::On | Act::Off | Act::Toggle),
        _ => false,
    }
}

/// Why this rule cannot run as it is now (widget deleted, wrong command…), None = fine.
pub fn problem(r: &Rule) -> Option<String> {
    let list = widgets::get();
    let widget = |id: &str| list.iter().find(|w| w.id == id);
    if r.steps.is_empty() {
        return Some("Chưa có hành động nào".into());
    }
    for s in &r.steps {
        match s {
            Step::W { w, a } => {
                let Some(wd) = widget(w) else { return Some("Widget trong hành động đã bị xoá".into()) };
                match Act::parse(a) {
                    Some(a) if act_ok(wd.kind, a) => {}
                    _ => return Some(format!("{}: lệnh \"{a}\" không hợp lệ", wd.name)),
                }
            }
        }
    }
    None
}

/// Validate a JSON array of rules from the web page. Rules unchanged from the saved list may point
/// at a deleted widget (they stay, shown with an error); new or edited ones may not.
pub fn parse(j: &Value) -> Result<Vec<Rule>, String> {
    let arr = j.as_array().ok_or("Cần một danh sách kịch bản")?;
    if arr.len() > MAX_RULES {
        return Err(format!("Tối đa {MAX_RULES} kịch bản"));
    }
    let saved = get();
    let mut out: Vec<Rule> = Vec::new();
    for (i, v) in arr.iter().enumerate() {
        let mut r: Rule = serde_json::from_value(v.clone()).map_err(|e| format!("Kịch bản thứ {}: {e}", i + 1))?;
        let label = |r: &Rule| if r.name.is_empty() { format!("Kịch bản thứ {}", i + 1) } else { r.name.clone() };
        r.id = r.id.chars().filter(|c| c.is_ascii_alphanumeric()).take(8).collect::<String>().to_ascii_lowercase();
        r.name = clip(&r.name, 40);
        if r.name.is_empty() {
            r.name = format!("Kịch bản {}", i + 1);
        }
        match &mut r.when {
            Trigger::Time { at, days } => {
                if *at >= 24 * 60 {
                    return Err(format!("{}: giờ không hợp lệ", label(&r)));
                }
                *days &= 0x7f;
                if *days == 0 {
                    return Err(format!("{}: chưa chọn ngày nào", label(&r)));
                }
            }
        }
        if r.steps.len() > MAX_STEPS {
            return Err(format!("{}: tối đa {MAX_STEPS} hành động", label(&r)));
        }
        let unchanged = !r.id.is_empty() && saved.iter().any(|s| *s == r);
        if !unchanged {
            if let Some(p) = problem(&r) {
                return Err(format!("{}: {p}", label(&r)));
            }
        }
        if r.id.is_empty() || out.iter().any(|o| o.id == r.id) {
            r.id = new_id(&out);
        }
        out.push(r);
    }
    Ok(out)
}

pub fn load() {
    let list = config::load_str(NVS_KEY)
        .and_then(|s| match serde_json::from_str::<Vec<Rule>>(&s) {
            Ok(l) => Some(l),
            Err(e) => {
                log::error!("stored rules invalid: {e}");
                None
            }
        })
        .unwrap_or_default();
    log::info!("{} rules", list.len());
    *RULES.lock().unwrap() = list;
    GEN.fetch_add(1, Ordering::Relaxed);
}

/// Replace the whole list, persist it and apply it live.
pub fn set(list: Vec<Rule>) -> Result<(), String> {
    let s = serde_json::to_string(&list).map_err(|e| e.to_string())?;
    if s.len() > MAX_JSON {
        return Err("Danh sách kịch bản quá dài, bớt kịch bản hoặc rút gọn tên / nội dung".into());
    }
    if !config::save_str(NVS_KEY, &s) {
        return Err("Lỗi lưu NVS".into());
    }
    *RULES.lock().unwrap() = list;
    GEN.fetch_add(1, Ordering::Relaxed);
    Ok(())
}

// ---------------------------------------------------------------- history

struct Run {
    /// Uptime (s) and local time (0 = clock not set) of the run.
    up: u64,
    local: i64,
    name: String,
    why: String,
    ok: bool,
    text: String,
}

static HIST: Mutex<VecDeque<Run>> = Mutex::new(VecDeque::new());

fn uptime() -> u64 {
    (unsafe { esp_idf_svc::sys::esp_timer_get_time() } / 1_000_000) as u64
}

fn record(name: &str, why: &str, ok: bool, text: String) {
    if ok {
        log::info!("rule: {name} ({why}): {text}");
    } else {
        log::warn!("rule: {name} ({why}): {text}");
    }
    let mut h = HIST.lock().unwrap();
    if h.len() >= HISTORY {
        h.pop_front();
    }
    h.push_back(Run { up: uptime(), local: local_now().unwrap_or(0), name: name.into(), why: why.into(), ok, text });
}

/// GET /api/rules: rules (+ what is wrong with each), recent runs, clock.
pub fn status_json() -> Value {
    let rules = get();
    let problems: Vec<Value> = rules.iter().map(|r| problem(r).map_or(Value::Null, Value::from)).collect();
    let now = uptime();
    let hist: Vec<Value> = HIST
        .lock()
        .unwrap()
        .iter()
        .rev()
        .map(|r| json!({ "ago": now.saturating_sub(r.up), "local": r.local, "name": r.name, "why": r.why, "ok": r.ok, "text": r.text }))
        .collect();
    json!({ "rules": rules, "problems": problems, "history": hist, "now": local_now(), "max": MAX_RULES })
}

// ---------------------------------------------------------------- engine

/// Rules asked to run now from the web page ("Chạy thử").
static MANUAL: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());

/// Queue a test run of rule `id` (conditions and cool-down skipped). Err = no such rule.
pub fn run_now(id: &str) -> Result<(), String> {
    if !RULES.lock().unwrap().iter().any(|r| r.id == id) {
        return Err("Không có kịch bản này".into());
    }
    let mut q = MANUAL.lock().unwrap();
    if q.len() < 8 {
        q.push_back(id.to_string());
    }
    Ok(())
}

/// Do the steps of `r` now; returns (all ok, result text).
fn exec(r: &Rule) -> (bool, String) {
    let list = widgets::get();
    let mut errs: Vec<String> = Vec::new();
    for s in &r.steps {
        match s {
            Step::W { w, a } => {
                let Some(i) = list.iter().position(|x| x.id == *w) else {
                    errs.push("widget đã bị xoá".into());
                    continue;
                };
                let name = &list[i].name;
                match Act::parse(a) {
                    Some(act) => {
                        if let Err(e) = widgets::run(i, act) {
                            errs.push(format!("{name}: {e}"));
                        }
                    }
                    None => errs.push(format!("{name}: lệnh \"{a}\" không hợp lệ")),
                }
            }
        }
    }
    if errs.is_empty() {
        (true, "Đã chạy".into())
    } else {
        (false, errs.join("; "))
    }
}

struct Engine {
    gen: u32,
    rules: Vec<Rule>,
    /// Last minute (local, minutes since 1970) the schedules were checked for.
    minute: Option<i64>,
    /// Last run per rule id (cool-down).
    last_run: Vec<(String, Instant)>,
}

impl Engine {
    fn cooled(&self, id: &str) -> bool {
        !self.last_run.iter().any(|(i, t)| i == id && t.elapsed() < COOLDOWN)
    }

    fn fire(&mut self, r: &Rule, why: &str, manual: bool) {
        if !manual && !self.cooled(&r.id) {
            record(&r.name, why, false, "Bỏ qua: vừa chạy chưa tới 10 giây".into());
            return;
        }
        self.last_run.retain(|(i, _)| *i != r.id);
        self.last_run.push((r.id.clone(), Instant::now()));
        let (ok, text) = exec(r);
        record(&r.name, why, ok, text);
    }

    fn tick(&mut self) {
        if GEN.load(Ordering::Relaxed) != self.gen {
            self.gen = GEN.load(Ordering::Relaxed);
            self.rules = get();
            self.last_run.retain(|(i, _)| self.rules.iter().any(|r| r.id == *i));
        }

        loop {
            let Some(id) = MANUAL.lock().unwrap().pop_front() else { break };
            if let Some(r) = self.rules.iter().find(|r| r.id == id).cloned() {
                self.fire(&r, "Chạy thử", true);
            }
        }

        // schedules: once per new minute; the first minute after boot / clock set is only a mark,
        // so a restart inside the scheduled minute does not run it twice and nothing runs late
        if let Some(now) = local_now() {
            let m = now.div_euclid(60);
            if self.minute.is_some_and(|prev| m > prev) {
                let (mod_, wd) = (minute_of_day(now), weekday(now));
                let due: Vec<Rule> = self
                    .rules
                    .iter()
                    .filter(|r| r.on && matches!(r.when, Trigger::Time { at, days } if at == mod_ && days & (1 << wd) != 0))
                    .cloned()
                    .collect();
                for r in &due {
                    let Trigger::Time { at, days } = r.when;
                    self.fire(r, &format!("Lịch {} {}", hhmm(at), days_text(days)), false);
                }
            }
            if self.minute.is_none_or(|prev| m > prev) {
                self.minute = Some(m);
            }
        }
    }
}

fn task() {
    let mut e = Engine { gen: GEN.load(Ordering::Relaxed).wrapping_sub(1), rules: Vec::new(), minute: None, last_run: Vec::new() };
    loop {
        std::thread::sleep(Duration::from_millis(200));
        e.tick();
    }
}

pub fn start() {
    // no flash writes from this task (NVS is written by the web handler), so PSRAM is fine
    crate::spawn_psram(c"rules", 8192, 4, Some(0), task);
}
