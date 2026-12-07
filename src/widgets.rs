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
