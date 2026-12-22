//! Outdoor weather for the 7" weather tile and its full-screen page (detail.rs), from Open-Meteo
//! (free, no API key): current temperature / weather code / humidity / wind, rain chance for the
//! next hours, and today + the next 7 days with their hours. Asked every 30 minutes over HTTPS (mbedTLS buffers in PSRAM, like Telegram), only while
//! the layout has a weather tile and the home's coordinates are set; on an error it tries again
//! after 5 minutes and keeps the last values. The answer is also kept in NVS (1 KB, written every
//! 3 hours at most), so a restart without Internet still has a forecast. The coordinates are the only thing sent.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use esp_idf_svc::http::client::{Configuration, EspHttpConnection};
use esp_idf_svc::http::Method;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::lunar;

const EVERY: Duration = Duration::from_secs(30 * 60);
const RETRY: Duration = Duration::from_secs(5 * 60);
/// Hours of rain chance kept.
const RAIN_HOURS: usize = 6;
/// Today and the next 7 days.
pub const DAYS: usize = 8;

/// One day of the forecast.
#[derive(Clone, Copy, Debug, Default)]
pub struct Day {
    /// Gregorian date (year, month, day).
    pub date: (i32, u32, u32),
    pub code: u8,
    pub hi: f32,
    pub lo: f32,
    /// Highest rain chance, %.
    pub rain: u8,
    /// Rain, mm.
    pub mm: f32,
    /// Strongest wind, km/h.
    pub wind: f32,
    pub uv: f32,
    /// Sunrise and sunset, minutes after midnight.
    pub sun: (u16, u16),
}

/// One hour of the forecast.
#[derive(Clone, Copy, Debug, Default)]
pub struct Hour {
    pub temp: f32,
    pub code: u8,
    /// Rain chance, %.
    pub rain: u8,
}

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
    /// Feels like, °C.
    pub feels: f32,
    /// Today and the days after.
    pub days: Vec<Day>,
    /// 24 for each of `days`, from midnight.
    pub hours: Vec<Hour>,
    /// No recent reading: the temperature and sky are the forecast for this hour (without a
    /// clock: the last reading).
    pub old: bool,
}

static WX: Mutex<Option<Wx>> = Mutex::new(None);
static ERR: Mutex<String> = Mutex::new(String::new());
/// Bumped on every new reading / error (tile redraw).
static GEN: AtomicU32 = AtomicU32::new(0);
static KICK: OnceLock<SyncSender<()>> = OnceLock::new();

/// The weather now (kept through network errors and restarts, until the forecast runs out).
pub fn get() -> Option<Wx> {
    let w = WX.lock().unwrap().clone()?;
    at_time(w, crate::rules::local_now())
}

/// A reading older than this is replaced by the forecast for the hour.
const FRESH: i64 = 70 * 60;

fn jdn(d: &Day) -> i64 {
    lunar::jd(d.date.2 as i64, d.date.1 as i64, d.date.0 as i64)
}

fn at_time(mut w: Wx, now: Option<i64>) -> Option<Wx> {
    let Some(now) = now else {
        w.old = true;
        return Some(w);
    };
    if now - w.at <= FRESH {
        return Some(w);
    }
    let first = jdn(w.days.first()?);
    let i = usize::try_from((now.div_euclid(86_400) + 2_440_588 - first) * 24 + now.rem_euclid(86_400) / 3600).ok()?;
    let (h, d) = (*w.hours.get(i)?, *w.days.get(i / 24)?);
    w.old = true;
    (w.temp, w.code, w.hi, w.lo) = (h.temp, h.code, d.hi, d.lo);
    w.day = (d.sun.0 as i64..d.sun.1 as i64).contains(&(now.rem_euclid(86_400) / 60));
    w.rain = rain_from(&w.hours, i);
    Some(w)
}

/// Rain chance for the next hours, from hour `start` of the forecast on.
fn rain_from(hours: &[Hour], start: usize) -> Vec<(u8, u8)> {
    hours.iter().enumerate().skip(start).take(RAIN_HOURS).map(|(i, h)| ((i % 24) as u8, h.rain)).collect()
}

