//! Notifications to Telegram: a bot (token from @BotFather) sends a message to every chat in the
//! list when a widget changes (per-widget setting `notify`) or something goes wrong on the panel
//! (connection lost for a while, stuck task, low battery, restart).
//!
//! Settings are one JSON string in NVS ("app"/"notify"), applied live. One task watches the state
//! once a second and talks to api.telegram.org over HTTPS (ESP-IDF certificate bundle); the web
//! handlers hand it their Telegram calls too ("Gửi thử", "Tìm chat ID"), so the TLS handshake
//! always runs on its PSRAM stack and never on the web server's small internal one.

use std::collections::VecDeque;
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError, SyncSender};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use embedded_svc::http::Headers;
use esp_idf_svc::http::client::{Configuration, EspHttpConnection};
use esp_idf_svc::http::Method;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::widgets::{self, Kind, Widget};
use crate::{battery, cam, config, net, tuya, zgw};

const NVS_KEY: &str = "notify";
pub const MAX_CHATS: usize = 10;
/// Events kept for the web page.
const HISTORY: usize = 30;
/// Messages waiting to be sent (one per chat); older ones are dropped beyond this.
const MAX_QUEUE: usize = 40;
/// A connection must stay down this long before it is reported (Wi-Fi blips, reboots of the gateway).
const LINK_GRACE: Duration = Duration::from_secs(120);
/// Battery: report at or under LOW, report again only after it went back over RESET or charged.
const BAT_LOW: u8 = 15;
const BAT_RESET: u8 = 25;
/// Flood guard: more than this many changes of one widget within FLOOD_WINDOW mutes it for FLOOD_MUTE.
const FLOOD_MAX: usize = 8;
const FLOOD_WINDOW: Duration = Duration::from_secs(120);
const FLOOD_MUTE: Duration = Duration::from_secs(600);

