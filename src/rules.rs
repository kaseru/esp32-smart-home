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

use crate::{cam, config, net, tuya, zgw};
use crate::widgets::{self, Act, Kind, Widget};

const NVS_KEY: &str = "rules";
pub const MAX_RULES: usize = 24;
const MAX_STEPS: usize = 4;
const MAX_CONDS: usize = 3;
/// Longest "stays so for" of a widget trigger.
const MAX_HOLD: u32 = 24 * 3600;
/// A connection must stay down this long to count as lost (same as the Telegram notices).
const LINK_GRACE: Duration = Duration::from_secs(120);
/// A widget change within this time after a rule commanded it counts as caused by that rule.
const CAUSE_WINDOW: Duration = Duration::from_secs(15);
/// Rules starting each other: stop at this depth.
const MAX_DEPTH: u8 = 3;
/// Longest wait step.
const MAX_WAIT: u32 = 2 * 3600;
/// Longest Telegram text of a step (bytes).
const MAX_TEXT: usize = 300;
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
    /// A widget turns on / off (switch, contact, shutter open / closed), changes at all, or a sensor
    /// goes above / below `v`; `hold` = only once it stayed so that many seconds.
    W {
        w: String,
        is: String,
        #[serde(default, skip_serializing_if = "is_zero_f")]
        v: f64,
        #[serde(rename = "for", default, skip_serializing_if = "is_zero_u")]
        hold: u32,
    },
    /// Tuya / Zigbee gateway / NVR lost for 2 minutes ("down") or back after that ("up").
    Link { src: String, is: String },
}

/// Extra checks when the trigger fires (all must hold).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum Cond {
    /// Local time in [from, to) (minutes after midnight); from > to spans midnight.
    Time { from: u16, to: u16 },
    /// Weekday mask, bit 0 = Monday.
    Days { days: u8 },
    /// Widget is on / off, or a sensor is above / below `v`.
    W {
        w: String,
        is: String,
        #[serde(default, skip_serializing_if = "is_zero_f")]
        v: f64,
    },
}

/// One thing to do.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum Step {
    /// Command to a widget (by id): open / stop / close / on / off / toggle.
    W { w: String, a: String },
    /// Wait `s` seconds before the next step.
    Wait { s: u32 },
    /// Telegram message through the notification queue; `{sukien}` = what started the rule,
    /// `{ten}` = rule name. Empty = "<rule name>: <what started it>".
    Tg {
        #[serde(default)]
        text: String,
    },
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
    #[serde(rename = "if", default, skip_serializing_if = "Vec::is_empty")]
    pub conds: Vec<Cond>,
    #[serde(rename = "do", default)]
    pub steps: Vec<Step>,
}

fn yes() -> bool {
    true
}
fn all_days() -> u8 {
    0x7f
}
fn is_zero_f(v: &f64) -> bool {
    *v == 0.0
}
fn is_zero_u(v: &u32) -> bool {
    *v == 0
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

/// `is` of a widget trigger / condition fits the widget kind.
fn is_ok(kind: Kind, is: &str, trigger: bool) -> bool {
    match kind {
        Kind::Sensor => matches!(is, "above" | "below"),
        _ => matches!(is, "on" | "off") || (trigger && is == "any"),
    }
}

/// Why this rule cannot run as it is now (widget deleted, wrong command…), None = fine.
pub fn problem(r: &Rule) -> Option<String> {
    let list = widgets::get();
    let widget = |id: &str| list.iter().find(|w| w.id == id).cloned();
    if let Trigger::W { w, is, .. } = &r.when {
        let Some(wd) = widget(w) else { return Some("Widget kích hoạt đã bị xoá".into()) };
        if !is_ok(wd.kind, is, true) {
            return Some(format!("{}: kiểu kích hoạt không hợp với loại widget", wd.name));
        }
    }
    for c in &r.conds {
        if let Cond::W { w, is, .. } = c {
            let Some(wd) = widget(w) else { return Some("Widget trong điều kiện đã bị xoá".into()) };
            if !is_ok(wd.kind, is, false) {
                return Some(format!("{}: điều kiện không hợp với loại widget", wd.name));
            }
        }
    }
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
            Step::Wait { .. } | Step::Tg { .. } => {}
        }
    }
    if r.steps.iter().all(|s| matches!(s, Step::Wait { .. })) {
        return Some("Chỉ có bước chờ, chưa có việc gì để làm".into());
    }
    None
}

