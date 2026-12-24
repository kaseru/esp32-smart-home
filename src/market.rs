//! Exchange rates, gold, silver, crypto and stock prices for the 7" tiles and their page (quotes.rs draws them).
//!
//! - Rates: Vietcombank's table as JSON, with the one of the working day before for the change; its public XML when
//!   that fails (no change then). Every 30 minutes from 8:00 to 17:00, else every 3 hours.
//! - Gold and silver: Phú Quý's price page, with the one of the day before for the change; PNJ (gold only, no change)
//!   when that fails. The world's prices from gold-api.com, against the ones at 0:00 UTC in the files of
//!   fawazahmed0/currency-api. Every 30 minutes from 8:00 to 20:00, else every 3 hours.
//! - Crypto: Binance against USDT, with the change of the last 24 hours; CoinGecko when that fails. Every 5 minutes.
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
pub const MAX_FX: usize = 16;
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

/// Gold and silver, on the same tile as the rates: code, short name, name, unit.
pub const METALS: [(&str, &str, &str, &str); 6] = [
    ("SJC", "Vàng SJC", "Vàng miếng SJC", LUONG),
    ("NHAN", "Nhẫn 9999", "Nhẫn trơn 999.9", LUONG),
    ("24K", "Vàng 24K", "Vàng trang sức 999.9", LUONG),
    ("BAC", "Bạc 999", "Bạc thỏi, bạc miếng 999", LUONG),
    ("XAU", "Vàng TG", "Vàng thế giới", "USD/ounce"),
    ("XAG", "Bạc TG", "Bạc thế giới", "USD/ounce"),
];
const LUONG: &str = "nghìn đồng/lượng";

pub fn metal(code: &str) -> Option<&'static (&'static str, &'static str, &'static str, &'static str)> {
    METALS.iter().find(|m| m.0 == code)
}

/// Crypto, on the same tile: code, name, name at CoinGecko. Prices in USD.
pub const COINS: [(&str, &str, &str); 10] = [
    ("BTC", "Bitcoin", "bitcoin"),
    ("ETH", "Ethereum", "ethereum"),
    ("BNB", "BNB", "binancecoin"),
    ("SOL", "Solana", "solana"),
    ("XRP", "XRP", "ripple"),
    ("DOGE", "Dogecoin", "dogecoin"),
    ("ADA", "Cardano", "cardano"),
    ("TRX", "TRON", "tron"),
    ("LTC", "Litecoin", "litecoin"),
    ("LINK", "Chainlink", "chainlink"),
];

/// Which page a code of the rate tile is on: "fx", "metal", "coin".
pub fn group(code: &str) -> &'static str {
    match table_of(code) {
        BANK => "fx",
        COIN => "coin",
        _ => "metal",
    }
}

/// Code (as VNDirect has it), name, number at VPS.
pub const INDEXES: [(&str, &str, &str); 4] = [("VNINDEX", "VN-Index", "10"), ("VN30", "VN30", "11"), ("HNX", "HNX-Index", "02"), ("UPCOM", "UPCoM", "03")];

fn index(code: &str) -> Option<&'static (&'static str, &'static str, &'static str)> {
    INDEXES.iter().find(|i| i.0 == code)
}

/// A code that a tile may hold; whether such a share exists is only known by asking (`check`).
pub fn valid(kind: &str, code: &str) -> bool {
    match kind {
        "fx" => table_of(code) != BANK || CURRENCIES.iter().any(|c| c.0 == code),
        _ => index(code).is_some() || ((3..=8).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())),
    }
}

pub fn default_code(kind: &str) -> &'static str {
    if kind == "fx" { "USD" } else { "VNINDEX" }
}

// ---------------------------------------------------------------- values

/// VND for one unit, metals in their own unit (`cash` = `transfer` = what the shop pays); 0 = not traded that way.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rate {
    pub code: String,
    pub cash: f32,
    pub transfer: f32,
    pub sell: f32,
    /// Selling price, against the (working) day before; crypto: 24 hours before.
    pub change: Option<f32>,
    /// Highest and lowest of the last 24 hours, crypto only; 0 = not known.
    pub hi: f32,
    pub lo: f32,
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

