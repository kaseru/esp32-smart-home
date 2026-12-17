//! Widgets: the devices shown on the panel and the web page (shutter, switch, sensors), either a
//! Tuya DP (Tuya LAN) or a "thing" of the Zigbee gateway (`src = "zgw"`, see zgw.rs).
//! Configured from the web page, stored as one JSON string in NVS ("app"/"widgets"), applied live.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::{self, Config};

/// Upper bound so the Tuya query round and the NVS string stay small.
pub const MAX: usize = 12;
const NVS_KEY: &str = "widgets";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// Roller shutter / curtain: one DP taking open / stop / close values.
    Shutter,
    /// On/off DP (boolean).
    Switch,
    /// Numeric DP shown as value / scale + unit.
    Sensor,
    /// Boolean DP shown as on_text / off_text (door contact, motion…).
    Contact,
}

impl Kind {
    /// Has buttons on the panel bar.
    pub fn is_control(self) -> bool {
        matches!(self, Kind::Shutter | Kind::Switch)
    }
}

fn one() -> u8 {
    1
}
fn one16() -> u16 {
    1
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Widget {
    /// Short id that never changes (rules point at it); made when the widget is created.
    #[serde(default)]
    pub id: String,
    pub name: String,
    pub kind: Kind,
    /// Zigbee node id behind the gateway; empty = the Wi-Fi device itself (tuya_id).
    #[serde(default)]
    pub cid: String,
    #[serde(default = "one")]
    pub dp: u8,
    // shutter
    #[serde(default)]
    pub open: String,
    #[serde(default)]
    pub stop: String,
    #[serde(default)]
    pub close: String,
    // sensor: shown value = raw / scale (10 -> one decimal)
    #[serde(default = "one16")]
    pub scale: u16,
    #[serde(default)]
    pub unit: String,
    // contact
    #[serde(default)]
    pub on_text: String,
    #[serde(default)]
    pub off_text: String,
    /// Sensors: show as floating text over the video.
    #[serde(default)]
    pub overlay: bool,
    /// "" = Tuya (cid + dp), "zgw" = Zigbee gateway (thing + field).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub src: String,
    /// Gateway thing id `<ieee hex>-<ep>`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub thing: String,
    /// Gateway sensors: key of the thing's `state` shown (`temperature`, `humidity`, `power`…;
    /// `battery` = the thing's battery %). Contacts: default `active`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub field: String,
    /// Telegram message on change (notify.rs): 0 off, 1 every change, 2 only when it turns on / opens.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub notify: u8,
    /// Apple Home (homekit.rs): "" = default, "off" = not shown; switches "outlet"; contacts
    /// "leak" / "smoke" / "motion" / "occupancy"; sensors "temp" / "humid".
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub hk: String,
}

fn is_zero(v: &u8) -> bool {
    *v == 0
}

/// At most `max` bytes, cut on a char boundary.
fn clip(s: &str, max: usize) -> String {
    let s = s.trim();
    let mut end = s.len().min(max);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}

impl Widget {
    fn sanitize(mut self) -> Self {
        self.id = self.id.chars().filter(|c| c.is_ascii_alphanumeric()).take(8).collect::<String>().to_ascii_lowercase();
        self.name = clip(&self.name, 40);
        self.cid = clip(&self.cid, 23);
        self.dp = self.dp.max(1);
        self.scale = self.scale.max(1);
        self.unit = clip(&self.unit, 8);
        for v in [&mut self.open, &mut self.stop, &mut self.close] {
            *v = clip(v, 11);
        }
        if self.kind == Kind::Shutter {
            for (v, d) in [(&mut self.open, "open"), (&mut self.stop, "stop"), (&mut self.close, "close")] {
                if v.is_empty() {
                    *v = d.into();
                }
            }
        }
        self.on_text = clip(&self.on_text, 24);
        self.off_text = clip(&self.off_text, 24);
        if self.kind == Kind::Contact {
            if self.on_text.is_empty() {
                self.on_text = "Bật".into();
            }
            if self.off_text.is_empty() {
                self.off_text = "Tắt".into();
            }
        }
        self.src = if self.src == "zgw" { "zgw".into() } else { String::new() };
        self.thing = clip(&self.thing, 23);
        self.field = clip(&self.field, 15);
        self.notify = if self.kind == Kind::Sensor { 0 } else { self.notify.min(2) };
        let hk_ok: &[&str] = match self.kind {
            Kind::Switch => &["off", "outlet"],
            Kind::Shutter => &["off"],
            Kind::Contact => &["off", "leak", "smoke", "motion", "occupancy"],
            Kind::Sensor => &["off", "temp", "humid"],
        };
        if !hk_ok.contains(&self.hk.as_str()) {
            self.hk.clear();
        }
        if self.is_zgw() {
            if self.field.is_empty() {
                self.field = match self.kind {
                    Kind::Sensor => "temperature",
                    Kind::Contact => "active",
                    _ => "",
                }
                .into();
            }
        } else {
            self.thing.clear();
            self.field.clear();
        }
        if self.name.is_empty() {
            self.name = if self.is_zgw() { self.thing.clone() } else { format!("DP {}", self.dp) };
        }
        self
    }

    pub fn is_zgw(&self) -> bool {
        self.src == "zgw"
    }
}

static LIST: Mutex<Vec<Widget>> = Mutex::new(Vec::new());
/// Bumped on every change of the list, so the panel and the Tuya task can pick it up.
static GEN: AtomicU32 = AtomicU32::new(0);

pub fn get() -> Vec<Widget> {
    LIST.lock().unwrap().clone()
}
pub fn gen() -> u32 {
    GEN.load(Ordering::Relaxed)
}

/// Widgets equivalent to the pre-widget configuration (door switch + optional door sensor).
fn migrate(c: &Config) -> Vec<Widget> {
    let mut v = Vec::new();
    if c.tuya_ip.is_empty() {
        return v;
    }
    let base = Widget {
        id: String::new(),
        name: String::new(),
        kind: Kind::Shutter,
        cid: String::new(),
        dp: 1,
        open: String::new(),
        stop: String::new(),
        close: String::new(),
        scale: 1,
        unit: String::new(),
        on_text: String::new(),
        off_text: String::new(),
        overlay: false,
        src: String::new(),
        thing: String::new(),
        field: String::new(),
        notify: 0,
        hk: String::new(),
    };
    // fixed ids: this list is built again on every boot until the user saves a widget list
    v.push(Widget {
        id: "door".into(),
        name: "Cửa cuốn".into(),
        cid: c.tuya_cid.clone(),
        dp: c.tuya_dp,
        open: c.tuya_open.clone(),
        stop: c.tuya_stop.clone(),
        close: c.tuya_close.clone(),
        ..base.clone()
    });
    if !c.tuya_door_cid.is_empty() {
        v.push(Widget {
            name: "Cảm biến cửa".into(),
            id: "doorsens".into(),
            kind: Kind::Contact,
            cid: c.tuya_door_cid.clone(),
            on_text: "Mở".into(),
            off_text: "Đóng".into(),
            overlay: true,
            ..base
        });
    }
    v.into_iter().map(Widget::sanitize).collect()
}

fn new_id() -> String {
    format!("{:06x}", unsafe { esp_idf_svc::sys::esp_random() } & 0xff_ffff)
}

/// Give a new id to widgets without one (new, or saved by an older version) and to repeats.
fn give_ids(list: &mut [Widget]) {
    for i in 0..list.len() {
        if list[i].id.is_empty() || list[..i].iter().any(|w| w.id == list[i].id) {
            list[i].id = loop {
                let id = new_id();
                if !list.iter().any(|w| w.id == id) {
                    break id;
                }
            };
        }
    }
}

/// Position of the widget with this id now.
pub fn index_of(id: &str) -> Option<usize> {
    LIST.lock().unwrap().iter().position(|w| w.id == id)
}

/// Load from NVS, or build from the old door settings on the first boot of this version.
pub fn load() {
    let mut save = false;
    let list = match config::load_str(NVS_KEY) {
        Some(s) => match parse(&serde_json::from_str(&s).unwrap_or(Value::Null)) {
            Ok(l) => {
                // saved before widgets had ids: parse() just made them, keep them
                save = serde_json::from_str::<Vec<Value>>(&s).is_ok_and(|a| a.iter().any(|w| w.get("id").is_none()));
                l
            }
            Err(e) => {
                log::error!("stored widgets invalid ({e}), using the door settings");
                migrate(&config::get())
            }
        },
        None => migrate(&config::get()),
    };
    log::info!("{} widgets", list.len());
    if save && !list.is_empty() {
        match serde_json::to_string(&list) {
            Ok(s) if config::save_str(NVS_KEY, &s) => log::info!("widgets: ids saved"),
            _ => log::error!("widgets: could not save ids"),
        }
    }
    *LIST.lock().unwrap() = list;
    GEN.fetch_add(1, Ordering::Relaxed);
}

/// Validate a JSON array of widgets.
pub fn parse(j: &Value) -> Result<Vec<Widget>, String> {
    let arr = j.as_array().ok_or("Cần một danh sách widget")?;
    if arr.len() > MAX {
        return Err(format!("Tối đa {MAX} widget"));
    }
    let mut list = arr
        .iter()
        .enumerate()
        .map(|(i, w)| {
            let w = serde_json::from_value::<Widget>(w.clone())
                .map(Widget::sanitize)
                .map_err(|e| format!("Widget thứ {}: {e}", i + 1))?;
            if w.is_zgw() && w.thing.is_empty() {
                return Err(format!("Widget thứ {}: chưa chọn thiết bị của gateway Zigbee", i + 1));
            }
            Ok(w)
        })
        .collect::<Result<Vec<_>, String>>()?;
    give_ids(&mut list);
    Ok(list)
}

/// Replace the whole list, persist it and apply it live.
pub fn set(list: Vec<Widget>) -> Result<(), String> {
    let s = serde_json::to_string(&list).map_err(|e| e.to_string())?;
    if s.len() > 3800 {
        return Err("Danh sách widget quá dài, bớt widget hoặc rút gọn tên".into());
    }
    if !config::save_str(NVS_KEY, &s) {
        return Err("Lỗi lưu NVS".into());
    }
    crate::homekit::assign_aids(&list);
    *LIST.lock().unwrap() = list;
    GEN.fetch_add(1, Ordering::Relaxed);
    Ok(())
}

pub fn to_json(list: &[Widget]) -> Value {
    serde_json::to_value(list).unwrap_or(Value::Array(Vec::new()))
}

// ---------------------------------------------------------------- live state / commands

/// Raw value last reported for this widget (Tuya DP, or the gateway thing's state field).
/// None while its source is disconnected, so the panel never shows stale values as live.
pub fn raw(w: &Widget) -> Option<Value> {
    if !w.is_zgw() {
        return crate::tuya::value(&w.cid, w.dp);
    }
    if !crate::zgw::connected() {
        return None;
    }
    let t = crate::zgw::thing(&w.thing)?;
    let v = match (w.kind, w.field.as_str()) {
        (_, "battery") => t.get("battery"),
        (Kind::Switch, _) => t["state"].get("on"),
        (Kind::Shutter, _) => t["state"].get("position"),
        (_, f) => t["state"].get(f),
    };
    v.filter(|v| !v.is_null()).cloned()
}

/// Gateway thing behind the widget reported offline (a mains device stopped answering).
pub fn zgw_offline(w: &Widget) -> bool {
    w.is_zgw() && crate::zgw::connected() && crate::zgw::thing(&w.thing).is_some_and(|t| t["online"] == false)
}

/// Counter that changes whenever any shown value may have changed (panel redraw).
pub fn values_gen() -> u32 {
    crate::tuya::values_gen().wrapping_add(crate::zgw::gen())
}

/// Some widget uses Tuya / the gateway.
fn uses(zgw: bool) -> bool {
    get().iter().any(|w| w.is_zgw() == zgw)
}

/// Widgets need a source that is not configured or not connected: short text for the panel
/// ("Tuya: mất kết nối"), None when every used source is fine.
pub fn link_problem() -> Option<&'static str> {
    if uses(false) {
        if !crate::tuya::configured() {
            return Some("Chưa cài Tuya");
        }
        if !crate::tuya::connected() {
            return Some("Tuya: mất kết nối");
        }
    }
    if uses(true) {
        if !crate::zgw::configured() {
            return Some("Chưa cài gateway");
        }
        if !crate::zgw::connected() {
            return Some("Gateway: mất kết nối");
        }
    }
    None
}