/// Shape checks that do not depend on the widget list.
fn check_shape(r: &mut Rule) -> Result<(), String> {
    match &mut r.when {
        Trigger::Time { at, days } => {
            if *at >= 24 * 60 {
                return Err("giờ không hợp lệ".into());
            }
            *days &= 0x7f;
            if *days == 0 {
                return Err("chưa chọn ngày nào".into());
            }
        }
        Trigger::W { is, v, hold, .. } => {
            if !matches!(is.as_str(), "on" | "off" | "any" | "above" | "below") {
                return Err(format!("kiểu kích hoạt \"{is}\" không hợp lệ"));
            }
            if !v.is_finite() {
                return Err("ngưỡng không hợp lệ".into());
            }
            if *hold > MAX_HOLD {
                return Err("thời gian giữ tối đa 24 giờ".into());
            }
            if is == "any" {
                *hold = 0;
            }
        }
        Trigger::Link { src, is } => {
            if !matches!(src.as_str(), "tuya" | "zgw" | "nvr") || !matches!(is.as_str(), "down" | "up") {
                return Err("kết nối không hợp lệ".into());
            }
        }
    }
    if r.conds.len() > MAX_CONDS {
        return Err(format!("tối đa {MAX_CONDS} điều kiện"));
    }
    for c in &mut r.conds {
        match c {
            Cond::Time { from, to } => {
                if *from >= 24 * 60 || *to >= 24 * 60 || from == to {
                    return Err("khung giờ không hợp lệ".into());
                }
            }
            Cond::Days { days } => {
                *days &= 0x7f;
                if *days == 0 {
                    return Err("điều kiện ngày: chưa chọn ngày nào".into());
                }
            }
            Cond::W { is, v, .. } => {
                if !matches!(is.as_str(), "on" | "off" | "above" | "below") || !v.is_finite() {
                    return Err("điều kiện widget không hợp lệ".into());
                }
            }
        }
    }
    if r.steps.len() > MAX_STEPS {
        return Err(format!("tối đa {MAX_STEPS} hành động"));
    }
    for st in &mut r.steps {
        match st {
            Step::Wait { s } if *s == 0 || *s > MAX_WAIT => return Err("bước chờ từ 1 giây đến 2 giờ".into()),
            Step::Tg { text } => *text = clip(text, MAX_TEXT),
            _ => {}
        }
    }
    Ok(())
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
        r.id = r.id.chars().filter(|c| c.is_ascii_alphanumeric()).take(8).collect::<String>().to_ascii_lowercase();
        r.name = clip(&r.name, 40);
        if r.name.is_empty() {
            r.name = format!("Kịch bản {}", i + 1);
        }
        check_shape(&mut r).map_err(|e| format!("{}: {e}", r.name))?;
        let unchanged = !r.id.is_empty() && saved.iter().any(|s| *s == r);
        if !unchanged {
            if let Some(p) = problem(&r) {
                return Err(format!("{}: {p}", r.name));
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

fn dur_text(s: u32) -> String {
    match s {
        0..=59 => format!("{s} giây"),
        60..=3599 if s % 60 == 0 => format!("{} phút", s / 60),
        60..=3599 => format!("{} phút {} giây", s / 60, s % 60),
        _ if s % 3600 == 0 => format!("{} giờ", s / 3600),
        _ => format!("{} giờ {} phút", s / 3600, s % 3600 / 60),
    }
}

fn link_name(src: &str) -> &'static str {
    match src {
        "tuya" => "Tuya",
        "zgw" => "Gateway Zigbee",
        _ => "Đầu thu camera",
    }
}

/// Sensor value with its unit ("35,2°C").
fn value_text(w: &Widget, x: f64) -> String {
    let u = widgets::unit(w);
    let sep = if u.is_empty() || u.starts_with('°') || u.starts_with('%') { "" } else { " " };
    format!("{}{sep}{u}", widgets::fmt_num(x))
}

/// Level of a widget trigger now: true = "is" holds. `prev` gives the sensor thresholds a little
/// hysteresis (2 %), so a value wavering around the threshold does not fire again and again.
fn level(w: &Widget, is: &str, v: f64, prev: Option<bool>) -> Option<bool> {
    match is {
        "on" => widgets::state(w).map(|s| s.0),
        "off" => widgets::state(w).map(|s| !s.0),
        "above" | "below" => {
            let x = widgets::number(w)?;
            let h = (v.abs() * 0.02).max(0.01);
            let was = prev == Some(true);
            Some(if is == "above" { x > if was { v - h } else { v } } else { x < if was { v + h } else { v } })
        }
        _ => None,
    }
}

/// Every condition holds (Err = the first one that does not, in Vietnamese).
fn conds_ok(r: &Rule, list: &[Widget], now: Option<i64>) -> Result<(), String> {
    for c in &r.conds {
        match c {
            Cond::Time { from, to } => {
                let Some(now) = now else { return Err("chưa có giờ".into()) };
                let m = minute_of_day(now);
                let inside = if from < to { (*from..*to).contains(&m) } else { m >= *from || m < *to };
                if !inside {
                    return Err(format!("ngoài khung giờ {}–{}", hhmm(*from), hhmm(*to)));
                }
            }
            Cond::Days { days } => {
                let Some(now) = now else { return Err("chưa có giờ".into()) };
                if days & (1 << weekday(now)) == 0 {
                    return Err(format!("hôm nay không thuộc {}", days_text(*days)));
                }
            }
            Cond::W { w, is, v } => {
                let Some(wd) = list.iter().find(|x| x.id == *w) else { return Err("widget trong điều kiện đã bị xoá".into()) };
                let Some(ok) = level(wd, is, *v, None) else {
                    return Err(format!("chưa đọc được {}", wd.name));
                };
                if !ok {
                    return Err(format!("{} đang {}", wd.name, widgets::text(wd)));
                }
            }
        }
    }
    Ok(())
}

/// A rule run in progress (it may be waiting at a "wait" step).
struct Job {
    rule: Rule,
    why: String,
    depth: u8,
    /// Next step to do, and when.
    next: usize,
    at: Instant,
    errs: Vec<String>,
    /// Reported a "waiting" entry already.
    waited: bool,
}

/// Do the steps of a job from `next` until a wait step (Some = job still waiting) or the end
/// (None, result recorded). Widgets commanded are remembered with the depth of the run (loop guard).
fn advance(mut job: Job, caused: &mut Vec<(String, u8, Instant)>) -> Option<Job> {
    let list = widgets::get();
    while job.next < job.rule.steps.len() {
        let i = job.next;
        job.next += 1;
        match &job.rule.steps[i] {
            Step::W { w, a } => {
                let Some(k) = list.iter().position(|x| x.id == *w) else {
                    job.errs.push("widget đã bị xoá".into());
                    continue;
                };
                let name = &list[k].name;
                match Act::parse(a) {
                    Some(act) => match widgets::run(k, act) {
                        Ok(()) => {
                            caused.retain(|(id, _, _)| id != w);
                            caused.push((w.clone(), job.depth, Instant::now()));
                        }
                        Err(e) => job.errs.push(format!("{name}: {e}")),
                    },
                    None => job.errs.push(format!("{name}: lệnh \"{a}\" không hợp lệ")),
                }
            }
            Step::Tg { text } => {
                let n = crate::notify::get();
                if !n.on || n.token.is_empty() || n.chats.is_empty() {
                    job.errs.push("Telegram: chưa bật thông báo hoặc chưa có người nhận".into());
                    continue;
                }
                let msg = if text.is_empty() {
                    format!("{}: {}", job.rule.name, job.why)
                } else {
                    text.replace("{sukien}", &job.why).replace("{ten}", &job.rule.name)
                };
                crate::notify::push(format!("⚙️ {msg}"));
            }
            Step::Wait { s } => {
                job.at = Instant::now() + Duration::from_secs(*s as u64);
                if !job.waited && job.next < job.rule.steps.len() {
                    job.waited = true;
                    let mut t = format!("Đang chờ {} rồi làm tiếp", dur_text(*s));
                    if !job.errs.is_empty() {
                        t = format!("{}; {t}", job.errs.join("; "));
                    }
                    record(&job.rule.name, &job.why, job.errs.is_empty(), t);
                }
                return Some(job);
            }
        }
    }
    let ok = job.errs.is_empty();
    let text = match (ok, job.waited) {
        (true, false) => "Đã chạy".into(),
        (true, true) => "Đã chạy xong".into(),
        (false, _) => job.errs.join("; "),
    };
    record(&job.rule.name, &job.why, ok, text);
    None
}

/// Watch state of a widget trigger.
#[derive(Default)]
struct WState {
    /// Level last seen; None = not read yet (the first value is only a mark, never a change).
    level: Option<bool>,
    /// "any": last state seen.
    last: Option<(bool, String)>,
    /// Level turned true at, waiting for `hold`.
    since: Option<Instant>,
}

#[derive(Default)]
struct LinkWatch {
    since: Option<Instant>,
    lost: bool,
}

const LINKS: [&str; 3] = ["tuya", "zgw", "nvr"];

struct Engine {
    gen: u32,
    rules: Vec<Rule>,
    /// Per rule (same order as `rules`).
    wst: Vec<WState>,
    /// Widget values / list seen (widget triggers are only looked at when they change).
    vgen: u32,
    wgen: u32,
    /// Last minute (local, minutes since 1970) the schedules were checked for.
    minute: Option<i64>,
    /// Last run per rule id (cool-down).
    last_run: Vec<(String, Instant)>,
    links: [LinkWatch; 3],
    last_link: Instant,
    /// Widgets commanded by a rule: (widget id, depth of that run, when).
    caused: Vec<(String, u8, Instant)>,
    /// Runs waiting at a "wait" step.
    jobs: Vec<Job>,
}

impl Engine {
    fn new() -> Self {
        Engine {
            gen: GEN.load(Ordering::Relaxed).wrapping_sub(1),
            rules: Vec::new(),
            wst: Vec::new(),
            vgen: 0,
            wgen: 0,
            minute: None,
            last_run: Vec::new(),
            links: Default::default(),
            last_link: Instant::now(),
            caused: Vec::new(),
            jobs: Vec::new(),
        }
    }

    fn fire(&mut self, r: &Rule, why: &str, depth: u8, manual: bool) {
        if !manual {
            if depth > MAX_DEPTH {
                record(&r.name, why, false, "Dừng: vòng lặp (các kịch bản kích hoạt lẫn nhau)".into());
                return;
            }
            if self.last_run.iter().any(|(i, t)| *i == r.id && t.elapsed() < COOLDOWN) {
                record(&r.name, why, false, "Bỏ qua: vừa chạy chưa tới 10 giây".into());
                return;
            }
            if let Err(e) = conds_ok(r, &widgets::get(), local_now()) {
                record(&r.name, why, false, format!("Bỏ qua: {e}"));
                return;
            }
        }
        self.last_run.retain(|(i, _)| *i != r.id);
        self.last_run.push((r.id.clone(), Instant::now()));
        // started again while waiting: start over from the first step ("light on, off in 5 min"
        // keeps the light on while there is movement)
        self.jobs.retain(|j| j.rule.id != r.id);
        let job = Job { rule: r.clone(), why: why.into(), depth, next: 0, at: Instant::now(), errs: Vec::new(), waited: false };
        if let Some(j) = advance(job, &mut self.caused) {
            self.jobs.push(j);
        }
    }

    /// Depth of a run started by a change of widget `id`: one more than the rule that commanded it lately.
    fn depth_for(&self, id: &str) -> u8 {
        self.caused.iter().find(|(w, _, t)| w == id && t.elapsed() < CAUSE_WINDOW).map_or(1, |(_, d, _)| d + 1)
    }

    fn schedules(&mut self) {
        // once per new minute; the first minute after boot / clock set is only a mark, so a
        // restart inside the scheduled minute does not run it twice and nothing runs late
        let Some(now) = local_now() else { return };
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
                if let Trigger::Time { at, days } = r.when {
                    self.fire(r, &format!("Lịch {} {}", hhmm(at), days_text(days)), 1, false);
                }
            }
        }
        if self.minute.is_none_or(|prev| m > prev) {
            self.minute = Some(m);
        }
    }

    fn widget_triggers(&mut self) {
        let (vg, wg) = (widgets::values_gen(), widgets::gen());
        let waiting = self.wst.iter().any(|s| s.since.is_some());
        if vg == self.vgen && wg == self.wgen && !waiting {
            return;
        }
        (self.vgen, self.wgen) = (vg, wg);
        let list = widgets::get();
        let mut due: Vec<(usize, String)> = Vec::new();
        for (i, r) in self.rules.iter().enumerate() {
            let Trigger::W { w, is, v, hold } = &r.when else { continue };
            if !r.on {
                continue;
            }
            let Some(wd) = list.iter().find(|x| x.id == *w) else { continue };
            let st = &mut self.wst[i];
            if is == "any" {
                let Some(cur) = widgets::state(wd) else { continue };
                if st.last.as_ref().is_some_and(|l| *l != cur) {
                    due.push((i, format!("{}: {}", wd.name, cur.1)));
                }
                st.last = Some(cur);
                continue;
            }
            let Some(lvl) = level(wd, is, *v, st.level) else { continue };
            let prev = st.level.replace(lvl);
            if !lvl {
                st.since = None;
                continue;
            }
            if prev == Some(false) {
                if *hold == 0 {
                    due.push((i, String::new()));
                    continue;
                }
                st.since = Some(Instant::now());
            }
            if st.since.is_some_and(|t| t.elapsed() >= Duration::from_secs(*hold as u64)) {
                st.since = None;
                due.push((i, String::new()));
            }
        }
        for (i, mut why) in due {
            let r = self.rules[i].clone();
            let Trigger::W { w, is, v, hold } = &r.when else { continue };
            let Some(wd) = list.iter().find(|x| x.id == *w) else { continue };
            if why.is_empty() {
                why = match is.as_str() {
                    "above" | "below" => format!(
                        "{} {} {} {}",
                        wd.name,
                        widgets::number(wd).map_or("–".into(), |x| value_text(wd, x)),
                        if is == "above" { ">" } else { "<" },
                        value_text(wd, *v)
                    ),
                    _ => format!("{}: {}", wd.name, widgets::text(wd)),
                };
                if *hold > 0 {
                    why += &format!(" (đủ {})", dur_text(*hold));
                }
            }
            let depth = self.depth_for(w);
            self.fire(&r, &why, depth, false);
        }
    }

    fn link_triggers(&mut self) {
        if self.last_link.elapsed() < Duration::from_secs(1) {
            return;
        }
        self.last_link = Instant::now();
        // while the panel's own Wi-Fi is down every source looks down: wait
        if net::sta_state() != net::StaState::Connected {
            return;
        }
        let c = config::get();
        let mut events: Vec<(&str, &str)> = Vec::new();
        for (i, src) in LINKS.iter().enumerate() {
            let (used, down) = match *src {
                "tuya" => (tuya::configured(), !tuya::connected()),
                "zgw" => (zgw::configured(), !zgw::connected()),
                _ => (!c.nvr_host.is_empty() && c.show_cam != 0, cam::state() == cam::CamState::Error),
            };
            let lw = &mut self.links[i];
            if !used {
                *lw = LinkWatch::default();
            } else if down {
                let t = *lw.since.get_or_insert_with(Instant::now);
                if !lw.lost && t.elapsed() >= LINK_GRACE {
                    lw.lost = true;
                    events.push((src, "down"));
                }
            } else {
                if lw.lost {
                    events.push((src, "up"));
                }
                *lw = LinkWatch::default();
            }
        }
        for (src, ev) in events {
            let due: Vec<Rule> = self
                .rules
                .iter()
                .filter(|r| r.on && matches!(&r.when, Trigger::Link { src: s, is } if s == src && is == ev))
                .cloned()
                .collect();
            let why = format!("{} {}", link_name(src), if ev == "down" { "mất kết nối hơn 2 phút" } else { "đã kết nối lại" });
            for r in &due {
                self.fire(r, &why, 1, false);
            }
        }
    }

    fn tick(&mut self) {
        if GEN.load(Ordering::Relaxed) != self.gen {
            // edited: every widget trigger starts over from the values now (nothing fires for the edit)
            self.gen = GEN.load(Ordering::Relaxed);
            self.rules = get();
            self.wst = self.rules.iter().map(|_| WState::default()).collect();
            self.wgen = self.wgen.wrapping_sub(1);
            self.last_run.retain(|(i, _)| self.rules.iter().any(|r| r.id == *i));
            // a waiting run of a rule that was edited or deleted stops
            let rules = &self.rules;
            self.jobs.retain(|j| {
                let keep = rules.iter().any(|r| *r == j.rule);
                if !keep {
                    record(&j.rule.name, &j.why, false, "Huỷ phần đang chờ: kịch bản đã sửa hoặc xoá".into());
                }
                keep
            });
        }
        self.caused.retain(|(_, _, t)| t.elapsed() < CAUSE_WINDOW);

        loop {
            let Some(id) = MANUAL.lock().unwrap().pop_front() else { break };
            if let Some(r) = self.rules.iter().find(|r| r.id == id).cloned() {
                self.fire(&r, "Chạy thử", 1, true);
            }
        }
        let now = Instant::now();
        if self.jobs.iter().any(|j| j.at <= now) {
            let (ready, wait): (Vec<Job>, Vec<Job>) = std::mem::take(&mut self.jobs).into_iter().partition(|j| j.at <= now);
            self.jobs = wait;
            for j in ready {
                if let Some(j) = advance(j, &mut self.caused) {
                    self.jobs.push(j);
                }
            }
        }
        self.schedules();
        self.widget_triggers();
        self.link_triggers();
    }
}

fn task() {
    let mut e = Engine::new();
    loop {
        std::thread::sleep(Duration::from_millis(200));
        e.tick();
    }
}

pub fn start() {
    // no flash writes from this task (NVS is written by the web handler), so PSRAM is fine
    crate::spawn_psram(c"rules", 8192, 4, Some(0), task);
}
