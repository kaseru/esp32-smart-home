//! `gridsim market`: the data code of the firmware (market.rs, air.rs) on made-up pages; `market live` on the real ones.

use serde_json::{json, Value};

use crate::market::{self, sim, Trend};
use crate::{air, grid, STATE};

const DAY: i64 = 86_400;
/// Monday 21 December 2026, midnight.
const MON: i64 = 20_808 * DAY;

fn at(day: i64, h: i64, m: i64) -> i64 {
    MON + day * DAY + h * 3600 + m * 60
}

struct T {
    bad: usize,
    n: usize,
}

impl T {
    fn eq<A: PartialEq + std::fmt::Debug>(&mut self, what: &str, got: A, want: A) {
        self.n += 1;
        if got != want {
            self.bad += 1;
            println!("BAD  {what}: {got:?}, not {want:?}");
        }
    }
}

fn layout(fx: &[&str], stk: &[&str], home: bool) {
    let mut l = json!({ "tpl": "F", "tiles": [{ "t": "cam" }, { "t": "fx", "c": fx }, { "t": "stk", "c": stk }, { "t": if home { "wx" } else { "" } }] });
    if home {
        (l["lat"], l["lon"]) = (json!(21.03), json!(105.85));
    }
    if fx.is_empty() {
        l["tiles"][1] = json!({ "t": "" });
    }
    if stk.is_empty() {
        l["tiles"][2] = json!({ "t": "" });
    }
    grid::save(&l).unwrap();
}

fn web(v: Value) {
    STATE.lock().unwrap().web = v;
}

/// Run the task once at `now`: the addresses it asked.
fn run(p: &mut sim::Panel, now: i64) -> Vec<String> {
    STATE.lock().unwrap().now = Some(now);
    STATE.lock().unwrap().asked.clear();
    p.run(now);
    std::mem::take(&mut STATE.lock().unwrap().asked)
}

fn count(asked: &[String], part: &str) -> usize {
    asked.iter().filter(|a| a.contains(part)).count()
}

fn codes(c: &[&str]) -> Vec<String> {
    c.iter().map(|c| c.to_string()).collect()
}

fn vcb(sell: f32) -> Value {
    json!({ "Count": 2, "Data": [
        { "currencyCode": "USD", "cash": "25840.00", "transfer": "25870.00", "sell": format!("{sell:.2}") },
        { "currencyCode": "DKK", "cash": "0.00", "transfer": "3653.49", "sell": "3793.25" }] })
}

fn idx(time: &str, now: f32) -> Value {
    json!([{ "mc": "10", "cIndex": now, "oIndex": 1600.0, "time": time }, { "mc": "11", "cIndex": 1700.5, "oIndex": 1690.0, "time": time }])
}

fn share(code: &str, last: f32) -> Value {
    json!({ "sym": code, "r": 50.0, "c": 53.5, "f": 46.5, "lastPrice": last, "highPrice": "51.2", "lowPrice": "49.0", "x": null })
}

/// Closes on the working days before local time `to`, and on that day.
fn bars(to: i64, last: f32) -> Value {
    let days: Vec<i64> = (0..=50).rev().map(|i| to.div_euclid(DAY) - i).filter(|d| (d + 3).rem_euclid(7) < 5).collect();
    let n = days.len();
    let c: Vec<f32> = (0..n).map(|i| if i + 1 == n { last } else { 40.0 + i as f32 / 10.0 }).collect();
    json!({ "t": days.iter().map(|d| d * DAY).collect::<Vec<_>>(), "c": c, "h": c, "l": c, "o": c, "s": "ok" })
}

fn air_page(v: Value) -> Value {
    json!({ "hourly": { "time": (0..48).map(|h| format!("2026-12-{}T{:02}:00", 21 + h / 24, h % 24)).collect::<Vec<_>>(), "us_aqi": (0..48).map(|_| v.clone()).collect::<Vec<_>>(), "pm2_5": vec![47.4; 48] } })
}

