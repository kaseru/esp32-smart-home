//! Widgets: the Tuya devices shown on the panel and the web page (shutter, switch, sensors).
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
        if self.name.is_empty() {
            self.name = format!("DP {}", self.dp);
        }
        self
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
    };
    v.push(Widget {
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
            kind: Kind::Contact,
            cid: c.tuya_door_cid.clone(),
            on_text: "Cửa đang mở".into(),
            off_text: "Cửa đóng".into(),
            overlay: true,
            ..base
        });
    }
    v.into_iter().map(Widget::sanitize).collect()
}

/// Load from NVS, or build from the old door settings on the first boot of this version.
pub fn load() {
    let list = match config::load_str(NVS_KEY) {
        Some(s) => match parse(&serde_json::from_str(&s).unwrap_or(Value::Null)) {
            Ok(l) => l,
            Err(e) => {
                log::error!("stored widgets invalid ({e}), using the door settings");
                migrate(&config::get())
            }
        },
        None => migrate(&config::get()),
    };
    log::info!("{} widgets", list.len());
    *LIST.lock().unwrap() = list;
    GEN.fetch_add(1, Ordering::Relaxed);
}

/// Validate a JSON array of widgets.
pub fn parse(j: &Value) -> Result<Vec<Widget>, String> {
    let arr = j.as_array().ok_or("Cần một danh sách widget")?;
    if arr.len() > MAX {
        return Err(format!("Tối đa {MAX} widget"));
    }
    arr.iter()
        .enumerate()
        .map(|(i, w)| {
            serde_json::from_value::<Widget>(w.clone())
                .map(Widget::sanitize)
                .map_err(|e| format!("Widget thứ {}: {e}", i + 1))
        })
        .collect()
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
    *LIST.lock().unwrap() = list;
    GEN.fetch_add(1, Ordering::Relaxed);
    Ok(())
}

pub fn to_json(list: &[Widget]) -> Value {
    serde_json::to_value(list).unwrap_or(Value::Array(Vec::new()))
}

// ---------------------------------------------------------------- live state / commands

/// Raw value last reported for this widget's DP.
pub fn raw(w: &Widget) -> Option<Value> {
    crate::tuya::value(&w.cid, w.dp)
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
    let Some(v) = raw(w) else { return "–".into() };
    match w.kind {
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
            let sep = if w.unit.is_empty() || w.unit.starts_with('°') || w.unit.starts_with('%') { "" } else { " " };
            format!("{}{sep}{}", scaled(n, w.scale), w.unit)
        }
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
    let w = list.get(i).ok_or("Không có widget này")?;
    let val = match (w.kind, a) {
        (Kind::Shutter, Act::Open) => Value::from(w.open.as_str()),
        (Kind::Shutter, Act::Stop) => Value::from(w.stop.as_str()),
        (Kind::Shutter, Act::Close) => Value::from(w.close.as_str()),
        (Kind::Switch, Act::On) => Value::Bool(true),
        (Kind::Switch, Act::Off) => Value::Bool(false),
        (Kind::Switch, Act::Toggle) => Value::Bool(!is_on(w).unwrap_or(false)),
        _ => return Err("Widget không hỗ trợ lệnh này"),
    };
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
                    "name": w.name, "kind": w.kind, "text": text(w), "on": is_on(w), "overlay": w.overlay,
                })
            })
            .collect(),
    )
}
