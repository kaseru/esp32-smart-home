//! Persistent configuration, stored as one JSON string in NVS ("app"/"cfg").
//! The format is identical to the C firmware, so existing settings survive the migration.

use std::sync::{Mutex, OnceLock};

use esp_idf_svc::nvs::{EspDefaultNvsPartition, EspNvs, NvsDefault};
use serde_json::{Map, Value};

#[derive(Clone, Debug)]
pub struct Config {
    pub wifi_ssid: String,
    pub wifi_pass: String,
    /// Admin account for the web UI / OTA (login required when admin_pass is set).
    pub admin_user: String,
    pub admin_pass: String,

    pub nvr_host: String,
    /// HTTP port, default 80.
    pub nvr_port: u16,
    pub nvr_user: String,
    pub nvr_pass: String,
    /// 1-based.
    pub nvr_channel: u8,
    /// 0 main, 1 sub.
    pub nvr_subtype: u8,

    pub tuya_ip: String,
    pub tuya_id: String,
    pub tuya_key: String,
    /// "3.3"
    pub tuya_ver: String,
    /// Control DP, usually 1.
    pub tuya_dp: u8,
    /// DP values, usually open/stop/close.
    pub tuya_open: String,
    pub tuya_stop: String,
    pub tuya_close: String,
    /// Zigbee node id of the switch when behind a gateway (tuya_id/key = gateway).
    pub tuya_cid: String,
    /// Optional door contact sensor node id (DP1 true = open).
    pub tuya_door_cid: String,
    /// Zigbee gateway (kaseru/esp32-zigbee-router): `host[:port]`, e.g. zgw.local; empty = not used.
    pub zgw_host: String,
    /// API key created on the gateway's page (`zgw_` + 64 hex).
    pub zgw_key: String,
    /// 1 = use the Zigbee gateway, 0 = keep its settings but stay disconnected.
    pub zgw_on: u8,
    /// 1 = use Tuya LAN, 0 = keep its settings but stay disconnected.
    pub tuya_on: u8,

    // ---- power / heat tuning (applied live, see tune.rs)
    /// Backlight %, 5..100.
    pub bl_level: u8,
    /// 1 = automatic: `bl_level` while in use, `bl_low` after `bl_secs` seconds without a touch.
    pub bl_auto: u8,
    /// Backlight % when nobody touches the screen (automatic), 5..100.
    pub bl_low: u8,
    /// Seconds without a touch before going to `bl_low`, 5..240.
    pub bl_secs: u8,
    /// P4 board with a camera: 1 = motion raises the dimmed screen to `bl_near` (presence.rs),
    /// 2 = the same, but the camera only runs inside the night window (`night_from`..`night_to`).
    pub bl_cam: u8,
    /// Backlight % while someone is near but not touching, `bl_low`..`bl_level`.
    pub bl_near: u8,
    /// Motion sensitivity 0 low / 1 medium / 2 high.
    pub cam_sens: u8,
    /// Wi-Fi power save: 0 off, 1 min modem, 2 max modem.
    pub wifi_ps: u8,
    /// Max frames per second drawn on screen (0 = every decoded frame).
    pub view_fps: u8,
    /// 1 = lower brightness / frame rate / transmit power automatically while the chip is hot.
    pub heat_auto: u8,
    /// View mode: 0 = smooth (decode every frame), 1 = eco (decode key frames only).
    pub view_mode: u8,
    /// CPU clock: 160 or 240 MHz, 0 = automatic (80..240).
    pub cpu_mhz: u16,
    /// Max Wi-Fi transmit power in dBm: 20, 14 or 8.
    pub wifi_txp: u8,
    /// 1 = move to a much stronger access point of the same network when the signal stays weak.
    pub wifi_roam: u8,
    /// 1 = stream the camera, 0 = camera hidden (no stream, the screen shows the widgets).
    pub show_cam: u8,
    /// 1 = show the battery icon on the screen.
    pub show_bat: u8,
    /// Screen rotation in 90° steps (0..=3).
    pub lcd_rot: u8,
    /// Screen rest: minutes without a touch / button press before dimming (0 = never).
    pub idle_min: u8,
    /// Backlight % while resting: 0 = off, else 5..=30.
    pub idle_bl: u8,
    /// Night rest window in local hours [from, to): screen fully dark when not in use.
    /// from == to = no night rest.
    pub night_from: u8,
    pub night_to: u8,
    /// P4 board with a camera, `bl_cam` on: 1 = motion also ends a night rest, 0 = only touch / button / toast.
    pub night_eye: u8,