/// The table of one source.
#[derive(Default)]
struct Table {
    rates: Vec<Rate>,
    /// Local time of the last good answer.
    at: i64,
    err: String,
    /// The table of a day before: its day, code and selling price.
    before: Option<(i64, Vec<(String, f32)>)>,
}

/// Places in `Data::tables`: the bank, the gold shop, the world's prices, crypto.
const BANK: usize = 0;
const SHOP: usize = 1;
const WORLD: usize = 2;
const COIN: usize = 3;

fn table_of(code: &str) -> usize {
    match code {
        "XAU" | "XAG" => WORLD,
        c if metal(c).is_some() => SHOP,
        c if COINS.iter().any(|x| x.0 == c) => COIN,
        _ => BANK,
    }
}

#[derive(Default)]
struct Data {
    tables: [Table; 4],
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
    tables: [const { Table { rates: Vec::new(), at: 0, err: String::new(), before: None } }; 4],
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
    if v <= 0.0 { "–".into() } else { figure(v, if v >= 1000.0 { 0 } else if v >= 100.0 { 1 } else if v >= 1.0 { 2 } else { 4 }) }
}

/// As the bank's table has it.
pub fn rate_full(v: f32) -> String {
    if v <= 0.0 { "–".into() } else { figure(v, if v.fract() == 0.0 { 0 } else if v >= 1.0 { 2 } else { 4 }) }
}

fn signed(v: f32, dec: usize) -> String {
    let s = figure(v, dec);
    if v > 0.0 && s.bytes().any(|b| (b'1'..=b'9').contains(&b)) { format!("+{s}") } else { s }
}

pub fn name_of(kind: &str, code: &str) -> String {
    if kind == "fx" {
        if let Some(m) = metal(code) {
            return m.1.into();
        }
        return CURRENCIES.iter().find(|c| c.0 == code).map_or(code, |c| c.1).to_string();
    }
    index(code).map_or(code, |i| i.1).to_string()
}

/// The bank's table.
pub fn rates() -> Vec<Rate> {
    DATA.lock().unwrap().tables[BANK].rates.clone()
}

