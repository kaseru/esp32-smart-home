//! What the drawing code asks the rest of the firmware for, answered from `STATE`.

use std::collections::HashMap;
use std::sync::Mutex;

use serde_json::Value;

#[derive(Default)]
pub struct State {
    pub now: Option<i64>,
    pub things: Value,
    pub connected: bool,
    pub wx: Value,
    pub wx_error: String,
    pub rules: Vec<rules::Rule>,
    pub ap: bool,
    pub nvs: HashMap<String, String>,
    /// What the web services answer: see `https`.
    pub web: Value,
    pub live: bool,
    pub asked: Vec<String>,
    /// Commands the taps gave.
    pub sent: Vec<String>,
}

pub static STATE: std::sync::LazyLock<Mutex<State>> = std::sync::LazyLock::new(Default::default);

/// `web` of the scene: "vcb", "vcb_before", "xml", "pq", "pq_before", "pnj", "XAU", "XAG", "xau0", "xag0", "coins", "gecko", "idx", "stk", "bars", "air"; a missing one does not answer.
pub mod https {
    pub struct Client(&'static str);
    impl Client {
        pub fn new(who: &'static str) -> Client {
            Client(who)
        }
        pub fn get(&mut self, url: &str, max: usize) -> Result<(u16, Vec<u8>), String> {
            let mut s = super::STATE.lock().unwrap();
            s.asked.push(url.into());
            if s.live {
                let o = std::process::Command::new("curl").args(["-sS", "-m", "15", "-A", "ESP32 HTTP Client/1.0", "-w", "%{http_code}", url]).output().unwrap();
                let mut b = o.stdout;
                let code = String::from_utf8(b.split_off(b.len() - 3)).unwrap().parse().unwrap();
                assert!(b.len() <= max, "{url}: {} bytes", b.len());
                return Ok((code, b));
            }
            let key = if url.contains("exchangerates?date=now") { "vcb" } else if url.contains("exchangerates") { "vcb_before" } else if url.contains("pXML") { "xml" } else if url.contains("XemLai") { "pq_before" } else if url.contains("phuquygroup") { "pq" } else if url.contains("coingecko") { "gecko" } else if url.contains("binance") { "coins" } else if url.contains("pnj.io") { "pnj" }
                else if url.ends_with("XAU") { "XAU" } else if url.ends_with("XAG") { "XAG" } else if url.contains("/xau.min") { "xau0" } else if url.contains("/xag.min") { "xag0" } else if url.contains("getlistindex") { "idx" } else if url.contains("getliststock") { "stk" } else if url.contains("dchart") { "bars" } else { "air" };
            // {code: answer} for the codes asked for
            let v = &s.web[key];
            let v = if key == "bars" { let c = url.split("symbol=").nth(1).unwrap().split('&').next().unwrap(); v.get(c).unwrap_or(v) } else { v };
            match v {
                serde_json::Value::Null => Err(format!("Không kết nối được {} (mở: ESP_ERR_HTTP_CONNECT). Thiết bị cần ra được Internet.", self.0)),
                serde_json::Value::Number(n) => Ok((n.as_u64().unwrap() as u16, Vec::new())),
                serde_json::Value::String(t) => Ok((200, t.clone().into_bytes())),
                v => Ok((200, v.to_string().into_bytes())),
            }
        }
    }
}

pub mod tune {
    pub fn asleep() -> bool {
        false
    }
}

pub mod inflate {
    pub fn inflate(src: &[u8], dst: &mut [u8]) -> bool {
        miniz_oxide::inflate::decompress_to_vec(src).is_ok_and(|v| v.len() == dst.len() && { dst.copy_from_slice(&v); true })
    }
}

pub mod rules {
    #[derive(Clone, Debug, serde::Deserialize)]
    pub struct Rule {
        pub name: String,
        pub on: bool,
    }
    pub fn get() -> Vec<Rule> {
        super::STATE.lock().unwrap().rules.clone()
    }
    pub fn set(l: Vec<Rule>) -> Result<(), String> {
        let mut s = super::STATE.lock().unwrap();
        let changed: Vec<String> = l.iter().zip(&s.rules).filter(|(a, b)| a.on != b.on).map(|(a, _)| format!("rule:{}={}", a.name, a.on)).collect();
        s.sent.extend(changed);
        s.rules = l;
        Ok(())
    }
    pub fn local_now() -> Option<i64> {
        super::STATE.lock().unwrap().now
    }
}

pub mod weather {
    use crate::lunar;
    pub const DAYS: usize = 8;
    #[derive(Clone, Copy, Debug, Default)]
    pub struct Day {
        pub date: (i32, u32, u32),
        pub code: u8,
        pub hi: f32,
        pub lo: f32,
        pub rain: u8,
        pub mm: f32,
        pub wind: f32,
        pub uv: f32,
        pub sun: (u16, u16),
    }
    #[derive(Clone, Copy, Debug, Default)]
    pub struct Hour {
        pub temp: f32,
        pub code: u8,
        pub rain: u8,
    }
    #[derive(Clone, Debug, Default)]
    pub struct Wx {
        pub temp: f32,
        pub code: u8,
        pub hum: u8,
        pub wind: f32,
        pub hi: f32,
        pub lo: f32,
        pub day: bool,
        pub rain: Vec<(u8, u8)>,
        pub at: i64,
        pub feels: f32,
        pub days: Vec<Day>,
        pub hours: Vec<Hour>,
        pub old: bool,
    }
    /// Eight days with every kind of sky.
    pub fn get() -> Option<Wx> {
        let s = super::STATE.lock().unwrap();
        let (w, now) = (&s.wx, s.now.unwrap_or(0));
        if w.is_null() || w == false {
            return None;
        }
        let f = |k: &str| w[k].as_f64().unwrap_or(0.0) as f32;
        const CODES: [u8; 8] = [3, 61, 0, 95, 45, 2, 51, 81];
        let days = (0..DAYS as i64)
            .map(|i| {
                let (y, m, d, _) = lunar::civil(now + i * 86_400);
                let k = i as f32;
                Day { date: (y, m, d), code: CODES[i as usize], hi: 20.0 + k, lo: 11.0 + k / 2.0, rain: [0, 85, 0, 100, 10, 0, 55, 70][i as usize], mm: k * 1.3, wind: 12.0, uv: 4.0, sun: (389, 1040) }
            })
            .collect();
        let hours = (0..DAYS * 24).map(|i| Hour { temp: 12.0 + (i % 24) as f32 / 3.0, code: CODES[i / 6 % 8], rain: (i * 13 % 101) as u8 }).collect();
        let rain = w["rain"].as_array().map_or(vec![(15, 0), (16, 10), (17, 35), (18, 60), (19, 100), (20, 45)], |a| a.iter().map(|v| (v[0].as_u64().unwrap() as u8, v[1].as_u64().unwrap() as u8)).collect());
        Some(Wx { temp: f("temp"), code: f("code") as u8, hum: 62, wind: f("wind"), hi: f("hi"), lo: f("lo"), day: w["day"] != false, rain, at: now - 1200, feels: 19.0, days, hours, old: w["old"] == true })
    }
    pub fn error() -> String {
        super::STATE.lock().unwrap().wx_error.clone()
    }
    pub fn gen() -> u32 {
        0
    }
    pub fn kick() {}
    pub fn taken(w: &Wx) -> String {
        crate::grid::hhmm(w.at)
    }
    pub fn status_json() -> serde_json::Value {
        serde_json::Value::Null
    }
    pub fn describe(code: u8) -> &'static str {
        match code {
            0 => "Trời quang",
            1 | 2 => "Ít mây",
            3 => "Nhiều mây",
            45 | 48 => "Sương mù",
            51..=57 => "Mưa phùn",
            61..=67 => "Mưa",
            80..=82 => "Mưa rào",
            95..=99 => "Giông",
            71..=77 | 85 | 86 => "Tuyết",
            _ => "Không rõ",
        }
    }
}