    // ---- NVR sub-stream encoding written by "Ghi lên đầu thu" (Dahua configManager.cgi)
    pub sub_w: u16,
    pub sub_h: u16,
    pub sub_fps: u8,
    pub sub_kbps: u16,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            wifi_ssid: String::new(),
            wifi_pass: String::new(),
            admin_user: "admin".into(),
            admin_pass: String::new(),
            nvr_host: String::new(),
            nvr_port: 80,
            nvr_user: String::new(),
            nvr_pass: String::new(),
            nvr_channel: 1,
            nvr_subtype: 1,
            tuya_ip: String::new(),
            tuya_id: String::new(),
            tuya_key: String::new(),
            tuya_ver: "3.3".into(),
            tuya_dp: 1,
            tuya_open: "open".into(),
            tuya_stop: "stop".into(),
            tuya_close: "close".into(),
            tuya_cid: String::new(),
            tuya_door_cid: String::new(),
            zgw_host: String::new(),
            zgw_key: String::new(),
            zgw_on: 1,
            tuya_on: 1,
            bl_level: 60,
            bl_auto: 0,
            bl_low: 25,
            bl_secs: 30,
            bl_cam: 0,
            bl_near: 50,
            cam_sens: 1,
            wifi_ps: 1,
            view_fps: 12,
            heat_auto: 1,
            view_mode: 0,
            cpu_mhz: 240,
            wifi_txp: 20,
            wifi_roam: 1,
            show_cam: 1,
            show_bat: 1,
            lcd_rot: 0,
            idle_min: 0,
            idle_bl: 10,
            night_from: 0,
            night_to: 6,
            night_eye: 1,
            sub_w: 352,
            sub_h: 288,
            sub_fps: 10,
            sub_kbps: 384,
        }
    }
}

