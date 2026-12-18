//! Outdoor weather for the 7" weather tile, from Open-Meteo (free, no API key): current
//! temperature / weather code / humidity / wind, today's high and low, rain chance for the next
//! hours. Asked every 30 minutes over HTTPS (mbedTLS buffers in PSRAM, like Telegram), only while
//! the layout has a weather tile and the home's coordinates are set; on an error it tries again
//! after 5 minutes and keeps the last values. The coordinates are the only thing sent.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use esp_idf_svc::http::client::{Configuration, EspHttpConnection};
use esp_idf_svc::http::Method;
use serde_json::{json, Value};

const EVERY: Duration = Duration::from_secs(30 * 60);
const RETRY: Duration = Duration::from_secs(5 * 60);
/// Hours of rain chance kept.
const RAIN_HOURS: usize = 6;

#[derive(Clone, Debug, Default)]
pub struct Wx {
    /// °C
    pub temp: f32,
    /// WMO weather code.
    pub code: u8,
    /// % relative humidity.
    pub hum: u8,
    /// km/h
    pub wind: f32,
    pub hi: f32,
    pub lo: f32,
    /// Daylight now.
    pub day: bool,
    /// (local hour, rain chance %) for the next hours.
    pub rain: Vec<(u8, u8)>,
    /// Local time (seconds since 1970, Vietnam) of the reading.
    pub at: i64,
}

static WX: Mutex<Option<Wx>> = Mutex::new(None);
static ERR: Mutex<String> = Mutex::new(String::new());
/// Bumped on every new reading / error (tile redraw).
static GEN: AtomicU32 = AtomicU32::new(0);
static KICK: OnceLock<SyncSender<()>> = OnceLock::new();

/// Last reading (kept through network errors).
pub fn get() -> Option<Wx> {
    WX.lock().unwrap().clone()
}

/// Why the last try failed ("" = fine).
pub fn error() -> String {
    ERR.lock().unwrap().clone()
}

pub fn gen() -> u32 {
    GEN.load(Ordering::Relaxed)
}

/// The layout or the coordinates changed: ask again now.
pub fn kick() {
    if let Some(tx) = KICK.get() {
        let _ = tx.try_send(());
    }
}

/// Short Vietnamese description of a WMO weather code.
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

/// For GET /api/grid.
pub fn status_json() -> Value {
    let w = get();
    json!({
        "error": error(),
        "now": w.as_ref().map(|w| json!({
            "temp": w.temp, "code": w.code, "text": describe(w.code), "hum": w.hum, "wind": w.wind,
            "hi": w.hi, "lo": w.lo, "rain": w.rain, "at": w.at,
        })),
    })
}

fn fetch(lat: f64, lon: f64) -> Result<Wx, String> {
    let url = format!(
        "https://api.open-meteo.com/v1/forecast?latitude={lat:.4}&longitude={lon:.4}\
         &current=temperature_2m,relative_humidity_2m,weather_code,wind_speed_10m,is_day\
         &hourly=precipitation_probability&daily=temperature_2m_max,temperature_2m_min\
         &timezone=Asia%2FHo_Chi_Minh&forecast_days=2"
    );
    let mut c = EspHttpConnection::new(&Configuration {
        timeout: Some(Duration::from_secs(15)),
        buffer_size: Some(2048),
        buffer_size_tx: Some(1024),
        crt_bundle_attach: Some(esp_idf_svc::sys::esp_crt_bundle_attach),
        ..Default::default()
    })
    .map_err(|e| format!("Không tạo được kết nối ({e})"))?;
    let neterr = |what: &str, e: esp_idf_svc::sys::EspError| format!("Không kết nối được Open-Meteo ({what}: {e}). Thiết bị cần ra được Internet.");
    c.initiate_request(Method::Get, &url, &[]).map_err(|e| neterr("mở", e))?;
    c.initiate_response().map_err(|e| neterr("chờ trả lời", e))?;
    let status = c.status();
    let mut body = Vec::with_capacity(4096);
    let mut buf = [0u8; 1024];
    loop {
        let n = c.read(&mut buf).map_err(|e| neterr("đọc", e))?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&buf[..n]);
        if body.len() > 32 * 1024 {
            return Err("Trả lời của Open-Meteo quá dài".into());
        }
    }
    let j: Value = serde_json::from_slice(&body).map_err(|_| format!("Open-Meteo trả lời lỗi {status}"))?;
    if status != 200 {
        return Err(format!("Open-Meteo báo lỗi {status}: {}", j["reason"].as_str().unwrap_or("không rõ")));
    }
    parse(&j)
}

fn parse(j: &Value) -> Result<Wx, String> {
    let cur = &j["current"];
    let f = |v: &Value| v.as_f64().map(|x| x as f32);
    let temp = f(&cur["temperature_2m"]).ok_or("Open-Meteo không có nhiệt độ hiện tại")?;
    let now = cur["time"].as_str().unwrap_or(""); // "2026-12-18T16:15", local time
    // rain chance from the current hour on
    let hour = now.get(..13).unwrap_or("");
    let times = j["hourly"]["time"].as_array().cloned().unwrap_or_default();
    let probs = j["hourly"]["precipitation_probability"].as_array().cloned().unwrap_or_default();
    let start = times.iter().position(|t| t.as_str().is_some_and(|t| t.starts_with(hour))).unwrap_or(0);
    let rain = (start..times.len().min(probs.len()))
        .take(RAIN_HOURS)
        .filter_map(|i| {
            let h = times[i].as_str()?.get(11..13)?.parse::<u8>().ok()?;
            Some((h, probs[i].as_f64().unwrap_or(0.0).clamp(0.0, 100.0) as u8))
        })
        .collect();
    Ok(Wx {
        temp,
        code: cur["weather_code"].as_u64().unwrap_or(255).min(255) as u8,
        hum: cur["relative_humidity_2m"].as_f64().unwrap_or(0.0).clamp(0.0, 100.0) as u8,
        wind: f(&cur["wind_speed_10m"]).unwrap_or(0.0),
        hi: f(&j["daily"]["temperature_2m_max"][0]).unwrap_or(temp),
        lo: f(&j["daily"]["temperature_2m_min"][0]).unwrap_or(temp),
        day: cur["is_day"].as_u64() != Some(0),
        rain,
        at: crate::rules::local_now().unwrap_or(0),
    })
}

fn task(rx: Receiver<()>) {
    loop {
        let want = crate::grid::coords().filter(|_| crate::grid::uses_weather());
        let Some((lat, lon)) = want else {
            // nothing to show: sleep until the layout / coordinates change
            if rx.recv().is_err() {
                return;
            }
            continue;
        };
        if crate::net::sta_state() != crate::net::StaState::Connected {
            let _ = rx.recv(); // net.rs kicks once Wi-Fi has an address
            continue;
        }
        let wait = match fetch(lat, lon) {
            Ok(w) => {
                log::info!("weather: {:.1}°C code {} ({:.4}, {:.4})", w.temp, w.code, lat, lon);
                *WX.lock().unwrap() = Some(w);
                ERR.lock().unwrap().clear();
                EVERY
            }
            Err(e) => {
                log::warn!("weather: {e}");
                *ERR.lock().unwrap() = e;
                RETRY
            }
        };
        GEN.fetch_add(1, Ordering::Relaxed);
        let _ = rx.recv_timeout(wait);
    }
}

pub fn start() {
    let (tx, rx) = sync_channel(1);
    let _ = KICK.set(tx);
    // TLS handshake needs a deep stack; PSRAM is fine (no flash writes in this task)
    crate::spawn_psram(c"weather", 16384, 3, Some(0), move || task(rx));
}