/// The page of the gold shop, as it is on the web.
fn pq(when: &str, sjc: &str, silver: &str) -> Value {
    let row = |n: &str, b: &str, s: &str| format!("<tr>\r\n <td class=\"text-center\">{n}</td>\r\n <td class=\"buy-price\">{b}</td>\r\n <td class=\"sell-price\">{s}</td>\r\n</tr>");
    let rows = [row("Vàng miếng SJC", "13,000,000", sjc), row("Nhẫn tròn Phú Quý 999.9", "13,000,000", "13,350,000"), row("Phú Quý 1 Lượng 999.9", "1", "1"), row("Vàng trang sức 999.9", "12,700,000", "13,200,000"), row("Vàng trang sức 999", "1", "1"), row("Vàng 999.9 phi SJC", "11,650,000", ""), row("Bạc thỏi Phú Quý 999 (1Kilo, 10 lượng)", "151,200", silver), row("Đồng bạc mỹ nghệ 999", "1", "1")];
    json!(format!("<p class=\"update-time\">Giá vàng cập nhật lần cuối lúc {when}</p><table><thead><tr><th>Loại</th></tr></thead><tbody>{}</tbody></table>", rows.concat()))
}

fn metals(t: &mut T) {
    let m = |c: &str| market::lines("fx", &codes(&[c]), false).remove(0);
    let good = json!({ "pq": pq("08:15 23/12/2026", "13,450,000", "155,900"), "pq_before": pq("", "13,500,000", "154,900"),
        "XAU": { "name": "Gold", "price": 3577.8, "symbol": "XAU" }, "XAG": { "price": 40.893 },
        "xau0": { "date": "2026-12-23", "xau": { "usdc": 1.0, "usd": 3589.8 } }, "xag0": { "xag": { "usd": 40.5 } },
        "pnj": { "data": [{ "masp": "SJC", "giaban": 13460, "giamua": 13050 }, { "masp": "N24K", "giaban": 12900, "giamua": 12450 }, { "masp": "RAW", "giaban": "", "giamua": 1 }] } });
    layout(&["SJC"], &[], false);
    let mut p = sim::Panel::new();
    web(good.clone());
    let asked = run(&mut p, at(2, 9, 5));
    t.eq("no bank for gold", count(&asked, "vietcombank"), 0);
    t.eq("the day before the page's", count(&asked, "XemLai?date=2026-12-22"), 1);
    t.eq("0:00 UTC", count(&asked, "@2026-12-23/"), 2);
    let l = m("SJC");
    t.eq("gold bar", (l.name, l.price, l.buy, l.diff, l.pct, l.trend), ("Vàng SJC".into(), "134.500".into(), "130.000".into(), "-500".into(), "-0,37%".into(), Trend::Down));
    t.eq("ring, jewellery", (m("NHAN").price, m("24K").price), ("133.500".into(), "132.000".into()));
    let l = m("BAC");
    t.eq("silver", (l.price, l.buy, l.diff), ("1.559".into(), "1.512".into(), "+10".into()));
    let l = m("XAU");
    t.eq("world gold", (l.price, l.buy, l.diff, l.pct), ("3.578".into(), "–".into(), "-12".into(), "-0,33%".into()));
    t.eq("world silver", (m("XAG").price, m("XAG").diff), ("40,89".into(), "+0,39".into()));
    t.eq("9:30", run(&mut p, at(2, 9, 30)).len(), 3);
    t.eq("19:30", run(&mut p, at(2, 19, 30)).len(), 3);
    t.eq("20:00, then 23:00", (run(&mut p, at(2, 20, 0)).len(), run(&mut p, at(2, 22, 59)).len(), run(&mut p, at(2, 23, 0)).len()), (3, 0, 3));
    // the page is still yesterday's in the morning
    let mut p = sim::Panel::new();
    let asked = run(&mut p, at(3, 5, 0));
    t.eq("5:00: the day before the page's", count(&asked, "XemLai?date=2026-12-22"), 1);
    t.eq("5:00: the day in UTC", count(&asked, "@2026-12-23/"), 2);
    // the shop fails: PNJ, without silver and change
    for broken in [json!(503), json!("<html>"), Value::Null] {
        let mut p = sim::Panel::new();
        let mut w = good.clone();
        w["pq"] = broken;
        web(w);
        run(&mut p, at(2, 9, 5));
        t.eq("from PNJ", (m("SJC").price, m("NHAN").buy, m("SJC").pct, m("BAC").price), ("134.600".into(), "124.500".into(), String::new(), "–".into()));
    }
    // one source fails: only its tile says so
    layout(&["USD", "SJC", "XAU"], &[], false);
    let mut p = sim::Panel::new();
    let mut w = good.clone();
    (w["vcb"], w["vcb_before"]) = (vcb(26250.0), vcb(26270.0));
    web(w.clone());
    run(&mut p, at(2, 9, 5));
    t.eq("all three", (m("USD").known, m("SJC").known, m("XAU").known), (true, true, true));
    w["XAU"] = json!(500);
    web(w);
    run(&mut p, at(2, 9, 31));
    let of = |c: &str| market::note("fx", &codes(&[c])).map(|n| n.0);
    t.eq("only the world's is old", (of("USD"), of("SJC"), of("XAU"), m("XAU").price), (None, None, Some("lúc 09:05".into()), "3.578".into()));
    t.eq("said for the mixed tile", market::note("fx", &codes(&["USD", "XAU"])).map(|n| n.0), Some("lúc 09:05".into()));
    // no price at 0:00 UTC: no change
    let mut p = sim::Panel::new();
    let mut w = good.clone();
    w["xau0"] = json!(404);
    web(w);
    run(&mut p, at(2, 9, 5));
    t.eq("without a change", (m("XAU").price, m("XAU").pct), ("3.578".into(), String::new()));
}