pub mod zgw {
    use serde_json::Value;
    pub fn configured() -> bool {
        true
    }
    pub fn connected() -> bool {
        super::STATE.lock().unwrap().connected
    }
    pub fn gen() -> u32 {
        0
    }
    pub fn thing(id: &str) -> Option<Value> {
        super::STATE.lock().unwrap().things.get(id).cloned()
    }
    pub fn thing_kind(id: &str) -> Option<String> {
        thing(id)?["kind"].as_str().map(str::to_string)
    }
    pub fn send(id: &str, body: Value) -> bool {
        super::STATE.lock().unwrap().sent.push(format!("{id}:{}", body["cmd"].as_str().unwrap()));
        true
    }
}

pub mod tuya {
    pub fn value(_: &str, _: u8) -> Option<serde_json::Value> {
        None
    }
    pub fn values_gen() -> u32 {
        0
    }
    pub fn configured() -> bool {
        false
    }
    pub fn connected() -> bool {
        false
    }
    pub fn send_dp(_: &str, _: u8, _: serde_json::Value) -> bool {
        false
    }
}

pub mod homekit {
    pub fn assign_aids(_: &[crate::widgets::Widget]) {}
}

pub mod config {
    use serde_json::Value;
    #[derive(Default)]
    pub struct Config {
        pub nvr_channel: u8,
        pub tuya_ip: String,
        pub tuya_cid: String,
        pub tuya_dp: u8,
        pub tuya_open: String,
        pub tuya_stop: String,
        pub tuya_close: String,
        pub tuya_door_cid: String,
    }
    pub fn get() -> Config {
        Config { nvr_channel: 1, ..Config::default() }
    }
    pub fn load_str(k: &str) -> Option<String> {
        super::STATE.lock().unwrap().nvs.get(k).cloned()
    }
    pub fn save_str(k: &str, v: &str) -> bool {
        super::STATE.lock().unwrap().nvs.insert(k.into(), v.into());
        true
    }
    pub fn apply_and_save(j: &Value) -> (usize, bool) {
        super::STATE.lock().unwrap().sent.push(j.to_string());
        (1, true)
    }
}