/// When the reading was taken: "09:12", with the date when that is not today.
pub fn taken(w: &Wx) -> String {
    let m = w.at.rem_euclid(86_400) / 60;
    let t = format!("{:02}:{:02}", m / 60, m % 60);
    if crate::rules::local_now().is_some_and(|n| n.div_euclid(86_400) == w.at.div_euclid(86_400)) {
        return t;
    }
    let (_, mo, d, _) = lunar::civil(w.at);
    format!("{t} {d}/{mo}")
}

// ---------------------------------------------------------------- kept in NVS

const NVS_KEY: &str = "wx";
/// First byte of the stored forecast; another layout = another number.
const FORMAT: u8 = 1;
/// Written this often at most. Not for wear (NVS spreads the writes): every flash write briefly
/// stops both cores, and an erase can make the 7" screen lose a frame.
const SAVE_EVERY: i64 = 3 * 3600;

/// Coordinates as stored, 1/10000 degree.
fn place(c: (f64, f64)) -> (i32, i32) {
    ((c.0 * 1e4).round() as i32, (c.1 * 1e4).round() as i32)
}

/// Little-endian fields, one after the other; decimals in tenths.
fn pack(w: &Wx, place: (i32, i32)) -> Vec<u8> {
    let mut b = Vec::with_capacity(1024);
    let t = |v: f32| ((v * 10.0).round() as i16).to_le_bytes();
    b.extend([FORMAT, w.days.len() as u8, w.hours.len() as u8]);
    b.extend(place.0.to_le_bytes());
    b.extend(place.1.to_le_bytes());
    b.extend(w.at.to_le_bytes());
    for v in [w.temp, w.feels, w.wind] {
        b.extend(t(v));
    }
    b.extend([w.code, w.hum, w.day as u8]);
    for d in &w.days {
        b.extend((d.date.0 as i16).to_le_bytes());
        b.extend([d.date.1 as u8, d.date.2 as u8, d.code, d.rain]);
        for v in [d.hi, d.lo, d.mm, d.wind, d.uv] {
            b.extend(t(v));
        }
        b.extend(d.sun.0.to_le_bytes());
        b.extend(d.sun.1.to_le_bytes());
    }
    for h in &w.hours {
        b.extend(t(h.temp));
        b.extend([h.code, h.rain]);
    }
    b
}

/// None = another layout, cut short, or not for `want`.
fn unpack(b: &[u8], want: (i32, i32)) -> Option<Wx> {
    struct Rd<'a>(&'a [u8]);
    impl Rd<'_> {
        fn n<const N: usize>(&mut self) -> Option<[u8; N]> {
            let (a, rest) = self.0.split_first_chunk::<N>()?;
            self.0 = rest;
            Some(*a)
        }
        fn t(&mut self) -> Option<f32> {
            Some(i16::from_le_bytes(self.n()?) as f32 / 10.0)
        }
    }
    let mut r = Rd(b);
    let [format, days, hours] = r.n()?;
    if format != FORMAT || (i32::from_le_bytes(r.n()?), i32::from_le_bytes(r.n()?)) != want {
        return None;
    }
    let mut w = Wx { at: i64::from_le_bytes(r.n()?), temp: r.t()?, feels: r.t()?, wind: r.t()?, ..Default::default() };
    let [code, hum, day] = r.n()?;
    (w.code, w.hum, w.day) = (code, hum, day != 0);
    for _ in 0..days {
        let y = i16::from_le_bytes(r.n()?) as i32;
        let [m, d, code, rain] = r.n()?;
        w.days.push(Day {
            date: (y, m as u32, d as u32),
            code,
            rain,
            hi: r.t()?,
            lo: r.t()?,
            mm: r.t()?,
            wind: r.t()?,
            uv: r.t()?,
            sun: (u16::from_le_bytes(r.n()?), u16::from_le_bytes(r.n()?)),
        });
    }
    for _ in 0..hours {
        let temp = r.t()?;
        let [code, rain] = r.n()?;
        w.hours.push(Hour { temp, code, rain });
    }
    let d = w.days.first()?;
    (w.hi, w.lo) = (d.hi, d.lo);
    w.rain = rain_from(&w.hours, (w.at.rem_euclid(86_400) / 3600) as usize);
    Some(w)
}