fn coins(t: &mut T) {
    let m = |c: &str| market::lines("fx", &codes(&[c]), false).remove(0);
    // local time, as the panel has it, to the milliseconds of Binance
    let row = |c: &str, open: &str, last: &str, at: i64| json!({ "symbol": format!("{c}USDT"), "openPrice": open, "highPrice": "47525.00000000", "lowPrice": "46132.61000000", "lastPrice": last, "closeTime": (at - 7 * 3600) * 1000 + 1 });
    let now = at(5, 3, 2);
    let good = |now: i64| json!([row("BTC", "47303.91000000", "47146.50000000", now), row("DOGE", "0.04993000", "0.04971000", now), row("LTC", "41.59", "42.20", now - 8 * DAY)]);
    let gecko = json!({ "bitcoin": { "usd": 47063, "usd_24h_change": -0.4 }, "dogecoin": { "usd": 0.049636, "usd_24h_change": null } });
    layout(&["BTC", "DOGE", "LTC"], &[], false);
    let mut p = sim::Panel::new();
    web(json!({ "coins": good(now), "gecko": gecko }));
    let asked = run(&mut p, now);
    t.eq("only Binance, at night too", (asked.len(), count(&asked, "binance")), (1, 1));
    let l = m("BTC");
    t.eq("bitcoin", (l.name, l.price, l.buy, l.diff, l.pct, l.trend), ("BTC".into(), "47.146".into(), "–".into(), "-157".into(), "-0,33%".into(), Trend::Down));
    t.eq("small price", (m("DOGE").price, m("DOGE").diff, m("DOGE").pct), ("0,0497".into(), "-0,0002".into(), "-0,44%".into()));
    t.eq("no longer traded", (m("LTC").known, m("LTC").price), (false, "–".into()));
    t.eq("3:04 nothing", run(&mut p, at(5, 3, 4)).len(), 0);
    web(json!({ "coins": good(at(5, 3, 5)) }));
    t.eq("3:05", run(&mut p, at(5, 3, 5)).len(), 1);
    // both fail: the old price, with its time
    web(json!({}));
    t.eq("asks both", run(&mut p, at(5, 3, 10)).len(), 2);
    t.eq("old price", (m("BTC").price, market::note("fx", &codes(&["BTC"])).map(|n| n.0)), ("47.146".into(), Some("lúc 03:05".into())));
    for broken in [json!(451), json!("<html>"), json!([]), good(now - DAY)] {
        let mut p = sim::Panel::new();
        web(json!({ "coins": broken, "gecko": gecko }));
        run(&mut p, now);
        t.eq("from CoinGecko", (m("BTC").price, m("BTC").pct, m("DOGE").price, m("DOGE").pct), ("47.063".into(), "-0,40%".into(), "0,0496".into(), String::new()));
    }
    // nothing asked for a while, without an error: said too
    STATE.lock().unwrap().now = Some(now + 21 * 60);
    t.eq("late", market::note("fx", &codes(&["BTC"])).map(|n| n.0), Some("lúc 03:02".into()));
}

