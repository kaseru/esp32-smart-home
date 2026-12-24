//! Draws the 7" grid on a PC with the firmware's own drawing code, to look at a style and to check it
//! without a panel. Everything around it (devices, weather, clock) is made up in scenes.json.
//!
//! Run from outside the repository (its .cargo/config.toml builds for the chip):
//!   cd /tmp && cargo run --manifest-path <repo>/tools/gridsim/Cargo.toml -- draw <out dir> [looks=A1,A2+light+green | looks=all] [scene…]
//!   … -- market [live]   checks market.rs and air.rs on made-up pages, or on the real services (needs curl)
//!   … -- check      contrast of every text in every style, ground and tone; what the taps do
#![allow(dead_code)]

#[path = "../../../src/detail.rs"]
mod detail;
#[path = "../../../src/cambar.rs"]
mod cambar;
#[path = "../../../src/font.rs"]
mod font;
#[path = "../../../src/gfx.rs"]
mod gfx;
#[path = "../../../src/grid.rs"]
mod grid;
#[path = "../../../src/icons.rs"]
mod icons;
#[path = "../../../src/lunar.rs"]
mod lunar;
#[path = "../../../src/outline.rs"]
mod outline;
#[path = "../../../src/theme.rs"]
mod theme;
#[path = "../../../src/widgets.rs"]
mod widgets;

#[path = "../../../src/air.rs"]
mod air;
#[path = "../../../src/market.rs"]
mod market;
#[path = "../../../src/quotes.rs"]
mod quotes;

mod market_test;
mod mock;
use mock::*;

/// The zoom animation's second thread: there is no animation here.
fn spawn_psram(_: &'static std::ffi::CStr, _: usize, _: u8, _: Option<u8>, _: impl FnOnce() + Send + 'static) {}

use serde_json::Value;

const W: i32 = grid::SW;
const H: i32 = grid::SH;

/// The scene's devices, clock, weather and layout, over those of the scene "home".
fn set_up(all: &Value, name: &str) {
    let (base, s) = (&all["home"], &all[name]);
    let get = |k: &str| s.get(k).unwrap_or(&base[k]).clone();
    let mut st = STATE.lock().unwrap();
    st.now = get("now").as_i64();
    st.things = get("things");
    if let Some(m) = s["state"].as_object() {
        for (k, v) in m {
            st.things[k] = v.clone();
        }
    }
    st.connected = s["connected"].as_bool().unwrap_or(true);
    st.wx = get("wx");
    st.wx_error = s["wx_error"].as_str().unwrap_or("").into();
    st.rules = serde_json::from_value(get("rules")).unwrap();
    st.ap = s["ap"].as_bool().unwrap_or(false);
    st.sent.clear();
    st.web = base["web"].clone();
    for (k, v) in s["web"].as_object().into_iter().flatten() {
        st.web[k] = v.clone();
    }
    let now = st.now;
    for (key, v) in [("widgets", get("widgets")), ("grid", get("grid"))] {
        st.nvs.insert(key.into(), v.to_string());
    }
    drop(st);
    widgets::load();
    grid::load();
    // the real code asks the made-up pages
    let mut panel = market::sim::Panel::new();
    if let Some(now) = now {
        panel.run(now);
    }
    // later, without the Internet
    if let Some(later) = s["later"].as_i64() {
        let mut st = STATE.lock().unwrap();
        (st.now, st.web) = (now.map(|t| t + later), Value::Null);
        drop(st);
        panel.run(now.unwrap() + later);
    }
    // four cameras, two of them can be shown
    cambar::set_view(0);
    cambar::set_names(vec![(1, "Cổng".into()), (2, "Sân".into()), (3, "Bếp".into()), (4, "Gara".into())]);
    cambar::set_ok(1, true);
    cambar::set_ok(4, true);
}

fn draw(w: i32, h: i32, f: impl FnOnce(&mut gfx::Canvas)) -> Vec<u16> {
    let mut px = vec![0u16; (w * h) as usize];
    f(&mut gfx::Canvas { px: &mut px, w, h });
    px
}

/// The scene that is set up: its page, after its taps.
fn draw_scene(s: &Value) -> Vec<u16> {
    match s["page"].as_str() {
        Some("calendar") => detail::open(detail::Page::Calendar),
        Some("weather") => detail::open(detail::Page::Weather),
        Some("shares") => detail::open(detail::Page::Shares),
        Some("rates") => detail::open(detail::Page::Rates),
        Some("metals") => detail::open(detail::Page::Metals),
        Some("coins") => detail::open(detail::Page::Coins),
        _ => {}
    }
    for t in s["tap"].as_array().into_iter().flatten() {
        grid::tap(t[0].as_i64().unwrap() as i32, t[1].as_i64().unwrap() as i32);
    }
    cambar::tick();
    let px = draw(W, H, |c| grid::paint(c, None, s["zoom"] == true));
    if detail::is_open() {
        grid::tap(940, 20); // the close button
    }
    px
}