enum Field<'a> {
    /// (value, max bytes, secret)
    Str(&'a mut String, usize, bool),
    U8(&'a mut u8),
    U16(&'a mut u16),
}

impl Config {
    /// Field table in the same order/sizes as the C struct (max = buffer size - 1).
    fn fields(&mut self) -> [(&'static str, Field<'_>); 50] {
        use Field::*;
        [
            ("wifi_ssid", Str(&mut self.wifi_ssid, 32, false)),
            ("wifi_pass", Str(&mut self.wifi_pass, 64, true)),
            ("admin_user", Str(&mut self.admin_user, 32, false)),
            ("admin_pass", Str(&mut self.admin_pass, 32, true)),
            ("nvr_host", Str(&mut self.nvr_host, 63, false)),
            ("nvr_port", U16(&mut self.nvr_port)),
            ("nvr_user", Str(&mut self.nvr_user, 32, false)),
            ("nvr_pass", Str(&mut self.nvr_pass, 64, true)),
            ("nvr_channel", U8(&mut self.nvr_channel)),
            ("nvr_subtype", U8(&mut self.nvr_subtype)),
            ("tuya_ip", Str(&mut self.tuya_ip, 15, false)),
            ("tuya_id", Str(&mut self.tuya_id, 31, false)),
            ("tuya_key", Str(&mut self.tuya_key, 16, true)),
            ("tuya_ver", Str(&mut self.tuya_ver, 3, false)),
            ("tuya_dp", U8(&mut self.tuya_dp)),
            ("tuya_open", Str(&mut self.tuya_open, 11, false)),
            ("tuya_stop", Str(&mut self.tuya_stop, 11, false)),
            ("tuya_close", Str(&mut self.tuya_close, 11, false)),
            ("tuya_cid", Str(&mut self.tuya_cid, 23, false)),
            ("tuya_door_cid", Str(&mut self.tuya_door_cid, 23, false)),
            ("zgw_host", Str(&mut self.zgw_host, 63, false)),
            ("zgw_key", Str(&mut self.zgw_key, 80, true)),
            ("zgw_on", U8(&mut self.zgw_on)),
            ("tuya_on", U8(&mut self.tuya_on)),
            ("bl_level", U8(&mut self.bl_level)),
            ("bl_auto", U8(&mut self.bl_auto)),
            ("bl_low", U8(&mut self.bl_low)),
            ("bl_secs", U8(&mut self.bl_secs)),
            ("bl_cam", U8(&mut self.bl_cam)),
            ("bl_near", U8(&mut self.bl_near)),
            ("cam_sens", U8(&mut self.cam_sens)),
            ("wifi_ps", U8(&mut self.wifi_ps)),
            ("view_fps", U8(&mut self.view_fps)),
            ("heat_auto", U8(&mut self.heat_auto)),
            ("view_mode", U8(&mut self.view_mode)),
            ("cpu_mhz", U16(&mut self.cpu_mhz)),
            ("wifi_txp", U8(&mut self.wifi_txp)),
            ("wifi_roam", U8(&mut self.wifi_roam)),
            ("show_cam", U8(&mut self.show_cam)),
            ("show_bat", U8(&mut self.show_bat)),
            ("lcd_rot", U8(&mut self.lcd_rot)),
            ("idle_min", U8(&mut self.idle_min)),
            ("idle_bl", U8(&mut self.idle_bl)),
            ("night_from", U8(&mut self.night_from)),
            ("night_to", U8(&mut self.night_to)),
            ("night_eye", U8(&mut self.night_eye)),
            ("sub_w", U16(&mut self.sub_w)),
            ("sub_h", U16(&mut self.sub_h)),
            ("sub_fps", U8(&mut self.sub_fps)),
            ("sub_kbps", U16(&mut self.sub_kbps)),
        ]
    }

    /// Merge keys from a JSON object (unknown keys ignored). Returns the number of keys applied.
    pub fn apply_json(&mut self, j: &Value) -> usize {
        let Some(obj) = j.as_object() else { return 0 };
        let mut n = 0;
        for (key, field) in self.fields() {
            let Some(v) = obj.get(key) else { continue };
            match (field, v) {
                (Field::Str(s, max, secret), Value::String(v)) => {
                    if secret && v == "***" {
                        continue; // unchanged placeholder
                    }
                    *s = truncate(v, max).to_string();
                    n += 1;
                }
                (Field::U8(p), Value::Number(x)) => {
                    *p = x.as_f64().unwrap_or(0.0) as i64 as u8;
                    n += 1;
                }
                (Field::U16(p), Value::Number(x)) => {
                    *p = x.as_f64().unwrap_or(0.0) as i64 as u16;
                    n += 1;
                }
                (Field::U8(p), Value::String(s)) => {
                    *p = atoi(s) as u8;
                    n += 1;
                }
                (Field::U16(p), Value::String(s)) => {
                    *p = atoi(s) as u16;
                    n += 1;
                }
                _ => {}
            }
        }
        n
    }

    /// Serialise; secrets are replaced by "***" (or "" when unset) if `mask` is true.
    pub fn to_json(&self, mask: bool) -> Value {
        let mut copy = self.clone();
        let mut m = Map::new();
        for (key, field) in copy.fields() {
            let v = match field {
                Field::Str(s, _, secret) if mask && secret => {
                    Value::from(if s.is_empty() { "" } else { "***" })
                }
                Field::Str(s, _, _) => Value::from(s.as_str()),
                Field::U8(p) => Value::from(*p),
                Field::U16(p) => Value::from(*p),
            };
            m.insert(key.into(), v);
        }
        Value::Object(m)
    }
}

/// C `atoi`: optional sign + leading digits, 0 if none.
fn atoi(s: &str) -> i64 {
    let s = s.trim_start();
    let (neg, digits) = match s.as_bytes().first() {
        Some(b'-') => (true, &s[1..]),
        Some(b'+') => (false, &s[1..]),
        _ => (false, s),
    };
    let v = digits
        .bytes()
        .take_while(u8::is_ascii_digit)
        .fold(0i64, |a, d| a.wrapping_mul(10).wrapping_add((d - b'0') as i64));
    if neg {
        -v
    } else {
        v
    }
}

/// Truncate to at most `max` bytes on a char boundary (like strlcpy into a fixed buffer).
fn truncate(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

static CFG: Mutex<Option<Config>> = Mutex::new(None);
static NVS: OnceLock<EspDefaultNvsPartition> = OnceLock::new();

/// Snapshot of the current configuration.
pub fn get() -> Config {
    CFG.lock().unwrap().clone().unwrap_or_default()
}

/// Modify the live configuration in place.
pub fn update<R>(f: impl FnOnce(&mut Config) -> R) -> R {
    let mut g = CFG.lock().unwrap();
    f(g.get_or_insert_with(Config::default))
}

fn open(nvs: &EspDefaultNvsPartition, rw: bool) -> anyhow::Result<EspNvs<NvsDefault>> {
    Ok(EspNvs::new(nvs.clone(), "app", rw)?)
}

/// Second copy of "cfg", written after it. A panic in the middle of a save has cost a panel its whole
/// configuration (2026-12-22), Wi-Fi included, so it could not even be reached any more.
const COPY_KEY: &str = "cfg2";

pub fn load(nvs: EspDefaultNvsPartition) {
    let mut cfg = Config::default();
    let _ = NVS.set(nvs);
    let read = |key: &str| {
        let s = load_str(key)?;
        serde_json::from_str::<Value>(&s).ok().filter(|j| j.is_object()).map(|j| (s, j))
    };
    let (main, copy) = (read("cfg"), read(COPY_KEY));
    match (&main, &copy) {
        (Some((s, j)), _) => {
            cfg.apply_json(j);
            if copy.as_ref().map(|c| &c.0) != Some(s) {
                save_str(COPY_KEY, s);
            }
        }
        (None, Some((s, j))) => {
            log::error!("the stored configuration is gone, using its copy");
            cfg.apply_json(j);
            save_str("cfg", s);
        }
        _ => {}
    }
    log::info!(
        "loaded (wifi '{}', nvr '{}' ch{})",
        cfg.wifi_ssid,
        cfg.nvr_host,
        cfg.nvr_channel
    );
    *CFG.lock().unwrap() = Some(cfg);
}

pub fn save() -> bool {
    let s = get().to_json(false).to_string();
    save_str("cfg", &s) && save_str(COPY_KEY, &s)
}

/// Extra string stored next to the config in the "app" namespace (e.g. the widget list).
pub fn load_str(key: &str) -> Option<String> {
    let h = open(NVS.get()?, false).ok()?;
    let len = h.str_len(key).ok()??;
    let mut buf = vec![0u8; len + 1];
    h.get_str(key, &mut buf).ok()?.map(str::to_string)
}

pub fn save_str(key: &str, value: &str) -> bool {
    let Some(nvs) = NVS.get() else { return false };
    match open(nvs, true).and_then(|h| Ok(h.set_str(key, value)?)) {
        Ok(()) => true,
        Err(e) => {
            log::error!("save {key} failed: {e}");
            false
        }
    }
}

/// Small binary value in the same namespace. NVS writes need a stack in internal RAM.
pub fn load_blob(key: &str) -> Option<Vec<u8>> {
    let h = open(NVS.get()?, false).ok()?;
    let mut buf = vec![0u8; h.blob_len(key).ok()??];
    h.get_blob(key, &mut buf).ok()??;
    Some(buf)
}

pub fn save_blob(key: &str, value: &[u8]) -> bool {
    let Some(nvs) = NVS.get() else { return false };
    match open(nvs, true).and_then(|h| Ok(h.set_blob(key, value)?)) {
        Ok(()) => true,
        Err(e) => {
            log::error!("save {key} failed: {e}");
            false
        }
    }
}

/// Apply a JSON object to the live config and persist it. Returns (keys applied, saved ok).
pub fn apply_and_save(j: &Value) -> (usize, bool) {
    let n = update(|c| c.apply_json(j));
    (n, save())
}