fn run_all(t: &mut T) {
    let fx = |tr| market::lines("fx", &codes(&["USD"]), tr).remove(0);
    let stk = |c: &str| market::lines("stk", &codes(&[c]), false).remove(0);
    let note = |k: &str| market::note(k, &grid::codes(k)).map(|n| n.0).unwrap_or_default();

    // figures
    for (v, d, s) in [(26250.0, 0, "26.250"), (1605.59, 2, "1.605,59"), (47.35, 2, "47,35"), (-0.004, 2, "0,00"), (-1234567.0, 0, "-1.234.567"), (999.6, 0, "1.000"), (87634.41, 2, "87.634,41")] {
        t.eq("figure", market::figure(v, d), s.into());
    }
    t.eq("pauses", sim::pauses(), vec![300, 600, 1200, 2400, 3600, 3600]);

    // rates: the table, the change against the working day before
    layout(&["USD", "DKK"], &[], false);
    let mut p = sim::Panel::new();
    web(json!({ "vcb": vcb(26250.0), "vcb_before": vcb(26270.0) }));
    let asked = run(&mut p, at(2, 9, 5));
    t.eq("Wednesday: compared with Tuesday", count(&asked, "date=2026-12-22"), 1);
    let l = fx(false);
    t.eq("rate", (l.price, l.buy, l.diff, l.pct, l.trend), ("26.250".into(), "25.840".into(), "-20".into(), "-0,08%".into(), Trend::Down));
    t.eq("transfer", fx(true).buy, "25.870".into());
    t.eq("no cash", market::lines("fx", &codes(&["DKK"]), false)[0].buy.clone(), "–".into());
    t.eq("not in the table", market::lines("fx", &codes(&["EUR"]), false)[0].price.clone(), "–".into());
    t.eq("9:29 nothing", run(&mut p, at(2, 9, 29)).len(), 0);
    t.eq("9:30 only the table", run(&mut p, at(2, 9, 30)).len(), 1);
    t.eq("17:00", run(&mut p, at(2, 17, 0)).len(), 1);
    t.eq("19:59 nothing", run(&mut p, at(2, 19, 59)).len(), 0);
    t.eq("20:00", run(&mut p, at(2, 20, 0)).len(), 1);
    for (day, before) in [(0, "2026-12-18"), (4, "2026-12-24"), (5, "2026-12-24"), (6, "2026-12-24")] {
        let mut p = sim::Panel::new();
        t.eq(&format!("day {day} against {before}"), count(&run(&mut p, at(day, 10, 0)), &format!("date={before}")), 1);
    }
    // the bank's day has not begun
    let mut p = sim::Panel::new();
    web(json!({ "vcb": { "Count": 0, "Data": [] }, "vcb_before": vcb(26270.0) }));
    let asked = run(&mut p, at(2, 1, 0));
    t.eq("1:00 yesterday's table", (count(&asked, "date=2026-12-22"), count(&asked, "date=2026-12-21"), fx(false).price), (1, 1, "26.270".into()));
    // JSON fails: XML, without a change
    let mut p = sim::Panel::new();
    let xml = "<!--x--><ExrateList><Exrate CurrencyCode=\"USD\" CurrencyName=\"US\" Buy=\"25,840.00\" Transfer=\"25,870.00\" Sell=\"26,250.00\" /><Exrate CurrencyCode=\"DKK\" Buy=\"-\" Transfer=\"3,653.49\" Sell=\"3,793.25\" /></ExrateList>";
    for broken in [json!(503), json!("<html>"), Value::Null, json!({ "Data": null })] {
        web(json!({ "vcb": broken, "xml": xml }));
        run(&mut p, at(2, 9, 5));
        let l = fx(false);
        t.eq("from the XML", (l.price, l.buy, l.pct), ("26.250".into(), "25.840".into(), String::new()));
        p = sim::Panel::new();
    }
    // nothing answers: the old values with their time, tried again after a pause
    web(json!({ "vcb": vcb(26250.0), "vcb_before": vcb(26270.0) }));
    run(&mut p, at(2, 9, 5));
    web(json!({ "xml": "<ExrateList></ExrateList>" }));
    run(&mut p, at(2, 9, 31));
    t.eq("old rate", (fx(false).price, note("fx")), ("26.250".into(), "lúc 09:05".into()));
    t.eq("pause", run(&mut p, at(2, 9, 32)).len(), 0);
    web(json!({ "vcb": vcb(26251.0), "vcb_before": vcb(26270.0) }));
    p.retry();
    run(&mut p, at(2, 9, 37));
    t.eq("back", (fx(false).price, note("fx"), market::error("fx", &grid::codes("fx"))), ("26.251".into(), String::new(), String::new()));

    metals(t);
    coins(t);

    // prices
    layout(&[], &["VNINDEX", "AAA", "ZZZ"], false);
    let mut p = sim::Panel::new();
    let good = |time: &str, day: i64| json!({ "idx": idx(time, 1608.0), "stk": [share("AAA", 49.5)], "bars": bars(at(day, 0, 0), 48.0) });
    web(good("15:05:05", 1));
    // Wednesday 8:59: Tuesday's close, asked once
    run(&mut p, at(2, 8, 59));
    t.eq("before it opens", note("stk"), "Đóng cửa 22/12".into());
    t.eq("8:59 again", run(&mut p, at(2, 8, 59)).len(), 0);
    web(good("09:01:10", 1));
    let asked = run(&mut p, at(2, 9, 1));
    t.eq("9:01", (count(&asked, "vps.com"), count(&asked, "vndirect"), note("stk")), (2, 0, String::new()));
    let l = stk("AAA");
    t.eq("share", (l.price, l.diff, l.pct, l.trend), ("49,50".into(), "-0,50".into(), "-1,00%".into(), Trend::Down));
    t.eq("index", (stk("VNINDEX").price, stk("VNINDEX").pct), ("1.608,00".into(), "+0,50%".into()));
    t.eq("no such share", stk("ZZZ").price, "Không có mã".into());
    t.eq("today on the chart", market::hist("AAA").map(|h| (h.close.len(), h.close[28], h.close[29])), Some((30, 48.0, 49.5)));
    let mut n = 0;
    for m in 2..149 {
        n += (run(&mut p, at(2, 9, 0) + m * 60).len() > 0) as usize;
    }
    t.eq("9:02 to 11:28 every 3 minutes", n, 49);
    run(&mut p, at(2, 11, 31));
    t.eq("11:31", note("stk"), "Nghỉ trưa".into());
    t.eq("12:59 nothing", run(&mut p, at(2, 12, 59)).len(), 0);
    web(good("13:01:00", 1));
    t.eq("13:01", (run(&mut p, at(2, 13, 1)).len(), note("stk")), (2, String::new()));
    web(good("15:05:05", 2));
    run(&mut p, at(2, 15, 0));
    let asked = run(&mut p, at(2, 15, 10));
    t.eq("15:10 the close and the chart", (count(&asked, "vps.com"), count(&asked, "vndirect"), note("stk")), (2, 3, "Đóng cửa 23/12".into()));
    t.eq("15:11 to the next morning nothing", (0..17).map(|h| run(&mut p, at(2, 15, 11) + h * 3600).len()).sum::<usize>(), 0);
    // Saturday
    t.eq("a new panel on Saturday", { let mut p = sim::Panel::new(); web(good("15:05:05", 4)); run(&mut p, at(5, 10, 0)); let n = run(&mut p, at(5, 12, 0)).len(); (n, note("stk")) }, (0, "Đóng cửa 25/12".into()));
    // a holiday: the board still shows the close of the day before
    let mut p = sim::Panel::new();
    web(good("15:05:05", 1));
    run(&mut p, at(2, 10, 0));
    t.eq("holiday", note("stk"), "Đóng cửa 22/12".into());
    // states of a share
    for (last, want) in [(50.0, Trend::Flat), (53.5, Trend::Ceil), (46.5, Trend::Floor), (51.0, Trend::Up), (0.0, Trend::Flat)] {
        let mut p = sim::Panel::new();
        web(json!({ "idx": idx("09:20:00", 1608.0), "stk": [share("AAA", last)], "bars": bars(at(1, 0, 0), 48.0) }));
        run(&mut p, at(2, 9, 21));
        t.eq(&format!("trend at {last}"), (stk("AAA").trend, stk("AAA").price != "0,00"), (want, true));
    }
    // VPS fails in every way: VNDirect
    for broken in [Value::Null, json!(500), json!("<html>"), json!([])] {
        let mut p = sim::Panel::new();
        web(json!({ "idx": broken, "bars": { "AAA": bars(at(2, 0, 0), 48.0), "VNINDEX": bars(at(2, 0, 0), 1610.0), "ZZZ": { "t": [], "c": [], "s": "ok" } } }));
        run(&mut p, at(2, 10, 0));
        t.eq("from VNDirect", (stk("AAA").price, stk("VNINDEX").price, stk("ZZZ").price, note("stk")), ("48,00".into(), "1.610,00".into(), "Không có mã".into(), String::new()));
    }
    // both fail: old values, then the pause
    let mut p = sim::Panel::new();
    web(good("10:00:00", 1));
    run(&mut p, at(2, 10, 0));
    web(json!({}));
    run(&mut p, at(2, 10, 3));
    t.eq("old price", (stk("AAA").price, note("stk")), ("49,50".into(), "lúc 10:00".into()));
    t.eq("pause of prices", run(&mut p, at(2, 10, 6)).len(), 0);
    // another code is asked for at once
    web(json!({ "idx": idx("10:07:00", 1608.0), "stk": [share("AAA", 49.5), share("BBB", 51.0)], "bars": bars(at(1, 0, 0), 48.0) }));
    layout(&[], &["AAA", "BBB"], false);
    run(&mut p, at(2, 10, 7));
    t.eq("new code", stk("BBB").price, "51,00".into());
    t.eq("exists", (sim::exists("BBB", at(2, 10, 7)), sim::exists("QQQ", at(2, 10, 7)), sim::exists("HNX", 0)), (Ok(true), Ok(false), Ok(true)));
    web(json!({}));
    t.eq("exists without the Internet", sim::exists("BBB", at(2, 10, 7)).is_err(), true);

    // air quality
    layout(&[], &[], true);
    let mut p = sim::Panel::new();
    web(json!({ "air": air_page(json!(153)) }));
    run(&mut p, at(0, 10, 5));
    t.eq("air", air::now().map(|a| a.long()), Some("AQI 153 (xấu), PM2.5 47".into()));
    t.eq("air 10:59 nothing", run(&mut p, at(0, 10, 59)).len(), 0);
    web(json!({}));
    t.eq("air 11:00", run(&mut p, at(0, 11, 0)).len(), 1);
    STATE.lock().unwrap().now = Some(at(0, 13, 4));
    t.eq("air after 2:59", air::now().is_some(), true);
    STATE.lock().unwrap().now = Some(at(0, 13, 6));
    t.eq("air after 3:01", air::now().is_some(), false);
    for (v, l) in [(0, 0), (50, 0), (51, 1), (100, 1), (150, 2), (151, 3), (200, 3), (300, 4), (301, 5)] {
        t.eq("air level", air::level(v), l);
    }
    for broken in [json!(502), json!("{"), air_page(Value::Null), json!({ "hourly": { "time": [], "us_aqi": [] } })] {
        let mut p = sim::Panel::new();
        web(json!({ "air": broken }));
        run(&mut p, at(0, 10, 5));
        t.eq("no air", air::now(), None);
    }

    // layouts: old ones as they were, wrong ones refused
    let old = json!({ "tpl": "F", "tiles": [{ "t": "cam" }, { "t": "clk" }] });
    grid::save(&old).unwrap();
    let saved = STATE.lock().unwrap().nvs["grid"].clone();
    t.eq("an old layout gets no new fields", saved.contains("\"c\"") || saved.contains("\"tr\""), false);
    let sizes = |j: Value| {
        grid::save(&j).unwrap();
        let l = grid::get();
        let used = l.tiles.iter().enumerate().filter(|(_, t)| !t.t.is_empty()).map(|(i, t)| (i, t.t.clone(), t.s)).collect::<Vec<_>>();
        (l.tpl, used)
    };
    let s = |i: usize, t: &str, s: Option<[u8; 2]>| (i, t.to_string(), s);
    let a = json!({ "tpl": "A", "tiles": [{ "t": "cam" }, { "t": "clk" }, { "t": "wx" }, { "t": "fx" }, {}, {}, {}, {}, {}, {}, { "t": "stk" }] });
    t.eq("template A becomes G", sizes(a), ("G".into(), vec![s(0, "cam", None), s(1, "clk", Some([3, 1])), s(4, "wx", Some([3, 2])), s(10, "fx", Some([1, 2])), s(17, "stk", Some([1, 2]))]));
    let e = json!({ "tpl": "E", "tiles": [{ "t": "cam" }, { "t": "clk", "s": [2, 4] }, { "t": "wx" }, { "t": "fx", "s": [2, 1] }, { "t": "stk" }] });
    t.eq("template E becomes F", sizes(e), ("F".into(), vec![s(0, "cam", None), s(1, "clk", Some([2, 4])), s(3, "wx", None), s(5, "fx", Some([2, 1])), s(6, "stk", None)]));
    {
        let mut st = STATE.lock().unwrap();
        ["grid_F", "grid_G"].map(|k| st.nvs.remove(k));
        for (k, v) in [("grid", old.to_string()), ("grid_A", json!([{ "t": "cam" }, { "t": "clk" }]).to_string()), ("grid_E", json!([{ "t": "cam" }, { "t": "wx" }]).to_string())] {
            st.nvs.insert(k.into(), v);
        }
    }
    grid::load();
    let kept = grid::status_json()["kept"].clone();
    t.eq("tiles kept for A", (&kept["G"][1]["t"], &kept["G"][1]["s"]), (&json!("clk"), &json!([3, 1])));
    t.eq("tiles kept for E", (&kept["F"][1]["t"], &kept["F"][1]["s"]), (&json!("wx"), &json!([2, 2])));
    ["grid_A", "grid_E"].map(|k| STATE.lock().unwrap().nvs.remove(k));
    t.eq("nothing shown, nothing asked", sim::Panel::new().run(at(2, 10, 0)), false);
    let one = |tile: Value| grid::save(&json!({ "tpl": "F", "tiles": [{ "t": "cam" }, tile] })).map(|_| (grid::codes("fx"), grid::codes("stk")));
    t.eq("default rate", one(json!({ "t": "fx" })), Ok((codes(&["USD"]), vec![])));
    t.eq("default index", one(json!({ "t": "stk", "c": [] })), Ok((vec![], codes(&["VNINDEX"]))));
    t.eq("small letters, twice", one(json!({ "t": "stk", "c": ["fpt", "FPT", "vn30"] })), Ok((vec![], codes(&["FPT", "VN30"]))));
    for bad in [json!({ "t": "fx", "c": ["VND"] }), json!({ "t": "stk", "c": ["A/B?x=1"] }), json!({ "t": "stk", "c": ["AB"] }), json!({ "t": "fx", "c": ["USD", "EUR", "GBP", "JPY", "AUD", "SGD", "THB", "CAD", "CHF", "HKD", "CNY", "SJC", "XAU", "XAG", "BAC", "BTC", "ETH"] })] {
        t.eq("refused", one(bad).is_err(), true);
    }
    let many = json!({ "tpl": "F", "tiles": [{ "t": "cam" }, { "t": "stk", "c": ["AAA", "AAB", "AAC", "AAD", "AAE", "AAF"] }, { "t": "stk", "c": ["BAA", "BAB", "BAC", "BAD", "BAE"] }] });
    t.eq("11 codes on the screen", grid::save(&many), Err("Cả màn tối đa 10 mã chứng khoán, đang chọn 11".into()));
}