fn yes() -> bool {
    true
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Chat {
    /// Numeric chat id (negative for groups) or `@channelname`.
    pub id: String,
    /// Label shown on the web page only.
    #[serde(default)]
    pub name: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Settings {
    #[serde(default)]
    pub on: bool,
    /// Bot token `123456:ABC…` (secret: "***" on the web page).
    #[serde(default)]
    pub token: String,
    #[serde(default)]
    pub chats: Vec<Chat>,
    /// Panel restarted (with the reason).
    #[serde(default = "yes")]
    pub ev_boot: bool,
    /// Tuya / Zigbee gateway / NVR camera lost for 2 minutes, and back.
    #[serde(default = "yes")]
    pub ev_link: bool,
    /// A task of the panel is stuck (see main.rs check_stuck).
    #[serde(default = "yes")]
    pub ev_stuck: bool,
    /// Battery under 15 % and not charging.
    #[serde(default = "yes")]
    pub ev_battery: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { on: false, token: String::new(), chats: Vec::new(), ev_boot: true, ev_link: true, ev_stuck: true, ev_battery: true }
    }
}

/// `123456789:AA…` (digits, colon, 30+ url-safe characters).
fn token_ok(t: &str) -> bool {
    let Some((id, key)) = t.split_once(':') else { return false };
    !id.is_empty()
        && id.len() <= 15
        && id.bytes().all(|b| b.is_ascii_digit())
        && (30..=60).contains(&key.len())
        && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// `123456`, `-100123456` or `@channel_name`.
fn chat_id_ok(id: &str) -> bool {
    if let Some(name) = id.strip_prefix('@') {
        return (5..=32).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    }
    let digits = id.strip_prefix('-').unwrap_or(id);
    !digits.is_empty() && digits.len() <= 16 && digits.bytes().all(|b| b.is_ascii_digit())
}

fn clip(s: &str, max: usize) -> String {
    let s = s.trim();
    let mut end = s.len().min(max);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}

impl Settings {
    /// Settings from the web page; `token` "***" keeps the saved one. Err = Vietnamese reason.
    pub fn parse(j: &Value, saved: &Settings) -> Result<Settings, String> {
        let mut s: Settings = serde_json::from_value(j.clone()).map_err(|e| format!("Cài đặt không hợp lệ: {e}"))?;
        s.token = s.token.trim().to_string();
        if s.token == "***" {
            s.token = saved.token.clone();
        }
        if !s.token.is_empty() && !token_ok(&s.token) {
            return Err("Token bot không đúng dạng 123456789:ABC… (lấy từ @BotFather)".into());
        }
        if s.chats.len() > MAX_CHATS {
            return Err(format!("Tối đa {MAX_CHATS} người nhận"));
        }
        let mut seen: Vec<String> = Vec::new();
        for (i, c) in s.chats.iter_mut().enumerate() {
            c.id = c.id.trim().to_string();
            c.name = clip(&c.name, 32);
            if !chat_id_ok(&c.id) {
                return Err(format!("Người nhận thứ {}: chat ID là số (nhóm thì có dấu - ở đầu) hoặc @tên_kênh", i + 1));
            }
            if seen.contains(&c.id) {
                return Err(format!("Chat ID {} bị trùng", c.id));
            }
            seen.push(c.id.clone());
        }
        if s.on && (s.token.is_empty() || s.chats.is_empty()) {
            return Err("Muốn bật thông báo cần nhập token bot và ít nhất một chat ID".into());
        }
        Ok(s)
    }

    /// For the web page: the token is never sent back.
    pub fn masked(&self) -> Value {
        let mut j = serde_json::to_value(self).unwrap_or(Value::Null);
        j["token"] = Value::from(if self.token.is_empty() { "" } else { "***" });
        j
    }
}

static SETTINGS: Mutex<Option<Settings>> = Mutex::new(None);

pub fn get() -> Settings {
    SETTINGS.lock().unwrap().clone().unwrap_or_default()
}

pub fn load() {
    let s = config::load_str(NVS_KEY)
        .and_then(|s| serde_json::from_str::<Settings>(&s).ok())
        .unwrap_or_default();
    log::info!("notify: {} ({} chats)", if s.on { "on" } else { "off" }, s.chats.len());
    *SETTINGS.lock().unwrap() = Some(s);
}

pub fn set(s: Settings) -> Result<(), String> {
    let j = serde_json::to_string(&s).map_err(|e| e.to_string())?;
    if !config::save_str(NVS_KEY, &j) {
        return Err("Lỗi lưu NVS".into());
    }
    *SETTINGS.lock().unwrap() = Some(s);
    Ok(())
}

// ---------------------------------------------------------------- history (web page)

struct Event {
    /// Device uptime (s) when it happened.
    up: u64,
    /// Unix time when it happened, 0 if the clock was not set yet.
    unix: i64,
    text: String,
    /// Chats the message goes to (0 = notifications were off, only recorded).
    total: u8,
    sent: u8,
    failed: u8,
    /// Last Telegram error for this event.
    error: String,
}

static EVENTS: Mutex<VecDeque<(u32, Event)>> = Mutex::new(VecDeque::new());
static NEXT_ID: Mutex<u32> = Mutex::new(1);
/// Last delivery problem (cleared by the next success), shown on the web page.
static LAST_ERROR: Mutex<String> = Mutex::new(String::new());

fn uptime() -> u64 {
    (unsafe { esp_idf_svc::sys::esp_timer_get_time() } / 1_000_000) as u64
}

fn unix_now() -> i64 {
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    if t > 1_700_000_000 {
        t
    } else {
        0 // SNTP not synced yet
    }
}

/// Last delivery problem ("" = none).
pub fn last_error() -> String {
    LAST_ERROR.lock().unwrap().clone()
}

fn update_event(id: u32, f: impl FnOnce(&mut Event)) {
    if let Some((_, e)) = EVENTS.lock().unwrap().iter_mut().find(|(i, _)| *i == id) {
        f(e);
    }
}

/// History + delivery state for GET /api/notify.
pub fn status_json() -> Value {
    let now = uptime();
    let list: Vec<Value> = EVENTS
        .lock()
        .unwrap()
        .iter()
        .rev()
        .map(|(_, e)| {
            json!({ "ago": now.saturating_sub(e.up), "unix": e.unix, "text": e.text,
                    "total": e.total, "sent": e.sent, "failed": e.failed, "error": e.error })
        })
        .collect();
    let queued = OUTBOX.lock().unwrap().len();
    json!({ "events": list, "queued": queued, "error": LAST_ERROR.lock().unwrap().clone() })
}

// ---------------------------------------------------------------- outbox

struct Msg {
    event: u32,
    chat: String,
    text: String,
    /// When the event happened (a late message says how late it is).
    at: Instant,
    tries: u8,
}

static OUTBOX: Mutex<VecDeque<Msg>> = Mutex::new(VecDeque::new());

/// Record an event and queue it for every chat (when notifications are on).
pub fn push(text: String) {
    let s = get();
    let send = s.on && !s.token.is_empty() && !s.chats.is_empty();
    let id = {
        let mut n = NEXT_ID.lock().unwrap();
        *n = n.wrapping_add(1);
        *n
    };
    log::info!("notify: {text}");
    {
        let mut ev = EVENTS.lock().unwrap();
        if ev.len() >= HISTORY {
            ev.pop_front();
        }
        let total = if send { s.chats.len() as u8 } else { 0 };
        ev.push_back((id, Event { up: uptime(), unix: unix_now(), text: text.clone(), total, sent: 0, failed: 0, error: String::new() }));
    }
    if !send {
        return;
    }
    let mut q = OUTBOX.lock().unwrap();
    for c in &s.chats {
        if q.len() >= MAX_QUEUE {
            if let Some(old) = q.pop_front() {
                update_event(old.event, |e| {
                    e.failed += 1;
                    e.error = "Bỏ vì hàng đợi đầy".into();
                });
            }
        }
        q.push_back(Msg { event: id, chat: c.id.clone(), text: text.clone(), at: Instant::now(), tries: 0 });
    }
}

// ---------------------------------------------------------------- Telegram Bot API over HTTPS

/// Telegram error: `retry` = worth trying again later (network, 429, 5xx).
struct TgErr {
    msg: String,
    retry: bool,
    /// Seconds Telegram asked to wait (429).
    after: u64,
}

/// One kept-alive HTTPS connection to api.telegram.org, reused while messages keep coming.
struct Tg {
    conn: Option<(EspHttpConnection, Instant)>,
}

impl Tg {
    fn call(&mut self, token: &str, method: &str, body: &Value) -> Result<Value, TgErr> {
        let r = self.call_once(token, method, body);
        if r.is_err() {
            self.conn = None; // a broken connection is not reused
        }
        r
    }

    fn call_once(&mut self, token: &str, method: &str, body: &Value) -> Result<Value, TgErr> {
        let neterr = |what: &str, e: esp_idf_svc::sys::EspError| TgErr {
            msg: format!("Không kết nối được Telegram ({what}: {e}). Thiết bị cần ra được Internet."),
            retry: true,
            after: 0,
        };
        // Telegram closes idle connections after a while: open a new one rather than fail.
        if self.conn.as_ref().is_some_and(|(_, t)| t.elapsed() > Duration::from_secs(20)) {
            self.conn = None;
        }
        if self.conn.is_none() {
            let c = EspHttpConnection::new(&Configuration {
                timeout: Some(Duration::from_secs(10)),
                buffer_size: Some(2048),
                buffer_size_tx: Some(1024),
                crt_bundle_attach: Some(esp_idf_svc::sys::esp_crt_bundle_attach),
                keep_alive_enable: true,
                ..Default::default()
            })
            .map_err(|e| neterr("tạo kết nối", e))?;
            self.conn = Some((c, Instant::now()));
        }
        let (c, used) = self.conn.as_mut().unwrap();
        *used = Instant::now();
        let url = format!("https://api.telegram.org/bot{token}/{method}");
        let b = body.to_string();
        let len = b.len().to_string();
        c.initiate_request(Method::Post, &url, &[("Content-Type", "application/json"), ("Content-Length", &len)])
            .map_err(|e| neterr("mở", e))?;
        c.write_all(b.as_bytes()).map_err(|e| neterr("gửi", e))?;
        c.initiate_response().map_err(|e| neterr("chờ trả lời", e))?;
        let status = c.status();
        let max = c.content_len().map(|n| n as usize).unwrap_or(64 * 1024).min(64 * 1024);
        let mut out = Vec::with_capacity(max.min(4096));
        let mut buf = [0u8; 1024];
        loop {
            let n = c.read(&mut buf).map_err(|e| neterr("đọc", e))?;
            if n == 0 {
                break;
            }
            out.extend_from_slice(&buf[..n]);
            if out.len() >= max {
                break;
            }
        }
        let j: Value = serde_json::from_slice(&out).unwrap_or(Value::Null);
        if status == 200 && j["ok"] == true {
            return Ok(j["result"].clone());
        }
        let desc = j["description"].as_str().unwrap_or("").to_string();
        let after = j["parameters"]["retry_after"].as_u64().unwrap_or(0);
        let msg = match status {
            401 | 404 => "Token bot sai hoặc bot đã bị xoá".to_string(),
            403 => "Người nhận đã chặn bot hoặc chưa bấm Start với bot".to_string(),
            400 if desc.contains("chat not found") => "Không tìm thấy chat ID (người nhận phải nhắn cho bot trước)".to_string(),
            409 => "Bot đang dùng webhook nên không đọc được tin nhắn mới (xoá webhook bằng deleteWebhook)".to_string(),
            429 => format!("Telegram báo gửi quá nhanh, chờ {after} giây"),
            _ => format!("Telegram báo lỗi {status}: {}", if desc.is_empty() { "không rõ" } else { &desc }),
        };
        Err(TgErr { msg, retry: status == 429 || status >= 500 || status == 0, after })
    }

    fn send(&mut self, token: &str, chat: &str, text: &str) -> Result<(), TgErr> {
        self.call(token, "sendMessage", &json!({ "chat_id": chat, "text": text, "disable_web_page_preview": true })).map(|_| ())
    }
}

/// Chats that wrote to the bot recently (getUpdates keeps ~24 h of unread updates).
fn find_chats(tg: &mut Tg, token: &str) -> Result<Value, String> {
    let r = tg
        .call(token, "getUpdates", &json!({ "limit": 100, "timeout": 0, "allowed_updates": ["message", "channel_post", "my_chat_member"] }))
        .map_err(|e| e.msg)?;
    let mut out: Vec<Value> = Vec::new();
    for u in r.as_array().into_iter().flatten() {
        let chat = ["message", "channel_post", "my_chat_member", "edited_message"]
            .iter()
            .map(|k| &u[*k]["chat"])
            .find(|c| c.is_object());
        let Some(c) = chat else { continue };
        let Some(id) = c["id"].as_i64() else { continue };
        let id = id.to_string();
        if out.iter().any(|x| x["id"] == id.as_str()) {
            continue;
        }
        let name = match c["title"].as_str() {
            Some(t) => t.to_string(),
            None => {
                let n = format!("{} {}", c["first_name"].as_str().unwrap_or(""), c["last_name"].as_str().unwrap_or(""));
                let n = n.trim().to_string();
                if n.is_empty() {
                    c["username"].as_str().map(|u| format!("@{u}")).unwrap_or_default()
                } else {
                    n
                }
            }
        };
        let kind = match c["type"].as_str().unwrap_or("") {
            "private" => "Cá nhân",
            "group" | "supergroup" => "Nhóm",
            "channel" => "Kênh",
            _ => "",
        };
        out.push(json!({ "id": id, "name": clip(&name, 32), "type": kind, "user": c["username"] }));
    }
    let bot = tg.call(token, "getMe", &json!({})).ok();
    Ok(json!({ "chats": out, "bot": bot.as_ref().and_then(|b| b["username"].as_str()) }))
}

// ---------------------------------------------------------------- jobs from the web page

enum Job {
    /// Send a test message to these chats now; reply = per-chat result.
    Test { token: String, chats: Vec<Chat>, reply: SyncSender<Value> },
    /// Chats that wrote to the bot.
    Find { token: String, reply: SyncSender<Result<Value, String>> },
}

static JOBS: OnceLock<SyncSender<Job>> = OnceLock::new();
/// Long enough for a TLS handshake per chat on a slow network.
const JOB_WAIT: Duration = Duration::from_secs(40);

fn job<T>(make: impl FnOnce(SyncSender<T>) -> Job) -> Result<T, String> {
    let (tx, rx) = sync_channel(1);
    let busy = || "Thiết bị đang bận gửi, thử lại sau ít giây".to_string();
    JOBS.get().ok_or_else(busy)?.try_send(make(tx)).map_err(|_| busy())?;
    rx.recv_timeout(JOB_WAIT).map_err(|_| "Telegram chưa trả lời sau 40 giây, kiểm tra Internet của mạng nhà".to_string())
}

/// Test message to `chats` (unsaved settings from the page work too). Err = reason for all.
pub fn test(token: String, chats: Vec<Chat>) -> Result<Value, String> {
    if net::sta_state() != net::StaState::Connected {
        return Err("Thiết bị chưa nối Wi‑Fi".into());
    }
    job(|reply| Job::Test { token, chats, reply })
}

pub fn find(token: String) -> Result<Value, String> {
    if net::sta_state() != net::StaState::Connected {
        return Err("Thiết bị chưa nối Wi‑Fi".into());
    }
    job(|reply| Job::Find { token, reply })?
}

// ---------------------------------------------------------------- watching

/// State of a widget that is worth a message: (is "on" / open, text).
fn widget_state(w: &Widget) -> Option<(bool, String)> {
    match w.kind {
        Kind::Contact | Kind::Switch => {
            let on = widgets::is_on(w)?;
            let text = match (w.kind, on) {
                (Kind::Contact, true) => w.on_text.clone(),
                (Kind::Contact, false) => w.off_text.clone(),
                (_, true) => "Bật".into(),
                (_, false) => "Tắt".into(),
            };
            Some((on, text))
        }
        Kind::Shutter if w.is_zgw() => {
            // only the end positions: a moving cover reports every few percent
            let p = widgets::raw(w)?.as_f64()?;
            if p <= 0.0 {
                Some((false, "Đã đóng".into()))
            } else if p >= 100.0 {
                Some((true, "Đã mở".into()))
            } else {
                None
            }
        }
        Kind::Shutter => {
            let v = widgets::raw(w)?;
            let v = v.as_str()?;
            if v == w.open {
                Some((true, "Đang mở".into()))
            } else if v == w.close {
                Some((false, "Đang đóng".into()))
            } else if v == w.stop {
                Some((false, "Đã dừng".into()))
            } else {
                None
            }
        }
        Kind::Sensor => None,
    }
}

fn icon(w: &Widget, on: bool) -> &'static str {
    match (w.kind, on) {
        (Kind::Shutter, _) => "🚪",
        (Kind::Switch, true) => "💡",
        (Kind::Switch, false) => "⚫",
        (_, true) => "🔔",
        (_, false) => "✅",
    }
}

#[derive(Default)]
struct WidgetWatch {
    /// Last state seen (kept through disconnects, so a change while away is still reported).
    last: Option<(bool, String)>,
    changes: VecDeque<Instant>,
    muted_until: Option<Instant>,
}

/// A connection that must stay down LINK_GRACE before it is reported.
struct Link {
    name: &'static str,
    since: Option<Instant>,
    reported: bool,
}

impl Link {
    const fn new(name: &'static str) -> Self {
        Link { name, since: None, reported: false }
    }

    /// `down` = None when the source is not in use (forget everything).
    fn check(&mut self, down: Option<bool>, detail: impl FnOnce() -> String, on: bool) {
        match down {
            None | Some(false) => {
                if self.reported && down.is_some() && on {
                    push(format!("✅ {}: đã kết nối lại", self.name));
                }
                self.since = None;
                self.reported = false;
            }
            Some(true) => {
                let t = *self.since.get_or_insert_with(Instant::now);
                if !self.reported && t.elapsed() >= LINK_GRACE {
                    self.reported = true;
                    if on {
                        let d = detail();
                        push(format!("⚠️ {}: mất kết nối hơn 2 phút{}", self.name, if d.is_empty() { String::new() } else { format!(" ({d})") }));
                    }
                }
            }
        }
    }
}

struct Watch {
    gen: u32,
    widgets: Vec<WidgetWatch>,
    tuya: Link,
    zgw: Link,
    cam: Link,
    stuck: bool,
    bat_low: bool,
    boot_sent: bool,
    /// Since when the panel's own Wi-Fi is down.
    wifi_down: Option<Instant>,
}

impl Watch {
    fn new() -> Self {
        Watch {
            gen: widgets::gen().wrapping_sub(1),
            widgets: Vec::new(),
            tuya: Link::new("Tuya"),
            zgw: Link::new("Gateway Zigbee"),
            cam: Link::new("Đầu thu camera"),
            stuck: false,
            bat_low: false,
            boot_sent: false,
            wifi_down: None,
        }
    }

    fn tick(&mut self) {
        let s = get();
        let list = widgets::get();
        if widgets::gen() != self.gen {
            // list edited: start over from the current values, nothing to report
            self.gen = widgets::gen();
            self.widgets = list.iter().map(|w| WidgetWatch { last: widget_state(w), ..Default::default() }).collect();
        }
        for (w, st) in list.iter().zip(self.widgets.iter_mut()) {
            let Some(cur) = widget_state(w) else { continue };
            let prev = st.last.replace(cur.clone());
            let Some(prev) = prev else { continue };
            if prev == cur || w.notify == 0 {
                continue;
            }
            if w.notify == 2 && !cur.0 {
                continue; // only "on" / open
            }
            if st.muted_until.is_some_and(|t| Instant::now() < t) {
                continue;
            }
            st.changes.retain(|t| t.elapsed() < FLOOD_WINDOW);
            st.changes.push_back(Instant::now());
            if st.changes.len() > FLOOD_MAX {
                st.muted_until = Some(Instant::now() + FLOOD_MUTE);
                st.changes.clear();
                push(format!("🔕 {}: đổi trạng thái liên tục, tạm ngừng báo 10 phút", w.name));
                continue;
            }
            push(format!("{} {}: {}", icon(w, cur.0), w.name, cur.1));
        }

        // connections: only the sources in use
        let c = config::get();
        let uses_tuya = list.iter().any(|w| !w.is_zgw()) && tuya::configured();
        let uses_zgw = list.iter().any(|w| w.is_zgw()) && zgw::configured();
        let uses_cam = !c.nvr_host.is_empty() && c.show_cam != 0;
        let wifi = net::sta_state() == net::StaState::Connected;
        // While the panel's own Wi-Fi is down every source is down too: freeze the timers, nothing
        // can be sent anyway. A long outage is reported once it is back.
        match (wifi, self.wifi_down) {
            (false, None) => self.wifi_down = Some(Instant::now()),
            (true, Some(t)) => {
                self.wifi_down = None;
                if self.boot_sent && s.ev_link && t.elapsed() >= LINK_GRACE {
                    push(format!("📶 Panel mất Wi‑Fi {} phút, đã kết nối lại", t.elapsed().as_secs().div_ceil(60)));
                }
            }
            _ => {}
        }
        if wifi {
            self.tuya.check(uses_tuya.then(|| !tuya::connected()), String::new, s.ev_link);
            self.zgw.check(uses_zgw.then(|| !zgw::connected()), zgw::error, s.ev_link);
            self.cam.check(uses_cam.then(|| cam::state() == cam::CamState::Error), cam::message, s.ev_link);
        }

        let stuck = crate::stuck();
        if !stuck.is_empty() != self.stuck {
            self.stuck = !stuck.is_empty();
            if s.ev_stuck {
                push(if self.stuck { format!("🛑 Panel bị kẹt: {stuck}") } else { "✅ Panel hết kẹt".into() });
            }
        }

        let b = battery::get();
        if b.present {
            if !self.bat_low && !b.charging && b.level <= BAT_LOW {
                self.bat_low = true;
                if s.ev_battery {
                    push(format!("🪫 Pin panel yếu: còn {}%, cần cắm sạc", b.level));
                }
            } else if self.bat_low && (b.charging || b.level >= BAT_RESET) {
                self.bat_low = false;
            }
        }

        // restart: once the Wi-Fi is up (queued earlier it would wait anyway)
        if !self.boot_sent && wifi {
            self.boot_sent = true;
            if s.ev_boot {
                push(format!("▶️ Panel vừa khởi động (v{}, lý do: {})", env!("CARGO_PKG_VERSION"), crate::reset_reason()));
            }
        }
    }
}

// ---------------------------------------------------------------- task

fn late(at: Instant) -> String {
    let s = at.elapsed().as_secs();
    match s {
        0..=59 => String::new(),
        60..=3599 => format!(" (trễ {} phút)", s / 60),
        _ => format!(" (trễ {} giờ {} phút)", s / 3600, s % 3600 / 60),
    }
}

/// Retry delays after a failed send (seconds); the message is dropped after the last one.
const BACKOFF: [u64; 6] = [5, 15, 30, 60, 300, 900];

fn task(rx: Receiver<Job>) {
    let mut tg = Tg { conn: None };
    let mut watch = Watch::new();
    let mut next_try = Instant::now();
    let mut last_tick = Instant::now() - Duration::from_secs(2);
    loop {
        match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(Job::Test { token, chats, reply }) => {
                let res: Vec<Value> = chats
                    .iter()
                    .map(|c| {
                        let text = format!("🔔 Thử thông báo từ NVR Panel ({}) tới {}", net::ip(), if c.name.is_empty() { &c.id } else { &c.name });
                        match tg.send(&token, &c.id, &text) {
                            Ok(()) => json!({ "id": c.id, "ok": true }),
                            Err(e) => json!({ "id": c.id, "ok": false, "error": e.msg }),
                        }
                    })
                    .collect();
                let _ = reply.try_send(Value::Array(res));
            }
            Ok(Job::Find { token, reply }) => {
                let _ = reply.try_send(find_chats(&mut tg, &token));
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        if last_tick.elapsed() >= Duration::from_secs(1) {
            last_tick = Instant::now();
            watch.tick();
        }

        // outbox: one message per pass, ≥ 1 s apart per chat is Telegram's limit, we stay well under it
        if Instant::now() < next_try || net::sta_state() != net::StaState::Connected {
            continue;
        }
        let Some((event, chat, text, at)) = OUTBOX.lock().unwrap().front().map(|m| (m.event, m.chat.clone(), m.text.clone(), m.at)) else {
            if tg.conn.as_ref().is_some_and(|(_, t)| t.elapsed() > Duration::from_secs(15)) {
                tg.conn = None; // free the TLS buffers when idle
            }
            continue;
        };
        let s = get();
        if !s.on || s.token.is_empty() || !s.chats.iter().any(|c| c.id == chat) {
            // turned off / chat removed meanwhile
            OUTBOX.lock().unwrap().pop_front();
            update_event(event, |e| {
                e.failed += 1;
                e.error = "Đã tắt thông báo hoặc xoá người nhận".into();
            });
            continue;
        }
        match tg.send(&s.token, &chat, &format!("{text}{}", late(at))) {
            Ok(()) => {
                OUTBOX.lock().unwrap().pop_front();
                update_event(event, |e| e.sent += 1);
                LAST_ERROR.lock().unwrap().clear();
                next_try = Instant::now() + Duration::from_millis(300);
            }
            Err(e) => {
                log::warn!("notify: {chat}: {}", e.msg);
                *LAST_ERROR.lock().unwrap() = e.msg.clone();
                let mut q = OUTBOX.lock().unwrap();
                let tries = q.front().map(|m| m.tries).unwrap_or(0);
                if !e.retry || tries as usize >= BACKOFF.len() {
                    q.pop_front();
                    drop(q);
                    update_event(event, |ev| {
                        ev.failed += 1;
                        ev.error = e.msg.clone();
                    });
                    continue;
                }
                if let Some(m) = q.front_mut() {
                    m.tries += 1;
                }
                drop(q);
                update_event(event, |ev| ev.error = e.msg.clone());
                next_try = Instant::now() + Duration::from_secs(e.after.max(BACKOFF[tries as usize]));
            }
        }
    }
}

pub fn start() {
    let (tx, rx) = sync_channel(1);
    let _ = JOBS.set(tx);
    // TLS handshake needs a deep stack; PSRAM is fine (no flash writes in this task)
    crate::spawn_psram(c"notify", 16384, 4, Some(0), move || task(rx));
}