pub mod cam {
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub enum CamState {
        Off = 0,
        Connecting = 1,
        Playing = 2,
        Error = 3,
    }
    pub struct Native {
        pub px: Vec<u16>,
        pub w: i32,
        pub h: i32,
    }
    pub fn state() -> CamState {
        CamState::Connecting
    }
    pub fn message() -> String {
        "Đang kết nối đầu ghi…".into()
    }
    pub fn fps() -> f32 {
        15.0
    }
    pub fn now_ms() -> u32 {
        0
    }
    pub fn restart() {}
    pub fn video() -> bool {
        false
    }
    pub fn view(ch: u8) {
        super::STATE.lock().unwrap().sent.push(format!("view:{ch}"));
        crate::cambar::set_view(ch);
    }
    pub fn redraw() {}
    pub fn native_done() {}
    pub fn native(_: u64) -> Option<Native> {
        None
    }
}

pub mod net {
    #[derive(PartialEq)]
    pub enum StaState {
        Connected,
    }
    pub fn sta_state() -> StaState {
        StaState::Connected
    }
    pub const AP_PASS: &str = "12345678";
    pub fn ap_active() -> bool {
        super::STATE.lock().unwrap().ap
    }
    pub fn ap_ssid() -> String {
        "Domus-ABCD".into()
    }
    pub fn ap_url() -> String {
        "http://192.168.71.1".into()
    }
    pub fn rssi() -> i32 {
        -58
    }
}

pub mod sysmon {
    pub struct SysMon {
        pub cpu: [i32; 2],
        pub ram_free: usize,
        pub temp_c: f32,
    }
    pub fn get() -> SysMon {
        SysMon { cpu: [31, 96], ram_free: 329 << 10, temp_c: 32.0 }
    }
}

pub mod sysui {
    pub fn owns_screen() -> bool {
        false
    }
}

pub mod board {
    #[derive(PartialEq)]
    pub enum Panel {
        Spi,
        Dsi,
    }
    pub struct Hw;
    impl Hw {
        pub fn panel(&self) -> Panel {
            Panel::Spi
        }
    }
    pub fn hw() -> Hw {
        Hw
    }
}

pub mod dsi {
    pub struct Strips;
    impl Strips {
        pub fn new() -> Option<Strips> {
            None
        }
        pub fn write(&mut self, _: &mut [u16], _: usize, _: usize, _: usize, _: impl FnMut(usize, &mut [u16])) {}
    }
}

pub mod lcd {
    use crate::gfx::Canvas;
    pub struct Screen(Vec<u16>);
    impl Screen {
        pub fn canvas(&mut self) -> Canvas<'_> {
            Canvas { px: &mut self.0, w: crate::W, h: crate::H }
        }
        pub fn fb(&mut self) -> &mut [u16] {
            &mut self.0
        }
        pub fn begin_back(&mut self) {}
        pub fn flush_all(&mut self) {}
        pub fn flush(&mut self, _: i32, _: i32, _: i32, _: i32) {}
    }
    static FB: std::sync::Mutex<Option<Screen>> = std::sync::Mutex::new(None);
    pub fn with<R>(f: impl FnOnce(&mut Screen) -> R) -> R {
        f(FB.lock().unwrap().get_or_insert_with(|| Screen(vec![0; (crate::W * crate::H) as usize])))
    }
}