fn save(path: &std::path::Path, px: &[u16], w: i32, h: i32) {
    let rgb: Vec<u8> = px
        .iter()
        .flat_map(|v| {
            let (r, g, b) = (v >> 11, v >> 5 & 63, v & 31);
            [(r << 3 | r >> 2) as u8, (g << 2 | g >> 4) as u8, (b << 3 | b >> 2) as u8]
        })
        .collect();
    let mut e = png::Encoder::new(std::io::BufWriter::new(std::fs::File::create(path).unwrap()), w as u32, h as u32);
    e.set_color(png::ColorType::Rgb);
    e.write_header().unwrap().write_image_data(&rgb).unwrap();
}

/// A look from "A2" (on the style's own ground), "A2+light", "A2+dark", "A2+light+green", "" = no style.
fn look(s: &str) -> Option<grid::Look> {
    let mut p = s.split('+');
    let id = p.next().filter(|s| !s.is_empty())?;
    let light = theme::status_json()["list"].as_array().unwrap().iter().any(|s| s["id"] == id && s["light"] == true);
    let mut l = grid::Look { s: id.into(), light, ..Default::default() };
    for x in p {
        match x {
            "light" => l.light = true,
            "dark" => l.light = false,
            _ => l.tone = x.into(),
        }
    }
    Some(l)
}

/// Every style of the firmware.
fn styles() -> Vec<String> {
    theme::status_json()["list"].as_array().unwrap().iter().map(|s| s["id"].as_str().unwrap().to_string()).collect()
}

/// Errors of the firmware code stop the run: a scene it does not accept would draw something else.
struct Log;
impl log::Log for Log {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }
    fn log(&self, r: &log::Record) {
        if r.level() == log::Level::Error {
            eprintln!("{}", r.args());
            std::process::exit(2);
        }
    }
    fn flush(&self) {}
}

fn main() {
    log::set_logger(&Log).unwrap();
    log::set_max_level(log::LevelFilter::Error);
    let args: Vec<String> = std::env::args().skip(1).collect();
    let all: Value = serde_json::from_str(include_str!("../scenes.json")).unwrap();
    match args.first().map(String::as_str) {
        Some("draw") => {
            let out = std::path::PathBuf::from(&args[1]);
            let asked = args[2..].iter().find_map(|a| a.strip_prefix("looks="));
            let asked = asked.map(|a| if a == "all" { styles() } else { a.split(',').map(str::to_string).collect() });
            // another time of the day, "00:00"
            let now = args[2..].iter().find_map(|a| a.strip_prefix("now=")).and_then(|a| a.split_once(':'));
            let now = now.map(|(h, m)| (h.parse::<i64>().unwrap() * 60 + m.parse::<i64>().unwrap()) * 60);
            let only: Vec<&String> = args[2..].iter().filter(|a| !a.contains('=')).collect();
            std::fs::create_dir_all(&out).unwrap();
            for (name, s) in all.as_object().unwrap() {
                if !only.is_empty() && !only.contains(&name) {
                    continue;
                }
                set_up(&all, name);
                if let (Some(s), Some(t)) = (now, STATE.lock().unwrap().now.as_mut()) {
                    *t += s - t.rem_euclid(86400);
                }
                let own = s["looks"].as_array().map_or(vec!["A2".into()], |l| l.iter().map(|l| l.as_str().unwrap().to_string()).collect());
                for l in asked.as_ref().unwrap_or(&own).iter().map(String::as_str) {
                    let px = theme::with_look(look(l).as_ref(), || draw_scene(s));
                    let l = if l.is_empty() { "none" } else { l };
                    save(&out.join(format!("{name}-{l}.png")), &px, W, H);
                }
            }
        }
        Some("check") => {
            let (bad, n) = theme::contrast_faults();
            println!("{n} text / background pairs, {} below {}", bad.len(), theme::MIN_CONTRAST);
            bad.iter().for_each(|b| println!("  {b}"));
            let letters = check_letters(&all);
            let taps = check_taps(&all) & check_price_pages(&all);
            if !bad.is_empty() || !letters || !taps {
                std::process::exit(1);
            }
        }
        // how wide the time gets in every style: the widest minute of the day
        Some("clock") => {
            for name in styles() {
                theme::with_look(look(&name).as_ref(), || {
                    let th = theme::current().unwrap();
                    for f in [theme::F::Huge, theme::F::Clock] {
                        let f = th.font(f);
                        let time = |m: i32| format!("{:02}:{:02}", m / 60, m % 60);
                        let (w, m) = (0..1440).map(|m| (f.text_width(&time(m)), m)).max().unwrap();
                        print!("{name} {}: {w}   ", time(m));
                    }
                    println!("inset {} seconds {}", th.style.draw.inset, 2 * (0..10).map(|d| th.font(theme::F::Label).text_width(&d.to_string())).max().unwrap());
                });
            }
        }
        // the market data: parsing, when it is asked for, sources that fail
        Some("market") => market_test::start(args.get(1).is_some_and(|a| a == "live")),
        // what the web page gets from GET /api/grid
        Some("json") => {
            set_up(&all, args.get(1).map_or("home", String::as_str));
            println!("{}", grid::status_json());
        }
        _ => eprintln!("draw <out dir> [scene…] | check | market [live] | json [scene]"),
    }
}

