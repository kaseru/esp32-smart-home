//! Exchange rates and stock prices for the 7" tiles and their page (quotes.rs draws them).
//!
//! - Rates: Vietcombank's table as JSON, with the one of the working day before for the change; its public XML when
//!   that fails (no change then). Every 30 minutes from 8:00 to 17:00, else every 3 hours.
//! - Prices: VPS price board, every 3 minutes while the market is open and once more at 15:10; VNDirect when that
//!   fails. The daily closes of the chart come from VNDirect, once a day.
//!
//! Only the codes on the screen are asked for, and nothing without such a tile or while the screen rests. None of the
//! JSON addresses is documented, so each has another source behind it. The last values stay through errors, with
//! their time. One task does all of it one after the other, and the air quality (air.rs) too.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError, SyncSender};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{json, Value};

use crate::https::Client;
use crate::{air, grid, lunar, rules};

/// Different codes on the whole screen.
pub const MAX_FX: usize = 6;
pub const MAX_STK: usize = 10;
/// Closes on the chart.
pub const CHART: usize = 30;

/// Vietcombank's table.
pub const CURRENCIES: [(&str, &str); 20] = [
    ("USD", "Đô la Mỹ"),
    ("EUR", "Euro"),
    ("GBP", "Bảng Anh"),
    ("JPY", "Yên Nhật"),
    ("AUD", "Đô la Úc"),
    ("SGD", "Đô la Singapore"),
    ("THB", "Baht Thái"),
    ("CAD", "Đô la Canada"),
    ("CHF", "Franc Thụy Sĩ"),
    ("HKD", "Đô la Hồng Kông"),
    ("CNY", "Nhân dân tệ"),
    ("DKK", "Krone Đan Mạch"),
    ("INR", "Rupee Ấn Độ"),
    ("KRW", "Won Hàn Quốc"),
    ("KWD", "Dinar Kuwait"),
    ("MYR", "Ringgit Malaysia"),
    ("NOK", "Krone Na Uy"),
    ("RUB", "Rúp Nga"),
    ("SAR", "Riyal Ả Rập Xê Út"),
    ("SEK", "Krona Thụy Điển"),
];

/// Code (as VNDirect has it), name, number at VPS.
pub const INDEXES: [(&str, &str, &str); 4] = [("VNINDEX", "VN-Index", "10"), ("VN30", "VN30", "11"), ("HNX", "HNX-Index", "02"), ("UPCOM", "UPCoM", "03")];

fn index(code: &str) -> Option<&'static (&'static str, &'static str, &'static str)> {
    INDEXES.iter().find(|i| i.0 == code)
}

/// A code that a tile may hold; whether such a share exists is only known by asking (`check`).
pub fn valid(kind: &str, code: &str) -> bool {
    match kind {
        "fx" => CURRENCIES.iter().any(|c| c.0 == code),
        _ => index(code).is_some() || ((3..=8).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())),
    }
}

pub fn default_code(kind: &str) -> &'static str {
    if kind == "fx" { "USD" } else { "VNINDEX" }
}

// ---------------------------------------------------------------- values

/// VND for one unit; 0 = the bank does not trade it that way.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rate {
    pub code: String,
    pub cash: f32,
    pub transfer: f32,
    pub sell: f32,
    /// Selling price, against the working day before.
    pub change: Option<f32>,
}

/// Prices in thousand VND, indexes in points.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Quote {
    pub code: String,
    pub price: f32,
    /// Reference price: what the change is counted from.
    pub re: f32,
    /// 0 = not known (indexes, VNDirect).
    pub ceil: f32,
    pub floor: f32,
    pub hi: f32,
    pub lo: f32,
    /// Nothing traded yet: `price` is the reference.
    pub idle: bool,
}

/// Up, down, unchanged, at the ceiling, at the floor: also the place of its colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Trend {
    Up,
    Down,
    Flat,
    Ceil,
    Floor,
}

impl Trend {
    /// -1, 0, 1
    pub fn dir(self) -> i32 {
        match self {
            Trend::Up | Trend::Ceil => 1,
            Trend::Down | Trend::Floor => -1,
            Trend::Flat => 0,
        }
    }

    fn of(change: f32) -> Trend {
        if change > 0.0 {
            Trend::Up
        } else if change < 0.0 {
            Trend::Down
        } else {
            Trend::Flat
        }
    }
}