/// The source of widget `w` is connected (buttons usable).
pub fn link_up(w: &Widget) -> bool {
    if w.is_zgw() {
        crate::zgw::connected()
    } else {
        crate::tuya::connected()
    }
}

/// Number with up to 2 decimals depending on its size, Vietnamese decimal comma ("23,5", "0,27", "228").
fn plain(n: f64) -> String {
    let dec = match n.abs() {
        a if a >= 100.0 => 0,
        a if a >= 10.0 => 1,
        _ => 2,
    };
    let s = format!("{n:.dec$}");
    let s = if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s };
    s.replace('.', ",")
}

fn as_bool(v: &Value) -> Option<bool> {
    match v {
        Value::Bool(b) => Some(*b),
        Value::Number(n) => n.as_i64().map(|x| x != 0),
        Value::String(s) => match s.as_str() {
            "true" | "1" | "on" | "open" => Some(true),
            "false" | "0" | "off" | "close" | "closed" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

/// On/off state of a switch or contact widget (None = not reported yet / other kinds).
pub fn is_on(w: &Widget) -> Option<bool> {
    match w.kind {
        Kind::Switch | Kind::Contact => raw(w).as_ref().and_then(as_bool),
        _ => None,
    }
}

/// On/off state of a switch, contact or shutter worth reporting: (is "on" / open, text).
/// Zigbee shutters only at the end positions; sensors: None.
pub fn state(w: &Widget) -> Option<(bool, String)> {
    match w.kind {
        Kind::Contact | Kind::Switch => {
            let on = is_on(w)?;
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
            let p = raw(w)?.as_f64()?;
            if p <= 0.0 {
                Some((false, "Đã đóng".into()))
            } else if p >= 100.0 {
                Some((true, "Đã mở".into()))
            } else {
                None
            }
        }
        Kind::Shutter => {
            let v = raw(w)?;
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

/// Value of a sensor widget in the unit shown (raw / scale), None when not reported / not a number.
pub fn number(w: &Widget) -> Option<f64> {
    if w.kind != Kind::Sensor {
        return None;
    }
    let n = match raw(w)? {
        Value::Number(n) => n.as_f64()?,
        Value::String(s) => s.trim().parse::<f64>().ok()?,
        _ => return None,
    };
    Some(if w.is_zgw() && w.scale <= 1 { n } else { n / w.scale.max(1) as f64 })
}

/// Unit shown for a sensor widget.
pub fn unit(w: &Widget) -> &str {
    if w.is_zgw() && w.unit.is_empty() {
        default_unit(&w.field)
    } else {
        &w.unit
    }
}

/// Number the way the panel shows it ("23,5").
pub fn fmt_num(n: f64) -> String {
    plain(n)
}

/// `raw / scale` with as many decimals as the scale has zeros, Vietnamese decimal comma.
fn scaled(raw: f64, scale: u16) -> String {
    let dec = match scale {
        s if s >= 1000 => 3,
        s if s >= 100 => 2,
        s if s >= 10 => 1,
        _ => 0,
    };
    format!("{:.*}", dec, raw / scale.max(1) as f64).replace('.', ",")
}

/// Short state text shown on the panel and the web page ("23,5°C", "Bật", "Cửa đóng", "–").
pub fn text(w: &Widget) -> String {
    if zgw_offline(w) {
        return "Mất kết nối".into();
    }
    let Some(v) = raw(w) else { return "–".into() };
    match w.kind {
        Kind::Shutter if w.is_zgw() => match v.as_f64() {
            Some(p) if p <= 0.0 => "Đã đóng".into(),
            Some(p) if p >= 100.0 => "Đã mở".into(),
            Some(p) => format!("Mở {}%", p.round()),
            None => "–".into(),
        },
        Kind::Shutter => match v.as_str() {
            Some(s) if s == w.open => "Đang mở".into(),
            Some(s) if s == w.close => "Đang đóng".into(),
            Some(s) if s == w.stop => "Đã dừng".into(),
            Some(s) => s.chars().take(11).collect(),
            None => "–".into(),
        },
        Kind::Switch => match as_bool(&v) {
            Some(true) => "Bật".into(),
            Some(false) => "Tắt".into(),
            None => "–".into(),
        },
        Kind::Contact => match as_bool(&v) {
            Some(true) => w.on_text.clone(),
            Some(false) => w.off_text.clone(),
            None => "–".into(),
        },
        Kind::Sensor => {
            let n = match &v {
                Value::Number(n) => n.as_f64(),
                Value::String(s) => s.trim().parse::<f64>().ok(),
                _ => None,
            };
            let Some(n) = n else { return "–".into() };
            let num = if w.is_zgw() && w.scale <= 1 { plain(n) } else { scaled(n, w.scale) };
            let unit = if w.is_zgw() && w.unit.is_empty() { default_unit(&w.field) } else { w.unit.as_str() };
            let sep = if unit.is_empty() || unit.starts_with('°') || unit.starts_with('%') { "" } else { " " };
            format!("{num}{sep}{unit}")
        }
    }
}

/// Unit of a gateway state field when the widget has none.
fn default_unit(field: &str) -> &'static str {
    match field {
        "temperature" => "°C",
        "humidity" | "battery" | "position" => "%",
        "power" => "W",
        "voltage" => "V",
        "current" => "A",
        "energy" => "kWh",
        _ => "",
    }
}

/// What a shutter / switch widget can be told to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Open,
    Stop,
    Close,
    Toggle,
    On,
    Off,
}

impl Act {
    pub fn parse(s: &str) -> Option<Act> {
        Some(match s {
            "open" => Act::Open,
            "stop" => Act::Stop,
            "close" => Act::Close,
            "toggle" => Act::Toggle,
            "on" => Act::On,
            "off" => Act::Off,
            _ => return None,
        })
    }
}

/// Send `a` to widget `i`. Ok = queued; Err = Vietnamese reason.
pub fn run(i: usize, a: Act) -> Result<(), &'static str> {
    let list = get();
    run_on(list.get(i).ok_or("Không có widget này")?, a)
}

/// Send `a` to widget `w` (also one that is not in the list: Apple Home gateway things).
pub fn run_on(w: &Widget, a: Act) -> Result<(), &'static str> {
    let val = match (w.kind, a) {
        (Kind::Shutter, Act::Open) => Value::from(w.open.as_str()),
        (Kind::Shutter, Act::Stop) => Value::from(w.stop.as_str()),
        (Kind::Shutter, Act::Close) => Value::from(w.close.as_str()),
        (Kind::Switch, Act::On) => Value::Bool(true),
        (Kind::Switch, Act::Off) => Value::Bool(false),
        (Kind::Switch, Act::Toggle) => Value::Bool(!is_on(w).unwrap_or(false)),
        _ => return Err("Widget không hỗ trợ lệnh này"),
    };
    if w.is_zgw() {
        let body = match (w.kind, a) {
            (Kind::Shutter, Act::Open) => serde_json::json!({ "cmd": "open" }),
            (Kind::Shutter, Act::Stop) => serde_json::json!({ "cmd": "stop" }),
            (Kind::Shutter, Act::Close) => serde_json::json!({ "cmd": "close" }),
            (Kind::Switch, Act::On) => serde_json::json!({ "cmd": "on" }),
            (Kind::Switch, Act::Off) => serde_json::json!({ "cmd": "off" }),
            (Kind::Switch, Act::Toggle) => serde_json::json!({ "cmd": "toggle" }),
            _ => return Err("Widget không hỗ trợ lệnh này"),
        };
        if !crate::zgw::configured() {
            return Err("Chưa cài gateway Zigbee");
        }
        if !crate::zgw::send(&w.thing, body) {
            return Err("Chưa kết nối gateway Zigbee");
        }
        return Ok(());
    }
    if !crate::tuya::configured() {
        return Err("Chưa cài kết nối Tuya");
    }
    if !crate::tuya::send_dp(&w.cid, w.dp, val) {
        return Err("Chưa kết nối Tuya");
    }
    Ok(())
}

/// Index of the first shutter (for the legacy /api/door).
pub fn first_shutter() -> Option<usize> {
    get().iter().position(|w| w.kind == Kind::Shutter)
}

/// State of every widget for /api/status.
pub fn status_json() -> Value {
    Value::Array(
        get()
            .iter()
            .map(|w| {
                serde_json::json!({
                    "id": w.id, "name": w.name, "kind": w.kind, "text": text(w), "on": is_on(w), "overlay": w.overlay,
                    "src": if w.is_zgw() { "zgw" } else { "tuya" }, "up": link_up(w),
                })
            })
            .collect(),
    )
}