/// The real services, at the time of this computer.
fn live() {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64 + 7 * 3600;
    layout(&["USD", "EUR", "JPY", "KRW", "SJC", "NHAN", "24K", "BAC", "XAU", "XAG", "BTC", "ETH", "XRP", "DOGE", "LINK"], &["VNINDEX", "VN30", "HNX", "UPCOM", "FPT", "SHS", "ACV", "E1VFVN30", "ZZZQ"], true);
    STATE.lock().unwrap().live = true;
    let mut p = sim::Panel::new();
    for a in run(&mut p, now) {
        println!("  {}", a.split('&').next().unwrap());
    }
    for k in ["fx", "stk"] {
        println!("{k}: taken {:?} note {:?} error {:?}", market::taken(k, &grid::codes(k)), market::note(k, &grid::codes(k)), market::error(k, &grid::codes(k)));
        for l in market::lines(k, &grid::codes(k), false) {
            println!("  {} {} buy {} {} {} {:?} closes {:?}", l.code, l.price, l.buy, l.diff, l.pct, l.trend, market::hist(&l.code).map(|h| (h.close.len(), h.close[0], h.close[h.close.len() - 1])));
        }
    }
    println!("air: {:?}", air::now().map(|a| a.long()));
}

pub fn start(on_line: bool) {
    if on_line {
        return live();
    }
    let mut t = T { bad: 0, n: 0 };
    run_all(&mut t);
    println!("market: {} checks, {} bad", t.n, t.bad);
    if t.bad > 0 {
        std::process::exit(1);
    }
}