impl Quote {
    pub fn trend(&self) -> Trend {
        let same = |a: f32, b: f32| b > 0.0 && (a - b).abs() < 0.004;
        if self.idle || same(self.price, self.re) {
            Trend::Flat
        } else if same(self.price, self.ceil) {
            Trend::Ceil
        } else if same(self.price, self.floor) {
            Trend::Floor
        } else {
            Trend::of(self.price - self.re)
        }
    }
}

/// Daily closes, oldest first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hist {
    /// Julian day numbers.
    pub days: Vec<i64>,
    pub close: Vec<f32>,
}

#[derive(Default)]
struct Data {
    rates: Vec<Rate>,
    /// Local time of the last good answer.
    fx_at: i64,
    fx_err: String,
    /// The table of a day before: its day, code and selling price.
    before: Option<(i64, Vec<(String, f32)>)>,
    quotes: Vec<Quote>,
    stk_at: i64,
    stk_err: String,
    hist: BTreeMap<String, Hist>,
    /// Last day (Julian day number) seen trading.
    traded: i64,
    /// Asked for and not there.
    unknown: Vec<String>,
}

static DATA: Mutex<Data> = Mutex::new(Data {
    rates: Vec::new(),
    fx_at: 0,
    fx_err: String::new(),
    before: None,
    quotes: Vec::new(),
    stk_at: 0,
    stk_err: String::new(),
    hist: BTreeMap::new(),
    traded: 0,
    unknown: Vec::new(),
});
/// Bumped on every new value or error (tile redraw).
static GEN: AtomicU32 = AtomicU32::new(0);

fn jdn(local: i64) -> i64 {
    local.div_euclid(DAY) + 2_440_588
}

// ---------------------------------------------------------------- for the drawing

/// One code in words and figures.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub code: String,
    pub name: String,
    /// "26.250"; "–" = not known, "Không có mã" = there is no such share.
    pub price: String,
    /// Buying price (rates).
    pub buy: String,
    /// "-14,00" and "-0,86%"; empty = not known.
    pub diff: String,
    pub pct: String,
    pub trend: Trend,
    pub known: bool,
}

/// Vietnamese figures: 26.250 / 1.605,59 / 47,35.
pub fn figure(v: f32, dec: usize) -> String {
    let s = format!("{:.*}", dec, v.abs());
    let (whole, frac) = s.split_once('.').unwrap_or((&s, ""));
    let mut out = String::new();
    if v < 0.0 && s.bytes().any(|b| (b'1'..=b'9').contains(&b)) {
        out.push('-');
    }
    for (i, ch) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i) % 3 == 0 {
            out.push('.');
        }
        out.push(ch);
    }
    if !frac.is_empty() {
        out.push(',');
        out.push_str(frac);
    }
    out
}

/// Short enough for a tile: no decimals from 1000 on.
fn rate(v: f32) -> String {
    if v <= 0.0 { "–".into() } else { figure(v, if v >= 1000.0 { 0 } else if v >= 100.0 { 1 } else { 2 }) }
}

/// As the bank's table has it.
pub fn rate_full(v: f32) -> String {
    if v <= 0.0 { "–".into() } else { figure(v, if v.fract() == 0.0 { 0 } else { 2 }) }
}

fn signed(v: f32, dec: usize) -> String {
    let s = figure(v, dec);
    if v > 0.0 && s.bytes().any(|b| (b'1'..=b'9').contains(&b)) { format!("+{s}") } else { s }
}

pub fn name_of(kind: &str, code: &str) -> String {
    if kind == "fx" {
        return CURRENCIES.iter().find(|c| c.0 == code).map_or(code, |c| c.1).to_string();
    }
    index(code).map_or(code, |i| i.1).to_string()
}

pub fn rates() -> Vec<Rate> {
    DATA.lock().unwrap().rates.clone()
}

pub fn quote(code: &str) -> Option<Quote> {
    DATA.lock().unwrap().quotes.iter().find(|q| q.code == code).cloned()
}

/// The closes, the last one being the price now.
pub fn hist(code: &str) -> Option<Hist> {
    let d = DATA.lock().unwrap();
    let mut h = d.hist.get(code).filter(|h| !h.close.is_empty())?.clone();
    if let Some(q) = d.quotes.iter().find(|q| q.code == code && !q.idle) {
        let last = *h.days.last()?;
        if d.traded > last {
            h.days.push(d.traded);
            h.close.push(q.price);
        } else if d.traded == last {
            *h.close.last_mut()? = q.price;
        }
    }
    let cut = h.close.len().saturating_sub(CHART);
    h.close.drain(..cut);
    h.days.drain(..cut);
    Some(h)
}