/// A currency or a metal.
pub fn rate_of(code: &str) -> Option<Rate> {
    DATA.lock().unwrap().tables[table_of(code)].rates.iter().find(|r| r.code == code).cloned()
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
    let mut l = Line { code: code.into(), name: if kind == "fx" && metal(code).is_none() { code.into() } else { name_of(kind, code) }, price: "–".into(), buy: "–".into(), diff: String::new(), pct: String::new(), trend: Trend::Flat, known: false };
    if kind == "fx" {
        if let Some(r) = d.tables[table_of(code)].rates.iter().find(|r| r.code == code) {
            l.known = true;
            l.price = rate(r.sell);
            l.buy = rate(if transfer { r.transfer } else { r.cash });
            if let Some(c) = r.change.filter(|_| r.sell > 0.0) {
                l.trend = Trend::of(c);
                l.diff = signed(c, if r.sell >= 1000.0 { 0 } else if r.sell >= 1.0 { 2 } else { 4 });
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

/// The tables that `codes` are in.
fn tables(codes: &[String]) -> impl Iterator<Item = usize> + '_ {
    (BANK..=COIN).filter(|t| codes.iter().any(|c| table_of(c) == *t))
}

pub fn error(kind: &str, codes: &[String]) -> String {
    let d = DATA.lock().unwrap();
    if kind != "fx" {
        return d.stk_err.clone();
    }
    tables(codes).map(|t| &d.tables[t].err).find(|e| !e.is_empty()).cloned().unwrap_or_default()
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

/// Time of the last good answer; the oldest one when the codes are from several sources.
pub fn taken(kind: &str, codes: &[String]) -> Option<String> {
    let d = DATA.lock().unwrap();
    let at = if kind == "fx" { tables(codes).map(|t| d.tables[t].at).filter(|at| *at > 0).min().unwrap_or(0) } else { d.stk_at };
    (at > 0).then(|| stamp(at, rules::local_now().unwrap_or(at)))
}

/// What must be said beside the values: they are old (true), the market is closed. None = all as usual.
pub fn note(kind: &str, codes: &[String]) -> Option<(String, bool)> {
    let now = rules::local_now()?;
    let d = DATA.lock().unwrap();
    // an answer was due for a while and did not come
    let old = |at: i64, err: &str, tick: i64| at > 0 && (!err.is_empty() || (at < tick && now - tick > 15 * 60));
    let since = |at: i64| Some((format!("lúc {}", stamp(at, now)), true));
    if kind == "fx" {
        // asked for every few minutes: there is no moment that an answer was due at
        let late = |t: usize| t == COIN && d.tables[t].at > 0 && now - d.tables[t].at > 20 * 60;
        return tables(codes).filter(|t| late(*t) || old(d.tables[*t].at, &d.tables[*t].err, fx_tick(now, *t))).map(|t| d.tables[t].at).min().and_then(since);
    }
    if d.stk_at == 0 {
        return None;
    }
    if old(d.stk_at, &d.stk_err, stk_tick(now)) {
        return since(d.stk_at);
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
    (GEN.load(Ordering::Relaxed), note(kind, &grid::codes(kind)))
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

/// The last moment, now or before, at which this table had to be asked for.
fn fx_tick(now: i64, table: usize) -> i64 {
    let t = now.rem_euclid(DAY);
    if table == COIN {
        return now - t.rem_euclid(300);
    }
    let end = if table == BANK { hm(17, 0) } else { hm(20, 0) };
    let every = if (hm(8, 0)..end).contains(&t) { hm(0, 30) } else { hm(3, 0) };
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
    Ok(table(j.data.into_iter().map(|r| Rate { cash: money(&r.cash), transfer: money(&r.transfer), sell: money(&r.sell), code: r.currency_code, ..Rate::default() })))
}

fn parse_vcb_xml(body: &[u8]) -> Result<Vec<Rate>, String> {
    let text = String::from_utf8_lossy(body);
    let rows = text.split("<Exrate ").skip(1).map(|row| {
        let attr = |k: &str| row.split_once(&format!("{k}=\"")).and_then(|(_, r)| r.split_once('"')).map_or("", |(v, _)| v);
        Rate { code: attr("CurrencyCode").trim().into(), cash: money(attr("Buy")), transfer: money(attr("Transfer")), sell: money(attr("Sell")), ..Rate::default() }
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
    let table = match now_table {
        Ok(t) if !t.is_empty() => t,
        other => {
            log::warn!("rates: {}, asking for the XML", other.err().unwrap_or("bảng trống".into()));
            drop(c);
            let (status, body) = Client::new(VCB).get("https://portal.vietcombank.com.vn/Usercontrols/TVPortal.TyGia/pXML.aspx?b=10", 16 * 1024)?;
            if status != 200 {
                return Err(format!("{VCB} báo lỗi {status}"));
            }
            let t = parse_vcb_xml(&body)?;
            put_table(BANK, t, None, now);
            return Ok(());
        }
    };
    let prev = working_day_before(day);
    let mut before = DATA.lock().unwrap().tables[BANK].before.take().filter(|b| b.0 == prev);
    if before.is_none() {
        match vcb_day(&mut c, Some(prev)) {
            Ok(t) if !t.is_empty() => before = Some((prev, sells(t))),
            Ok(_) => log::warn!("rates: no table of the day before"),
            Err(e) => log::warn!("rates: day before: {e}"),
        }
    }
    put_table(BANK, table, before, now);
    Ok(())
}

/// `t` with the change against the table of the day before, if there is one.
fn put_table(place: usize, mut t: Vec<Rate>, before: Option<(i64, Vec<(String, f32)>)>, now: i64) {
    for r in t.iter_mut().filter(|_| before.is_some()) {
        r.change = before.iter().flat_map(|b| &b.1).find(|o| o.0 == r.code).map(|o| ((r.sell - o.1) * 100.0).round() / 100.0);
    }
    let mut d = DATA.lock().unwrap();
    let d = &mut d.tables[place];
    (d.rates, d.before, d.at) = (t, before, now);
}

// ---------------------------------------------------------------- gold and silver

const PQ: &str = "Phú Quý";

fn metal_rate(code: &str, buy: f32, sell: f32) -> Rate {
    Rate { code: code.into(), cash: buy, transfer: buy, sell, ..Rate::default() }
}

/// The table of Phú Quý's page and its day. The page has VND for a chỉ, a tenth of a lượng.
fn parse_pq(body: &[u8]) -> Result<(Option<i64>, Vec<Rate>), String> {
    let text = String::from_utf8_lossy(body);
    let mut out: Vec<Rate> = Vec::new();
    for row in text.split("<tr>").skip(1) {
        let mut cells = row.split("<td").skip(1).map(|c| c.split_once('>').and_then(|c| c.1.split_once('<')).map_or("", |c| c.0.trim()));
        let (Some(name), Some(buy), Some(sell)) = (cells.next(), cells.next(), cells.next()) else { continue };
        let code = match name {
            n if n.contains("phi SJC") => continue,
            n if n.contains("SJC") => "SJC",
            n if n.starts_with("Nhẫn") => "NHAN",
            n if n.contains("trang sức 999.9") => "24K",
            n if n.starts_with("Bạc thỏi") || n.starts_with("Bạc miếng") => "BAC",
            _ => continue,
        };
        let sell = (money(sell) / 100.0).round();
        if sell > 0.0 && !out.iter().any(|r| r.code == code) {
            out.push(metal_rate(code, (money(buy) / 100.0).round(), sell));
        }
    }
    if out.is_empty() {
        return Err(format!("Không đọc được bảng giá vàng, bạc của {PQ}"));
    }
    // "cập nhật lần cuối lúc 18:15 23/12/2026"
    let day = text.split_once("lần cuối lúc ").and_then(|(_, t)| {
        let mut n = t.split('<').next()?.split_whitespace().nth(1)?.split('/').map(|v| v.parse::<i32>().ok());
        let (d, m, y) = (n.next()??, n.next()??, n.next()??);
        ((1..=31).contains(&d) && (1..=12).contains(&m) && (2020..2100).contains(&y)).then(|| lunar::jd(d as _, m as _, y as _) as i64)
    });
    Ok((day, out))
}

#[derive(Deserialize)]
struct PnjTable {
    data: Vec<PnjRow>,
}

#[derive(Deserialize)]
struct PnjRow {
    masp: String,
    #[serde(default)]
    giaban: Num,
    #[serde(default)]
    giamua: Num,
}

/// PNJ has thousand VND for a chỉ, and no silver.
fn parse_pnj(body: &[u8]) -> Result<Vec<Rate>, String> {
    let j: PnjTable = serde_json::from_slice(body).map_err(|e| format!("Không đọc được giá vàng của PNJ ({e})"))?;
    let code = |m: &str| [("SJC", "SJC"), ("N24K", "NHAN"), ("24K", "24K")].into_iter().find(|c| c.0 == m).map(|c| c.1);
    let t: Vec<Rate> = j.data.iter().filter_map(|r| Some(metal_rate(code(&r.masp)?, r.giamua.get() * 10.0, r.giaban.get() * 10.0))).filter(|r| r.sell > 0.0).collect();
    if t.is_empty() { Err("Bảng giá vàng của PNJ trống".into()) } else { Ok(t) }
}

fn page(c: &mut Client, who: &str, url: &str, max: usize) -> Result<Vec<u8>, String> {
    match c.get(url, max)? {
        (200, body) => Ok(body),
        (s, _) => Err(format!("{who} báo lỗi {s}")),
    }
}

fn sells(t: Vec<Rate>) -> Vec<(String, f32)> {
    t.into_iter().map(|r| (r.code, r.sell)).collect()
}

fn fetch_shop(now: i64) -> Result<(), String> {
    const MAX: usize = 64 * 1024;
    let mut c = Client::new(PQ);
    let (day, t) = match page(&mut c, PQ, "https://phuquygroup.vn/", MAX).and_then(|b| parse_pq(&b)) {
        Ok(t) => t,
        Err(e) => {
            log::warn!("gold: {e}, asking PNJ");
            drop(c);
            let t = parse_pnj(&page(&mut Client::new("PNJ"), "PNJ", "https://edge-api.pnj.io/ecom-frontend/v1/get-gold-price?zone=11", 16 * 1024)?)?;
            put_table(SHOP, t, None, now);
            return Ok(());
        }
    };
    // in the morning the page is still yesterday's: that one is compared with the day before it
    let prev = day.unwrap_or(jdn(now)) - 1;
    let mut before = DATA.lock().unwrap().tables[SHOP].before.take().filter(|b| b.0 == prev);
    if before.is_none() {
        let (y, m, d, _) = lunar::from_jd(prev);
        match page(&mut c, PQ, &format!("https://phuquygroup.vn/XemLai?date={y}-{m:02}-{d:02}"), MAX).and_then(|b| parse_pq(&b)) {
            Ok((_, t)) => before = Some((prev, sells(t))),
            Err(e) => log::warn!("gold: day before: {e}"),
        }
    }
    put_table(SHOP, t, before, now);
    Ok(())
}

/// The number after `key` in a flat JSON answer.
fn number_after(body: &[u8], key: &str) -> Option<f32> {
    let text = String::from_utf8_lossy(body);
    let t = text.split_once(key)?.1.trim_start();
    t.split([',', '}']).next()?.trim().parse().ok().filter(|v: &f32| v.is_finite() && *v > 0.0)
}

fn fetch_world(now: i64) -> Result<(), String> {
    const WHO: &str = "gold-api.com";
    let mut c = Client::new(WHO);
    let mut t = Vec::new();
    for code in ["XAU", "XAG"] {
        let body = page(&mut c, WHO, &format!("https://api.gold-api.com/price/{code}"), 4 * 1024)?;
        let v = number_after(&body, "\"price\":").ok_or_else(|| format!("Không đọc được giá thế giới của {WHO}"))?;
        t.push(metal_rate(code, 0.0, v));
    }
    drop(c);
    // the file of a day has the prices at its start, in UTC
    let day = jdn(now - 7 * 3600);
    let mut before = DATA.lock().unwrap().tables[WORLD].before.take().filter(|b| b.0 == day);
    if before.is_none() {
        let (y, m, d, _) = lunar::from_jd(day);
        let mut c = Client::new("jsDelivr");
        let mut ask = |code: &str| {
            let url = format!("https://cdn.jsdelivr.net/npm/@fawazahmed0/currency-api@{y}-{m:02}-{d:02}/v1/currencies/{}.min.json", code.to_lowercase());
            let v = number_after(&page(&mut c, "jsDelivr", &url, 32 * 1024)?, "\"usd\":").ok_or("không có giá")?;
            Ok::<_, String>((code.to_string(), v))
        };
        match ask("XAU").and_then(|g| Ok(vec![g, ask("XAG")?])) {
            Ok(v) => before = Some((day, v)),
            Err(e) => log::warn!("gold: world's prices at 0:00 UTC: {e}"),
        }
    }
    put_table(WORLD, t, before, now);
    Ok(())
}

// ---------------------------------------------------------------- crypto

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Ticker {
    symbol: String,
    open_price: Num,
    high_price: Num,
    low_price: Num,
    last_price: Num,
    /// Milliseconds, UTC.
    close_time: i64,
}

/// A coin that is no longer traded there keeps its last price for ever: only what is of the last hour counts.
fn parse_binance(body: &[u8], now: i64) -> Result<Vec<Rate>, String> {
    let l: Vec<Ticker> = serde_json::from_slice(body).map_err(|e| format!("Không đọc được giá của Binance ({e})"))?;
    let fresh = (now - 7 * 3600 - 3600) * 1000;
    let t: Vec<Rate> = l
        .iter()
        .filter(|x| x.close_time > fresh && x.last_price.get() > 0.0)
        .filter_map(|x| {
            let code = x.symbol.strip_suffix("USDT")?;
            let (sell, open) = (x.last_price.get(), x.open_price.get());
            Some(Rate { code: code.into(), sell, change: (open > 0.0).then_some(sell - open), hi: x.high_price.get(), lo: x.low_price.get(), ..Rate::default() })
        })
        .collect();
    if t.is_empty() { Err("Binance không có giá mới".into()) } else { Ok(t) }
}

#[derive(Deserialize)]
struct Gecko {
    usd: f32,
    #[serde(default)]
    usd_24h_change: Option<f32>,
}

fn parse_gecko(body: &[u8]) -> Result<Vec<Rate>, String> {
    let j: BTreeMap<String, Gecko> = serde_json::from_slice(body).map_err(|e| format!("Không đọc được giá của CoinGecko ({e})"))?;
    let t: Vec<Rate> = COINS
        .iter()
        .filter_map(|c| {
            let g = j.get(c.2).filter(|g| g.usd > 0.0)?;
            // percent of the price a day before
            let change = g.usd_24h_change.filter(|p| *p > -100.0).map(|p| g.usd - g.usd / (1.0 + p / 100.0));
            Some(Rate { code: c.0.into(), sell: g.usd, change, ..Rate::default() })
        })
        .collect();
    if t.is_empty() { Err("CoinGecko không có giá".into()) } else { Ok(t) }
}

fn fetch_coins(now: i64) -> Result<(), String> {
    let list = COINS.map(|c| format!("%22{}USDT%22", c.0)).join(",");
    let url = format!("https://api.binance.com/api/v3/ticker/24hr?type=MINI&symbols=%5B{list}%5D");
    let t = page(&mut Client::new("Binance"), "Binance", &url, 16 * 1024).and_then(|b| parse_binance(&b, now)).or_else(|e| {
        log::warn!("crypto: {e}, asking CoinGecko");
        let url = format!("https://api.coingecko.com/api/v3/simple/price?ids={}&vs_currencies=usd&include_24hr_change=true", COINS.map(|c| c.2).join(","));
        parse_gecko(&page(&mut Client::new("CoinGecko"), "CoinGecko", &url, 16 * 1024)?)
    })?;
    put_table(COIN, t, None, now);
    Ok(())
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
    /// In the order of `Data::tables`.
    fx: [Job; 4],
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
        // each page has all of its kind
        let [bank, metals, coins] = ["fx", "metal", "coin"].map(|g| fx.iter().any(|c| group(c) == g));
        for (t, on, what, fetch) in [(BANK, bank, "rates", fetch_rates as fn(i64) -> Result<(), String>), (SHOP, metals, "gold", fetch_shop), (WORLD, metals, "world gold", fetch_world), (COIN, coins, "crypto", fetch_coins)] {
            if on && self.fx[t].due(fx_tick(now, t)) {
                let e = self.fx[t].done(what, now, fetch(now));
                DATA.lock().unwrap().tables[t].err = e;
                GEN.fetch_add(1, Ordering::Relaxed);
            }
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
        let codes = grid::codes(kind);
        let lines = lines(kind, &codes, false);
        json!({
            "error": error(kind, &codes),
            "at": taken(kind, &codes),
            "note": note(kind, &codes).map(|n| n.0),
            "now": lines.iter().map(|l| json!({ "code": l.code, "name": l.name, "price": l.price, "pct": l.pct })).collect::<Vec<_>>(),
        })
    };
    json!({
        "currencies": CURRENCIES.iter().map(|c| json!([c.0, c.1])).collect::<Vec<_>>(),
        "metals": METALS.iter().map(|m| json!([m.0, m.1, m.2, m.3])).collect::<Vec<_>>(),
        "coins": COINS.iter().map(|c| json!([c.0, c.1])).collect::<Vec<_>>(),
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
            let Jobs { fx: [a, b, c, e], stk, hist, air, .. } = &mut self.0;
            for j in [a, b, c, e, stk, hist, air] {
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