/// The price tiles open their pages; the tabs, the lines of the list and the close button work, in every look.
fn check_price_pages(all: &Value) -> bool {
    use detail::Page::{Coins, Metals, Rates, Shares};
    let mut ok = true;
    let middle = |r: (i32, i32, i32, i32)| (r.0 + r.2 / 2, r.1 + r.3 / 2);
    for name in [vec![String::new()], styles()].concat() {
        set_up(all, "mkE");
        theme::with_look(look(&name).as_ref(), || {
            let steps = [
                ((896, 120), Some((Shares, 0))),
                (middle(quotes::share_row(3)), Some((Shares, 3))),
                (middle(quotes::share_row(9)), Some((Shares, 3))), // no line there
                (middle(quotes::TABS[1]), Some((Rates, 3))),
                (middle(quotes::TABS[2]), Some((Metals, 3))),
                (middle(quotes::TABS[3]), Some((Coins, 3))),
                (middle(quotes::TABS[0]), Some((Shares, 0))),
                ((940, 20), None),
                ((896, 360), Some((Rates, -1))),
                ((940, 20), None),
            ];
            for (at, want) in steps {
                grid::tap(at.0, at.1);
                let got = detail::shown();
                // on the page of the rates nothing is chosen
                let same = got.map(|g| g.0) == want.map(|w| w.0) && (got.map(|g| g.0) != Some(Shares) || got == want);
                if !same {
                    println!("BAD  {name:?} {at:?}: {got:?}, not {want:?}");
                }
                ok &= same;
            }
        });
    }
    println!("taps on the prices: {}", if ok { "ok" } else { "wrong" });
    ok
}

/// Every scene in every style: no text in a font that lacks one of its letters.
fn check_letters(all: &Value) -> bool {
    let mut ok = true;
    for name in styles() {
        for (scene, v) in all.as_object().unwrap() {
            set_up(all, scene);
            font::MISSING.lock().unwrap().clear();
            theme::with_look(look(&name).as_ref(), || draw_scene(v));
            let missing = std::mem::take(&mut *font::MISSING.lock().unwrap());
            if !missing.is_empty() {
                ok = false;
                println!("BAD  {scene} {name:?}: no letters {missing:?}");
            }
        }
    }
    println!("letters of all scenes in all styles: {}", if ok { "ok" } else { "missing" });
    ok
}

/// Taps in the middle of what is drawn as a button do that button's work, in every look.
fn check_taps(all: &Value) -> bool {
    let mut ok = true;
    let names = [vec![String::new()], styles()].concat();
    for name in names.iter().map(String::as_str) {
        for (scene, v) in all.as_object().unwrap() {
            for t in v["taps"].as_array().into_iter().flatten() {
                set_up(all, scene);
                let at = &t["at"][if name.is_empty() { 0 } else { 1 }];
                let at = theme::with_look(look(name).as_ref(), || {
                    cambar::tick();
                    // button `shutter` of the tile in these cells: every style has it elsewhere
                    let at = match (theme::current(), at["cells"].as_array()) {
                        (Some(th), Some(c)) => {
                            let c: Vec<i32> = c.iter().map(|v| v.as_i64().unwrap() as i32).collect();
                            let (x, y, w, h) = grid::cards::shutter_btn(&th, (c[0], c[1], c[2], c[3]), at["shutter"].as_u64().unwrap() as usize);
                            [x + w / 2, y + h / 2]
                        }
                        _ => [at[0].as_i64().unwrap() as i32, at[1].as_i64().unwrap() as i32],
                    };
                    grid::tap(at[0], at[1]);
                    at
                });
                let sent = STATE.lock().unwrap().sent.join(" ");
                let good = sent == t["does"].as_str().unwrap();
                ok &= good;
                println!("{} {scene} {:?} {at:?}: {sent}", if good { "ok  " } else { "BAD " }, name);
            }
        }
    }
    ok
}