fn line_of(d: &Data, kind: &str, code: &str, transfer: bool) -> Line {
    let mut l = Line { code: code.into(), name: if kind == "fx" { code.into() } else { name_of(kind, code) }, price: "–".into(), buy: "–".into(), diff: String::new(), pct: String::new(), trend: Trend::Flat, known: false };
    if kind == "fx" {
        if let Some(r) = d.rates.iter().find(|r| r.code == code) {
            l.known = true;
            l.price = rate(r.sell);
            l.buy = rate(if transfer { r.transfer } else { r.cash });
            if let Some(c) = r.change.filter(|_| r.sell > 0.0) {
                l.trend = Trend::of(c);
                l.diff = signed(c, if r.sell >= 1000.0 { 0 } else { 2 });
                l.pct = signed(c / (r.sell - c) * 100.0, 2) + "%";
            }
        }
    } else if let Some(q) = d.quotes.iter().find(|q| q.code == code) {
        l.known = true;
        l.price = figure(q.price, 2);
        l.trend = q.trend();
        if q.re > 0.0 {
            l.diff = signed(q.price - q.re, 2);
            l.pct = signed((q.price - q.re) / q.re * 100.0, 2) + "%";
        }
    } else if d.unknown.iter().any(|c| c == code) {
        l.price = "Không có mã".into();
    }
    l
}

pub fn lines(kind: &str, codes: &[String], transfer: bool) -> Vec<Line> {
    let d = DATA.lock().unwrap();
    codes.iter().map(|c| line_of(&d, kind, c, transfer)).collect()
}

pub fn error(kind: &str) -> String {
    let d = DATA.lock().unwrap();
    if kind == "fx" { d.fx_err.clone() } else { d.stk_err.clone() }
}

/// "16:45", with the date when that is not today.
fn stamp(at: i64, now: i64) -> String {
    let t = grid::hhmm(at);
    if jdn(at) == jdn(now) {
        return t;
    }
    let (_, m, d, _) = lunar::civil(at);
    format!("{t} {d}/{m}")
}

/// Time of the last good answer.
pub fn taken(kind: &str) -> Option<String> {
    let d = DATA.lock().unwrap();
    let at = if kind == "fx" { d.fx_at } else { d.stk_at };
    (at > 0).then(|| stamp(at, rules::local_now().unwrap_or(at)))
}

/// What must be said beside the values: they are old (true), the market is closed. None = all as usual.
pub fn note(kind: &str) -> Option<(String, bool)> {
    let now = rules::local_now()?;
    let d = DATA.lock().unwrap();
    let (at, err) = if kind == "fx" { (d.fx_at, &d.fx_err) } else { (d.stk_at, &d.stk_err) };
    if at == 0 {
        return None;
    }
    let tick = if kind == "fx" { fx_tick(now) } else { stk_tick(now) };
    // an answer was due for a while and did not come
    if !err.is_empty() || (at < tick && now - tick > 15 * 60) {
        return Some((format!("lúc {}", stamp(at, now)), true));
    }
    if kind == "fx" {
        return None;
    }
    let today = jdn(now);
    match clock(now) {
        Clock::Open if d.traded == today => None,
        Clock::Lunch if d.traded == today => Some(("Nghỉ trưa".into(), false)),
        _ => {
            let last = d.hist.values().filter_map(|h| h.days.last()).max().copied().unwrap_or(0).max(d.traded);
            if last == 0 {
                return Some(("Đóng cửa".into(), false));
            }
            let (_, m, day, _) = lunar::from_jd(last);
            Some((format!("Đóng cửa {day}/{m}"), false))
        }
    }
}

/// Changes when what a tile of this kind shows does.
pub fn key(kind: &str) -> (u32, Option<(String, bool)>) {
    (GEN.load(Ordering::Relaxed), note(kind))
}

// ---------------------------------------------------------------- when to ask