/// Why the last try failed ("" = fine).
pub fn error() -> String {
    ERR.lock().unwrap().clone()
}

pub fn gen() -> u32 {
    GEN.load(Ordering::Relaxed)
}

/// The layout or the coordinates changed, or Wi-Fi is back: look again whether a forecast is needed.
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
         &current=temperature_2m,relative_humidity_2m,apparent_temperature,weather_code,wind_speed_10m,is_day\
         &hourly=temperature_2m,precipitation_probability,weather_code\
         &daily=weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max,\
         precipitation_sum,wind_speed_10m_max,uv_index_max,sunrise,sunset\
         &timezone=Asia%2FHo_Chi_Minh&forecast_days={DAYS}"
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
    let mut body = Vec::with_capacity(12 * 1024);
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
    if status != 200 {
        let j: Value = serde_json::from_slice(&body).unwrap_or_default();
        return Err(format!("Open-Meteo báo lỗi {status}: {}", j["reason"].as_str().unwrap_or("không rõ")));
    }
    parse(&body)
}

// The answer, only the fields used: read straight into arrays, no JSON tree of ~900 small blocks.
// A value can be null (no data for that hour).

#[derive(Deserialize)]
struct Answer {
    current: Current,
    #[serde(default)]
    hourly: Hourly,
    #[serde(default)]
    daily: Daily,
}

