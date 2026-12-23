//! Air quality outside for the weather tile and page: AQI (US scale) and PM2.5 of today and tomorrow, hour by hour,
//! from Open-Meteo (CAMS model, cells of about 40 km here: a forecast, not a station). Asked every hour by the task of
//! market.rs, only while a weather tile is on the screen and the home's coordinates are set. Not kept in flash.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;

use serde::Deserialize;

use crate::https::Client;

/// An answer older than this is not shown.
const FRESH: i64 = 3 * 3600;
const DAYS: usize = 2;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Air {
    pub aqi: u16,
    /// µg/m³
    pub pm: Option<u16>,
}

struct Forecast {
    /// Local time of the answer, and of its first hour (midnight).
    at: i64,
    from: i64,
    hours: Vec<Option<Air>>,
}

static DATA: Mutex<Option<Forecast>> = Mutex::new(None);
static GEN: AtomicU32 = AtomicU32::new(0);

pub fn gen() -> u32 {
    GEN.load(Ordering::Relaxed)
}

/// Changes when what is shown does.
pub fn key() -> (u32, i64, bool) {
    let now = crate::rules::local_now().unwrap_or(0);
    (gen(), now / 3600, now_at(now).is_some())
}

/// At local time `t`.
fn at(t: i64, now: i64) -> Option<Air> {
    let d = DATA.lock().unwrap();
    let d = d.as_ref().filter(|d| (0..=FRESH).contains(&(now - d.at)))?;
    *d.hours.get(usize::try_from((t - d.from).div_euclid(3600)).ok()?)?
}

fn now_at(now: i64) -> Option<Air> {
    at(now, now)
}

pub fn now() -> Option<Air> {
    now_at(crate::rules::local_now()?)
}

/// The 24 hours of the day that starts at local time `midnight`; None = nothing known about it.
pub fn day(midnight: i64) -> Option<[Option<Air>; 24]> {
    let now = crate::rules::local_now()?;
    let h: [Option<Air>; 24] = std::array::from_fn(|i| at(midnight + i as i64 * 3600, now));
    h.iter().any(Option::is_some).then_some(h)
}

/// 0 = good … 5 = hazardous, the steps of the US scale.
pub fn level(aqi: u16) -> usize {
    [50, 100, 150, 200, 300].iter().position(|m| aqi <= *m).unwrap_or(5)
}

impl Air {
    pub fn level(&self) -> usize {
        level(self.aqi)
    }

    pub fn word(&self) -> &'static str {
        ["tốt", "trung bình", "kém", "xấu", "rất xấu", "nguy hại"][self.level()]
    }

    /// "153": beside the face on a tile.
    pub fn short(&self) -> String {
        self.aqi.to_string()
    }

    /// "AQI 153 (xấu), PM2.5 47"
    pub fn long(&self) -> String {
        let pm = self.pm.map(|v| format!(", PM2.5 {v}")).unwrap_or_default();
        format!("AQI {} ({}){pm}", self.aqi, self.word())
    }

    /// The most of it that has room, on the page of the weather.
    pub fn fitting(&self, fits: impl Fn(&str) -> bool) -> String {
        let mid = format!("AQI {} ({})", self.aqi, self.word());
        [self.long(), mid].into_iter().find(|t| fits(t)).unwrap_or_else(|| format!("AQI {}", self.aqi))
    }
}

#[derive(Deserialize)]
struct Answer {
    hourly: Hourly,
}

#[derive(Deserialize)]
struct Hourly {
    time: Vec<String>,
    us_aqi: Vec<Option<f32>>,
    #[serde(default)]
    pm2_5: Vec<Option<f32>>,
}

/// First hour (local time) and the hours.
fn parse(body: &[u8]) -> Result<(i64, Vec<Option<Air>>), String> {
    let j: Answer = serde_json::from_slice(body).map_err(|e| format!("Không đọc được chất lượng không khí ({e})"))?;
    let h = &j.hourly;
    let num = |a: usize, b: usize| h.time.first().and_then(|t| t.get(a..b)).and_then(|v| v.parse::<i64>().ok());
    let (Some(y), Some(m), Some(d)) = (num(0, 4), num(5, 7), num(8, 10)) else {
        return Err("Chất lượng không khí không có ngày".into());
    };
    let hours: Vec<_> = (0..h.us_aqi.len().min(DAYS * 24))
        .map(|i| {
            let whole = |v: Option<&Option<f32>>| v.copied().flatten().filter(|v| (0.0..2000.0).contains(v)).map(|v| v.round() as u16);
            Some(Air { aqi: whole(h.us_aqi.get(i))?, pm: whole(h.pm2_5.get(i)) })
        })
        .collect();
    if hours.iter().all(Option::is_none) {
        return Err("Chất lượng không khí không có số liệu".into());
    }
    Ok(((crate::lunar::jd(d, m, y) - 2_440_588) * 86_400, hours))
}

pub fn fetch((lat, lon): (f64, f64), now: i64) -> Result<(), String> {
    let url = format!(
        "https://air-quality-api.open-meteo.com/v1/air-quality?latitude={lat:.4}&longitude={lon:.4}\
         &hourly=us_aqi,pm2_5&timezone=Asia%2FHo_Chi_Minh&forecast_days={DAYS}"
    );
    let (status, body) = Client::new("Open-Meteo").get(&url, 16 * 1024)?;
    if status != 200 {
        return Err(format!("Open-Meteo báo lỗi {status} (chất lượng không khí)"));
    }
    let (from, hours) = parse(&body)?;
    *DATA.lock().unwrap() = Some(Forecast { at: now, from, hours });
    GEN.fetch_add(1, Ordering::Relaxed);
    Ok(())
}

/// Forget it: the home moved.
pub fn clear() {
    *DATA.lock().unwrap() = None;
    GEN.fetch_add(1, Ordering::Relaxed);
}