const DAY: i64 = 86_400;
const fn hm(h: i64, m: i64) -> i64 {
    h * 3600 + m * 60
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Clock {
    Open,
    Lunch,
    Closed,
}

fn weekday(now: i64) -> bool {
    jdn(now).rem_euclid(7) < 5
}

fn clock(now: i64) -> Clock {
    let t = now.rem_euclid(DAY);
    if !weekday(now) || !(hm(9, 0)..hm(15, 0)).contains(&t) {
        Clock::Closed
    } else if (hm(11, 30)..hm(13, 0)).contains(&t) {
        Clock::Lunch
    } else {
        Clock::Open
    }
}

/// The last moment, now or before, at which the rates had to be asked for.
fn fx_tick(now: i64) -> i64 {
    let t = now.rem_euclid(DAY);
    let every = if (hm(8, 0)..hm(17, 0)).contains(&t) { hm(0, 30) } else { hm(3, 0) };
    now - (t - hm(8, 0)).rem_euclid(every)
}

/// 15:10 of the last working day that has reached it.
fn day_tick(now: i64) -> i64 {
    let mut t = now - now.rem_euclid(DAY) + hm(15, 10);
    while t > now || !weekday(t) {
        t -= DAY;
    }
    t
}

/// The same for the prices.
fn stk_tick(now: i64) -> i64 {
    let (t, midnight) = (now.rem_euclid(DAY), now - now.rem_euclid(DAY));
    if !weekday(now) || t < hm(9, 0) || t >= hm(15, 10) {
        return day_tick(now);
    }
    let every = |from: i64| midnight + from + (t - from) / 180 * 180;
    midnight
        + match t {
            t if t >= hm(15, 0) => hm(15, 0),
            t if t >= hm(13, 0) => return every(hm(13, 0)),
            t if t >= hm(11, 30) => hm(11, 30),
            _ => return every(hm(9, 0)),
        }
}

/// Something asked for again and again.
#[derive(Default)]
struct Job {
    /// Local time of the last good answer.
    ok: i64,
    fails: u32,
    /// Not before this, after an error.
    wait: Option<Instant>,
}

impl Job {
    fn due(&self, tick: i64) -> bool {
        self.ok < tick && self.wait.is_none_or(|t| Instant::now() >= t)
    }

    /// Ask at once: something else is wanted now.
    fn reset(&mut self) {
        *self = Job::default();
    }

    /// 5 minutes after an error, twice as long after every further one, an hour at most.
    fn done(&mut self, what: &str, now: i64, r: Result<(), String>) -> String {
        match r {
            Ok(()) => {
                *self = Job { ok: now, ..Job::default() };
                String::new()
            }
            Err(e) => {
                log::warn!("{what}: {e}");
                self.wait = Some(Instant::now() + pause(self.fails));
                self.fails += 1;
                e
            }
        }
    }
}

fn pause(fails: u32) -> Duration {
    Duration::from_secs((300u64 << fails.min(4)).min(3600))
}

// ---------------------------------------------------------------- rates

const VCB: &str = "Vietcombank";

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct VcbTable {
    #[serde(default)]
    data: Vec<VcbRow>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct VcbRow {
    currency_code: String,
    #[serde(default)]
    cash: String,
    #[serde(default)]
    transfer: String,
    #[serde(default)]
    sell: String,
}

/// "25,840.00", "-" = 0
fn money(s: &str) -> f32 {
    s.replace(',', "").trim().parse().ok().filter(|v: &f32| v.is_finite() && *v > 0.0).unwrap_or(0.0)
}

/// Rows without a selling price are of no use.
fn table(rows: impl Iterator<Item = Rate>) -> Vec<Rate> {
    rows.filter(|r| r.sell > 0.0 && r.code.len() == 3).take(40).collect()
}

fn parse_vcb(body: &[u8]) -> Result<Vec<Rate>, String> {
    let j: VcbTable = serde_json::from_slice(body).map_err(|e| format!("Không đọc được tỷ giá của {VCB} ({e})"))?;
    Ok(table(j.data.into_iter().map(|r| Rate { cash: money(&r.cash), transfer: money(&r.transfer), sell: money(&r.sell), code: r.currency_code, change: None })))
}

fn parse_vcb_xml(body: &[u8]) -> Result<Vec<Rate>, String> {
    let text = String::from_utf8_lossy(body);
    let rows = text.split("<Exrate ").skip(1).map(|row| {
        let attr = |k: &str| row.split_once(&format!("{k}=\"")).and_then(|(_, r)| r.split_once('"')).map_or("", |(v, _)| v);
        Rate { code: attr("CurrencyCode").trim().into(), cash: money(attr("Buy")), transfer: money(attr("Transfer")), sell: money(attr("Sell")), change: None }
    });
    let t = table(rows);
    if t.is_empty() { Err(format!("Bảng tỷ giá của {VCB} trống")) } else { Ok(t) }
}

fn vcb_day(c: &mut Client, day: Option<i64>) -> Result<Vec<Rate>, String> {
    let date = day.map_or("now".into(), |d| {
        let (y, m, d, _) = lunar::from_jd(d);
        format!("{y}-{m:02}-{d:02}")
    });
    let (status, body) = c.get(&format!("https://www.vietcombank.com.vn/api/exchangerates?date={date}"), 16 * 1024)?;
    if status != 200 {
        return Err(format!("{VCB} báo lỗi {status}"));
    }
    parse_vcb(&body)
}

/// The last working day before `day`. On a weekend the table is still Friday's: that one does not count.
fn working_day_before(day: i64) -> i64 {
    let mut d = day;
    while d.rem_euclid(7) >= 5 {
        d -= 1;
    }
    d -= 1;
    while d.rem_euclid(7) >= 5 {
        d -= 1;
    }
    d
}

fn fetch_rates(now: i64) -> Result<(), String> {
    let mut c = Client::new(VCB);
    let mut day = jdn(now);
    let mut now_table = vcb_day(&mut c, None);
    if now_table.as_ref().is_ok_and(Vec::is_empty) {
        // after midnight the table of the new day is empty until the bank opens
        day -= 1;
        now_table = vcb_day(&mut c, Some(day));
    }
    let mut table = match now_table {
        Ok(t) if !t.is_empty() => t,
        other => {
            log::warn!("rates: {}, asking for the XML", other.err().unwrap_or("bảng trống".into()));
            drop(c);
            let (status, body) = Client::new(VCB).get("https://portal.vietcombank.com.vn/Usercontrols/TVPortal.TyGia/pXML.aspx?b=10", 16 * 1024)?;
            if status != 200 {
                return Err(format!("{VCB} báo lỗi {status}"));
            }
            let t = parse_vcb_xml(&body)?;
            put_rates(t, now);
            return Ok(());
        }
    };
    let prev = working_day_before(day);
    let mut before = DATA.lock().unwrap().before.take().filter(|b| b.0 == prev);
    if before.is_none() {
        match vcb_day(&mut c, Some(prev)) {
            Ok(t) if !t.is_empty() => before = Some((prev, t.into_iter().map(|r| (r.code, r.sell)).collect())),
            Ok(_) => log::warn!("rates: no table of the day before"),
            Err(e) => log::warn!("rates: day before: {e}"),
        }
    }
    if let Some((_, old)) = &before {
        for r in &mut table {
            r.change = old.iter().find(|o| o.0 == r.code).map(|o| ((r.sell - o.1) * 100.0).round() / 100.0);
        }
    }
    DATA.lock().unwrap().before = before;
    put_rates(table, now);
    Ok(())
}

fn put_rates(t: Vec<Rate>, now: i64) {
    let mut d = DATA.lock().unwrap();
    (d.rates, d.fx_at) = (t, now);
}

// ---------------------------------------------------------------- prices

const VPS: &str = "https://bgapidatafeed.vps.com.vn";

/// VPS writes some numbers as texts.
#[derive(Deserialize)]
#[serde(untagged)]
enum Num {
    F(f32),
    S(String),
    Other(serde::de::IgnoredAny),
}

impl Default for Num {
    fn default() -> Self {
        Num::F(0.0)
    }
}

impl Num {
    fn get(&self) -> f32 {
        let v = match self {
            Num::F(v) => *v,
            Num::S(s) => s.parse().unwrap_or(0.0),
            Num::Other(_) => 0.0,
        };
        if v.is_finite() && v > 0.0 { v } else { 0.0 }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct VpsShare {
    sym: String,
    #[serde(default)]
    r: Num,
    #[serde(default)]
    c: Num,
    #[serde(default)]
    f: Num,
    #[serde(default)]
    last_price: Num,
    #[serde(default)]
    high_price: Num,
    #[serde(default)]
    low_price: Num,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct VpsIndex {
    mc: String,
    #[serde(default)]
    time: String,
    #[serde(default)]
    c_index: Num,
    #[serde(default)]
    o_index: Num,
}

fn unreadable(e: serde_json::Error) -> String {
    format!("Không đọc được bảng giá của VPS ({e})")
}

fn parse_shares(body: &[u8]) -> Result<Vec<Quote>, String> {
    let l: Vec<VpsShare> = serde_json::from_slice(body).map_err(unreadable)?;
    Ok(l.into_iter()
        .filter_map(|s| {
            let (last, re) = (s.last_price.get(), s.r.get());
            let price = if last > 0.0 { last } else { re };
            (price > 0.0).then(|| Quote { code: s.sym, price, re, ceil: s.c.get(), floor: s.f.get(), hi: s.high_price.get(), lo: s.low_price.get(), idle: last <= 0.0 })
        })
        .collect())
}

/// The indexes, and the time of day of the newest one (seconds).
fn parse_indexes(body: &[u8]) -> Result<(Vec<Quote>, i64), String> {
    let l: Vec<VpsIndex> = serde_json::from_slice(body).map_err(unreadable)?;
    let secs = |t: &str| t.split(':').try_fold(0i64, |a, p| Some(a * 60 + p.parse::<i64>().ok()?)).unwrap_or(0);
    let at = l.iter().filter(|i| i.time.len() == 8).map(|i| secs(&i.time)).max().unwrap_or(0);
    let q: Vec<Quote> = l
        .iter()
        .filter_map(|i| {
            let code = INDEXES.iter().find(|x| x.2 == i.mc)?.0;
            let (now, re) = (i.c_index.get(), i.o_index.get());
            let price = if now > 0.0 { now } else { re };
            (price > 0.0).then(|| Quote { code: code.into(), price, re, idle: now <= 0.0, ..Quote::default() })
        })
        .collect();
    if q.is_empty() {
        return Err("Bảng giá của VPS trống".into());
    }
    Ok((q, at))
}

/// Prices of `codes`, those that do not exist left out; whether the market trades now.
fn from_vps(codes: &[String], now: i64) -> Result<(Vec<Quote>, bool), String> {
    let mut c = Client::new("VPS");
    let mut ask = |path: String| match c.get(&format!("{VPS}/{path}"), 32 * 1024)? {
        (200, body) => Ok(body),
        (s, _) => Err(format!("VPS báo lỗi {s}")),
    };
    // always asked for: its time tells a day of trading from a holiday
    let (mut out, at) = parse_indexes(&ask(format!("getlistindexdetail/{}", INDEXES.map(|i| i.2).join(",")))?)?;
    let shares: Vec<&str> = codes.iter().map(String::as_str).filter(|c| index(c).is_none()).collect();
    if !shares.is_empty() {
        out.extend(parse_shares(&ask(format!("getliststockdata/{}", shares.join(",")))?)?);
    }
    out.retain(|q| codes.contains(&q.code));
    let t = now.rem_euclid(DAY);
    // before it opens the board still has the time of the last close, which is yet to come today
    let live = clock(now) != Clock::Closed && at >= hm(8, 45) && at <= t + 120;
    Ok((out, live))
}

#[derive(Deserialize)]
struct Bars {
    #[serde(default)]
    t: Vec<i64>,
    #[serde(default)]
    c: Vec<f32>,
    #[serde(default)]
    h: Vec<f32>,
    #[serde(default)]
    l: Vec<f32>,
}

fn bars(c: &mut Client, code: &str, now: i64) -> Result<Bars, String> {
    // the days start at midnight UTC
    let to = now - now.rem_euclid(DAY) + DAY;
    let url = format!("https://dchart-api.vndirect.com.vn/dchart/history?resolution=D&symbol={code}&from={}&to={to}", to - 60 * DAY);
    let (status, body) = c.get(&url, 32 * 1024)?;
    if status != 200 {
        return Err(format!("VNDirect báo lỗi {status}"));
    }
    parse_bars(&body)
}

fn parse_bars(body: &[u8]) -> Result<Bars, String> {
    let b: Bars = serde_json::from_slice(body).map_err(|e| format!("Không đọc được giá của VNDirect ({e})"))?;
    if b.t.len() != b.c.len() || b.c.iter().any(|v| !v.is_finite() || *v <= 0.0) {
        return Err("Giá của VNDirect không đủ".into());
    }
    Ok(b)
}

impl Bars {
    fn hist(&self) -> Hist {
        // one more than shown: today's may still come on top
        let cut = self.c.len().saturating_sub(CHART);
        Hist { days: self.t[cut..].iter().map(|t| jdn(*t)).collect(), close: self.c[cut..].to_vec() }
    }

    fn quote(&self, code: &str) -> Option<Quote> {
        let n = self.c.len();
        let price = *self.c.last()?;
        let at = |v: &[f32]| v.get(n - 1).copied().unwrap_or(0.0);
        Some(Quote { code: code.into(), price, re: if n > 1 { self.c[n - 2] } else { price }, hi: at(&self.h), lo: at(&self.l), ..Quote::default() })
    }
}

/// The same as `from_vps`; the change is against the close before, and the closes come with it.
fn from_vnd(codes: &[String], now: i64) -> Result<(Vec<Quote>, bool), String> {
    let mut c = Client::new("VNDirect");
    let mut out = Vec::new();
    let mut last = 0;
    for code in codes {
        let b = bars(&mut c, code, now)?;
        let Some(q) = b.quote(code) else { continue };
        out.push(q);
        let h = b.hist();
        last = h.days.last().copied().unwrap_or(0).max(last);
        DATA.lock().unwrap().hist.insert(code.clone(), h);
    }
    Ok((out, last == jdn(now)))
}

fn fetch_prices(codes: &[String], now: i64) -> Result<(), String> {
    let (quotes, live) = from_vps(codes, now).or_else(|e| {
        log::warn!("prices: {e}, asking VNDirect");
        from_vnd(codes, now)
    })?;
    let mut d = DATA.lock().unwrap();
    d.unknown = codes.iter().filter(|c| !quotes.iter().any(|q| q.code == **c)).cloned().collect();
    d.quotes = quotes;
    d.stk_at = now;
    if live {
        d.traded = jdn(now);
    }
    Ok(())
}

fn fetch_hist(codes: &[String], now: i64) -> Result<(), String> {
    let mut c = Client::new("VNDirect");
    for code in codes {
        let h = bars(&mut c, code, now)?.hist();
        DATA.lock().unwrap().hist.insert(code.clone(), h);
    }
    let mut d = DATA.lock().unwrap();
    d.hist.retain(|k, _| codes.contains(k));
    Ok(())
}

/// Does this share or index exist?
fn exists(code: &str, now: i64) -> Result<bool, String> {
    if index(code).is_some() {
        return Ok(true);
    }
    let codes = [code.to_string()];
    from_vps(&codes, now).or_else(|_| from_vnd(&codes, now)).map(|(q, _)| !q.is_empty())
}

// ---------------------------------------------------------------- task

enum Msg {
    /// The layout or the coordinates changed, or Wi-Fi is back.
    Kick,
    Check(String, SyncSender<Result<bool, String>>),
}

static TX: OnceLock<SyncSender<Msg>> = OnceLock::new();

pub fn kick() {
    if let Some(tx) = TX.get() {
        let _ = tx.try_send(Msg::Kick);
    }
}

/// For GET /api/market/check: asks the price board, up to 20 s.
pub fn check(code: &str) -> Result<bool, String> {
    if !valid("stk", code) {
        return Ok(false);
    }
    let busy = || "Không kiểm tra được mã, thử lại sau ít phút.".to_string();
    let (tx, rx) = sync_channel(1);
    TX.get().ok_or_else(busy)?.try_send(Msg::Check(code.into(), tx)).map_err(|_| busy())?;
    rx.recv_timeout(Duration::from_secs(20)).map_err(|_| busy())?.map_err(|e| {
        log::warn!("check {code}: {e}");
        busy()
    })
}

/// All that is asked for and when.
#[derive(Default)]
struct Jobs {
    fx: Job,
    stk: Job,
    hist: Job,
    air: Job,
    /// What the last answers are for.
    codes: Vec<String>,
    place: Option<(i32, i32)>,
}

impl Jobs {
    /// Do what is due at local time `now`. False = nothing on the screen needs any of it.
    fn run(&mut self, now: i64) -> bool {
        let (fx, stk) = (grid::codes("fx"), grid::codes("stk"));
        let home = grid::coords().filter(|_| grid::uses_weather());
        if fx.is_empty() && stk.is_empty() && home.is_none() {
            return false;
        }
        if !fx.is_empty() && self.fx.due(fx_tick(now)) {
            let e = self.fx.done("rates", now, fetch_rates(now));
            DATA.lock().unwrap().fx_err = e;
            GEN.fetch_add(1, Ordering::Relaxed);
        }
        if !stk.is_empty() {
            if stk != self.codes {
                // the values of codes that stay are kept until the answer is there
                if stk.iter().any(|c| !self.codes.contains(c)) {
                    self.stk.reset();
                    self.hist.reset();
                }
                self.codes = stk.clone();
            }
            if self.stk.due(stk_tick(now)) {
                let e = self.stk.done("prices", now, fetch_prices(&stk, now));
                DATA.lock().unwrap().stk_err = e;
                GEN.fetch_add(1, Ordering::Relaxed);
            }
            if self.hist.due(day_tick(now)) {
                self.hist.done("closes", now, fetch_hist(&stk, now));
                GEN.fetch_add(1, Ordering::Relaxed);
            }
        }
        if let Some(home) = home {
            let here = ((home.0 * 1e4) as i32, (home.1 * 1e4) as i32);
            if self.place.is_some_and(|p| p != here) {
                self.air.reset();
                air::clear();
            }
            self.place = Some(here);
            if self.air.due(now - now.rem_euclid(3600)) {
                self.air.done("air", now, air::fetch(home, now));
            }
        }
        true
    }
}

fn task(rx: Receiver<Msg>) {
    let mut jobs = Jobs::default();
    let mut wait = Duration::from_secs(5);
    loop {
        // None = until something changes
        let msg = if wait.is_zero() { rx.recv().map_err(|_| RecvTimeoutError::Disconnected) } else { rx.recv_timeout(wait) };
        match msg {
            Ok(Msg::Check(code, to)) => {
                let r = rules::local_now().ok_or("chưa có giờ".to_string()).and_then(|now| exists(&code, now));
                let _ = to.send(r);
            }
            Ok(Msg::Kick) | Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        wait = Duration::from_secs(15);
        if crate::net::sta_state() != crate::net::StaState::Connected || crate::tune::asleep() {
            continue;
        }
        let Some(now) = rules::local_now() else { continue };
        if !jobs.run(now) {
            wait = Duration::ZERO;
        }
    }
}

pub fn start() {
    let (tx, rx) = sync_channel(4);
    let _ = TX.set(tx);
    // TLS handshake needs a deep stack; PSRAM is fine (no flash writes in this task)
    crate::spawn_psram(c"market", 16384, 3, Some(0), move || task(rx));
}

/// For GET /api/grid: what can be picked, and how it stands.
pub fn status_json() -> Value {
    let of = |kind: &str| {
        let lines = lines(kind, &grid::codes(kind), false);
        json!({
            "error": error(kind),
            "at": taken(kind),
            "note": note(kind).map(|n| n.0),
            "now": lines.iter().map(|l| json!({ "code": l.code, "name": l.name, "price": l.price, "pct": l.pct })).collect::<Vec<_>>(),
        })
    };
    json!({
        "currencies": CURRENCIES.iter().map(|c| json!([c.0, c.1])).collect::<Vec<_>>(),
        "indexes": INDEXES.iter().map(|c| json!([c.0, c.1])).collect::<Vec<_>>(),
        "max": { "fx": MAX_FX, "stk": MAX_STK },
        "fx": of("fx"),
        "stk": of("stk"),
        "air": air::now().map(|a| a.long()),
    })
}

/// Checks for tools/gridsim: parsing, times, sources failing. `answer(url)` of the mock gives the pages.
#[allow(dead_code)]
pub mod sim {
    use super::*;

    pub struct Panel(Jobs);

    impl Panel {
        pub fn new() -> Panel {
            *DATA.lock().unwrap() = Data::default();
            air::clear();
            Panel(Jobs::default())
        }
        pub fn run(&mut self, now: i64) -> bool {
            self.0.run(now)
        }
        /// The pause after an error is over.
        pub fn retry(&mut self) {
            for j in [&mut self.0.fx, &mut self.0.stk, &mut self.0.hist, &mut self.0.air] {
                j.wait = None;
            }
        }
    }
    pub fn pauses() -> Vec<u64> {
        (0..6).map(|n| pause(n).as_secs()).collect()
    }
    pub fn exists(code: &str, now: i64) -> Result<bool, String> {
        super::exists(code, now)
    }
}