#[derive(Deserialize)]
struct Current {
    /// "2026-12-18T16:15", local time.
    time: String,
    temperature_2m: Option<f32>,
    apparent_temperature: Option<f32>,
    relative_humidity_2m: Option<f32>,
    weather_code: Option<f32>,
    wind_speed_10m: Option<f32>,
    is_day: Option<f32>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Hourly {
    temperature_2m: Vec<Option<f32>>,
    precipitation_probability: Vec<Option<f32>>,
    weather_code: Vec<Option<f32>>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Daily {
    time: Vec<String>,
    weather_code: Vec<Option<f32>>,
    temperature_2m_max: Vec<Option<f32>>,
    temperature_2m_min: Vec<Option<f32>>,
    precipitation_probability_max: Vec<Option<f32>>,
    precipitation_sum: Vec<Option<f32>>,
    wind_speed_10m_max: Vec<Option<f32>>,
    uv_index_max: Vec<Option<f32>>,
    sunrise: Vec<String>,
    sunset: Vec<String>,
}

fn at(v: &[Option<f32>], i: usize) -> Option<f32> {
    v.get(i).copied().flatten()
}

fn pct(v: Option<f32>) -> u8 {
    v.unwrap_or(0.0).clamp(0.0, 100.0) as u8
}

fn wmo(v: Option<f32>) -> u8 {
    v.map_or(255, |c| c.clamp(0.0, 255.0) as u8)
}

/// "2026-12-18…" -> (2026, 12, 18)
fn date(t: &str) -> Option<(i32, u32, u32)> {
    Some((t.get(..4)?.parse().ok()?, t.get(5..7)?.parse().ok()?, t.get(8..10)?.parse().ok()?))
}

/// "2026-12-18T06:29" -> minutes after midnight
fn minutes(t: &str) -> Option<u16> {
    Some(t.get(11..13)?.parse::<u16>().ok()? * 60 + t.get(14..16)?.parse::<u16>().ok()?)
}

fn parse(body: &[u8]) -> Result<Wx, String> {
    let j: Answer = serde_json::from_slice(body).map_err(|e| format!("Không đọc được trả lời của Open-Meteo ({e})"))?;
    let (cur, dl, hr) = (&j.current, &j.daily, &j.hourly);
    let temp = cur.temperature_2m.ok_or("Open-Meteo không có nhiệt độ hiện tại")?;
    let days: Vec<Day> = dl
        .time
        .iter()
        .take(DAYS)
        .enumerate()
        .map_while(|(i, t)| {
            let sun = |v: &[String], or: u16| v.get(i).and_then(|t| minutes(t)).unwrap_or(or);
            Some(Day {
                date: date(t)?,
                code: wmo(at(&dl.weather_code, i)),
                hi: at(&dl.temperature_2m_max, i)?,
                lo: at(&dl.temperature_2m_min, i)?,
                rain: pct(at(&dl.precipitation_probability_max, i)),
                mm: at(&dl.precipitation_sum, i).unwrap_or(0.0),
                wind: at(&dl.wind_speed_10m_max, i).unwrap_or(0.0),
                uv: at(&dl.uv_index_max, i).unwrap_or(0.0),
                sun: (sun(&dl.sunrise, 6 * 60), sun(&dl.sunset, 18 * 60)),
            })
        })
        .collect();
    // the hours start at midnight of the first day
    let hours: Vec<Hour> = (0..hr.temperature_2m.len().min(days.len() * 24))
        .map(|i| Hour {
            temp: at(&hr.temperature_2m, i).unwrap_or(temp),
            code: wmo(at(&hr.weather_code, i)),
            rain: pct(at(&hr.precipitation_probability, i)),
        })
        .collect();
    // rain chance from the current hour on
    let start = minutes(&cur.time).map_or(0, |m| m as usize / 60);
    let rain = rain_from(&hours, start);
    // right after a restart the clock may not be set yet: the time of the answer then
    let at_answer = || Some((jdn(days.first()?) - 2_440_588) * 86_400 + minutes(&cur.time)? as i64 * 60);
    let at = crate::rules::local_now().or_else(at_answer).unwrap_or(0);
    Ok(Wx {
        temp,
        code: wmo(cur.weather_code),
        hum: pct(cur.relative_humidity_2m),
        wind: cur.wind_speed_10m.unwrap_or(0.0),
        hi: days.first().map_or(temp, |d| d.hi),
        lo: days.first().map_or(temp, |d| d.lo),
        day: cur.is_day != Some(0.0),
        rain,
        at,
        feels: cur.apparent_temperature.unwrap_or(temp),
        days,
        hours,
        old: false,
    })
}

/// `saved` = time and place of the forecast in NVS.
fn task(rx: Receiver<()>, mut saved: Option<(i64, (i32, i32))>) {
    // when and where the last good answer was fetched
    let mut got: Option<(Instant, (i32, i32))> = None;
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
        // woken by a layout change or by Wi-Fi coming back, and the forecast is still fresh: keep it
        if let Some(left) = got.filter(|(_, p)| *p == place((lat, lon))).and_then(|(t, _)| EVERY.checked_sub(t.elapsed())) {
            if !left.is_zero() {
                let _ = rx.recv_timeout(left);
                continue;
            }
        }
        let wait = match fetch(lat, lon) {
            Ok(w) => {
                log::info!("weather: {:.1}°C code {} ({:.4}, {:.4})", w.temp, w.code, lat, lon);
                let here = place((lat, lon));
                if !saved.is_some_and(|(t, p)| p == here && (0..SAVE_EVERY).contains(&(w.at - t))) {
                    let (at, b) = (w.at, pack(&w, here));
                    let n = b.len();
                    // this stack is in PSRAM: the main task writes
                    if crate::on_main(move || crate::config::save_blob(NVS_KEY, &b)) == Some(true) {
                        saved = Some((at, here));
                        log::info!("weather: forecast saved, {n} bytes");
                    }
                }
                *WX.lock().unwrap() = Some(w);
                ERR.lock().unwrap().clear();
                got = Some((Instant::now(), here));
                EVERY
            }
            Err(e) => {
                log::warn!("weather: {e}");
                *ERR.lock().unwrap() = e;
                got = None;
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
    let mut saved = None;
    if let Some(here) = crate::grid::coords().map(place) {
        if let Some(w) = crate::config::load_blob(NVS_KEY).and_then(|b| unpack(&b, here)) {
            log::info!("weather: forecast of {} restored", taken(&w));
            saved = Some((w.at, here));
            *WX.lock().unwrap() = Some(w);
            GEN.fetch_add(1, Ordering::Relaxed);
        }
    }
    // TLS handshake needs a deep stack; PSRAM is fine (no flash writes in this task)
    crate::spawn_psram(c"weather", 16384, 3, Some(0), move || task(rx, saved));
}
