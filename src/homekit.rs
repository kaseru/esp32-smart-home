//! Apple Home bridge (plans/HOMEKIT_PLAN.md): the panel is a HomeKit bridge (HAP over IP, Espressif
//! esp-homekit-sdk through the thin C wrapper in components/hk_shim). Widgets show up as bridged
//! accessories: switch / outlet, temperature / humidity sensor, contact / leak / smoke / motion /
//! occupancy sensor, window covering (shutters: open / close only).
//!
//! Settings in NVS `app`/`hk` (on, setup code, setup id, the accessory id of every widget). The
//! pairings themselves are kept by the SDK in its own NVS namespaces. Off = nothing of HomeKit
//! runs. Accessory ids (AID) are given per widget id once and kept, so reordering or editing a
//! widget never makes Apple Home see a new accessory (rooms, names and automations stay).

use std::collections::BTreeMap;
use std::ffi::CString;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use esp_idf_svc::sys::hk::*;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::config;
use crate::widgets::{self, Act, Kind, Widget};

const NVS_KEY: &str = "hk";
/// Bridge name in Apple Home and on mDNS.
const NAME: &str = "Domus";
/// HAP server port (CONFIG_HAP_HTTP_SERVER_PORT in sdkconfig.defaults).
pub const PORT: u16 = 51827;
/// A Zigbee cover still counts as moving towards the position asked from Apple Home this long.
const MOVE_MS: u64 = 60_000;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Store {
    #[serde(default)]
    on: bool,
    /// Setup code "123-45-678".
    #[serde(default)]
    code: String,
    /// Setup id, 4 chars [0-9A-Z] (in the QR code).
    #[serde(default)]
    sid: String,
    /// Widget id -> accessory id (>= 2; 1 is the bridge).
    #[serde(default)]
    aid: BTreeMap<String, u32>,
    /// Next accessory id to give.
    #[serde(default)]
    next: u32,
    /// Zigbee gateway things shown in Apple Home without being a widget (ids `<ieee>-<ep>`).
    #[serde(default)]
    zgw: Vec<String>,
}

static STORE: Mutex<Option<Store>> = Mutex::new(None);
/// hk_init done (once per boot).
static INITED: AtomicBool = AtomicBool::new(false);
/// HAP server running.
static RUNNING: AtomicBool = AtomicBool::new(false);
static ERROR: Mutex<String> = Mutex::new(String::new());
/// Bumped when the settings change, so the sync task rebuilds the accessories.
static GEN: AtomicU32 = AtomicU32::new(0);
/// One accessory of the bridge.
#[derive(Clone, Debug, PartialEq)]
struct Acc {
    /// Widget id, or `z:<thing id>` (`z:<thing id>:h` = humidity of a climate thing).
    id: String,
    t: i32,
    name: String,
    /// Buttons of a wireless switch (HK_BUTTON).
    n: i32,
}

/// Accessories in the bridge now, by aid.
static LIVE: Mutex<BTreeMap<u32, Acc>> = Mutex::new(BTreeMap::new());
/// Zigbee covers: aid -> (target asked from Apple Home, when).
static MOVING: Mutex<BTreeMap<u32, (u8, Instant)>> = Mutex::new(BTreeMap::new());

fn store() -> Store {
    STORE.lock().unwrap().clone().unwrap_or_default()
}

fn save(s: &Store) -> bool {
    match serde_json::to_string(s) {
        Ok(j) if config::save_str(NVS_KEY, &j) => true,
        _ => {
            log::error!("hk: settings not saved");
            false
        }
    }
}

fn rand() -> u32 {
    unsafe { esp_idf_svc::sys::esp_random() }
}

/// 8 random digits as "123-45-678", avoiding the codes HomeKit refuses.
fn new_code() -> String {
    loop {
        let n = rand() % 100_000_000;
        let d = format!("{n:08}");
        let same = d.chars().all(|c| c == d.chars().next().unwrap());
        if same || d == "12345678" || d == "87654321" {
            continue;
        }
        return format!("{}-{}-{}", &d[..3], &d[3..5], &d[5..]);
    }
}

fn new_sid() -> String {
    const A: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    (0..4).map(|_| A[(rand() % 36) as usize] as char).collect()
}

/// Give an accessory id to every widget and chosen gateway thing that has none, drop the ids of
/// deleted ones. Saves when something changed. Must run on a task with its stack in internal RAM
/// (NVS write): called at boot and from the web server when widgets / the choice are saved.
pub fn assign_aids(list: &[Widget]) {
    let mut g = STORE.lock().unwrap();
    let Some(s) = g.as_mut() else { return };
    let before = s.aid.clone();
    // gateway things: one id for the thing, one more for the humidity of a climate sensor
    let mut ids: Vec<String> = list.iter().map(|w| w.id.clone()).collect();
    for t in &s.zgw {
        ids.push(format!("z:{t}"));
        ids.push(format!("z:{t}:h"));
    }
    s.aid.retain(|id, _| ids.contains(id));
    s.next = s.next.max(2).max(s.aid.values().copied().max().unwrap_or(1) + 1);
    for id in ids {
        if !s.aid.contains_key(&id) {
            s.aid.insert(id, s.next);
            s.next += 1;
        }
    }
    if s.aid != before {
        let s = s.clone();
        drop(g);
        save(&s);
    }
}

pub fn load() {
    let mut s = config::load_str(NVS_KEY)
        .and_then(|j| serde_json::from_str::<Store>(&j).ok())
        .unwrap_or_default();
    let mut dirty = false;
    if s.code.len() != 10 {
        s.code = new_code();
        dirty = true;
    }
    if s.sid.len() != 4 {
        s.sid = new_sid();
        dirty = true;
    }
    log::info!("hk: {}", if s.on { "on" } else { "off" });
    *STORE.lock().unwrap() = Some(s.clone());
    if dirty {
        save(&s);
    }
    assign_aids(&widgets::get());
}

// ---------------------------------------------------------------- widget -> accessory

/// Accessory type of a widget, None = not shown in Apple Home.
fn acc_type(w: &Widget) -> Option<i32> {
    let t = match (w.kind, w.hk.as_str()) {
        (_, "off") => return None,
        (Kind::Switch, "outlet") => HK_OUTLET,
        (Kind::Switch, _) => HK_SWITCH,
        (Kind::Shutter, _) => HK_COVER,
        (Kind::Contact, "leak") => HK_LEAK,
        (Kind::Contact, "smoke") => HK_SMOKE,
        (Kind::Contact, "motion") => HK_MOTION,
        (Kind::Contact, "occupancy") => HK_OCCUPANCY,
        (Kind::Contact, _) => HK_CONTACT,
        (Kind::Sensor, "temp") => HK_TEMP,
        (Kind::Sensor, "humid") => HK_HUMID,
        (Kind::Sensor, _) => {
            // shown by default only when it is clearly a temperature / humidity
            let f = if w.is_zgw() { w.field.as_str() } else { "" };
            let u = widgets::unit(w).trim();
            if f == "temperature" || u == "°C" || u == "C" {
                HK_TEMP
            } else if f == "humidity" {
                HK_HUMID
            } else {
                return None;
            }
        }
    };
    Some(t as i32)
}

fn type_name(t: i32) -> &'static str {
    match t as u32 {
        HK_SWITCH => "switch",
        HK_OUTLET => "outlet",
        HK_TEMP => "temp",
        HK_HUMID => "humid",
        HK_CONTACT => "contact",
        HK_LEAK => "leak",
        HK_SMOKE => "smoke",
        HK_MOTION => "motion",
        HK_OCCUPANCY => "occupancy",
        HK_COVER => "cover",
        HK_BUTTON => "button",
        _ => "?",
    }
}

/// Accessory names: at most 64 bytes, no control characters.
fn acc_name(w: &Widget) -> String {
    let n: String = w.name.chars().filter(|c| !c.is_control()).collect();
    let n = n.trim();
    if n.is_empty() { format!("Widget {}", w.id) } else { n.chars().take(40).collect() }
}

/// Thing kinds of the gateway that can be shown in Apple Home on their own.
const ZGW_KINDS: &[&str] = &["switch", "cover", "climate", "contact", "water", "smoke", "gas", "co", "motion", "button"];

/// Buttons of a wireless switch: Tuya TS0041..TS0044 = 1..4, others 1 (standard on / off remotes).
fn buttons(t: &Value) -> i32 {
    let m = t["model"].as_str().unwrap_or("");
    match m.strip_prefix("TS004").and_then(|r| r.chars().next()).and_then(|c| c.to_digit(10)) {
        Some(n @ 1..=6) => n as i32,
        _ => 1,
    }
}

/// Gateway thing seen as a widget (not in the widget list), so values and commands go through
/// the same code. None for kinds without a widget equivalent (buttons) or unknown kinds.
fn thing_widgets(t: &Value) -> Vec<Widget> {
    let id = t["id"].as_str().unwrap_or("");
    let name = t["name"].as_str().unwrap_or(id);
    let model = t["model"].as_str().unwrap_or("");
    let mk = |suffix: &str, nm: String, kind: &str, field: &str, hk: &str| {
        serde_json::from_value::<Widget>(json!({
            "id": format!("z:{id}{suffix}"), "name": nm, "kind": kind, "src": "zgw", "thing": id, "field": field, "hk": hk,
        }))
        .ok()
    };
    let lname = name.to_lowercase();
    let plug = model.starts_with("TS011F") || lname.contains("ổ cắm") || lname.contains("plug");
    match t["kind"].as_str().unwrap_or("") {
        "switch" => mk("", name.into(), "switch", "", if plug { "outlet" } else { "" }).into_iter().collect(),
        "cover" => mk("", name.into(), "shutter", "", "").into_iter().collect(),
        "climate" => [
            mk("", name.into(), "sensor", "temperature", "temp"),
            mk(":h", format!("{name} (độ ẩm)"), "sensor", "humidity", "humid"),
        ]
        .into_iter()
        .flatten()
        .collect(),
        "contact" => mk("", name.into(), "contact", "active", "").into_iter().collect(),
        "water" => mk("", name.into(), "contact", "active", "leak").into_iter().collect(),
        "smoke" | "gas" | "co" => mk("", name.into(), "contact", "active", "smoke").into_iter().collect(),
        "motion" => mk("", name.into(), "contact", "active", "motion").into_iter().collect(),
        _ => Vec::new(),
    }
}

/// Chosen gateway things that no widget uses already (a thing is shown once).
fn chosen_things(s: &Store, list: &[Widget]) -> Vec<Value> {
    s.zgw
        .iter()
        .filter(|id| !list.iter().any(|w| w.is_zgw() && &w.thing == *id))
        .filter_map(|id| crate::zgw::thing(id))
        .collect()
}

/// Widget (or gateway thing seen as one) behind accessory `id`.
fn lookup(id: &str) -> Option<Widget> {
    let list = widgets::get();
    if let Some(w) = list.iter().find(|w| w.id == id) {
        return Some(w.clone());
    }
    let t = crate::zgw::thing(id.strip_prefix("z:")?.trim_end_matches(":h"))?;
    thing_widgets(&t).into_iter().find(|w| w.id == id)
}

/// Accessories wanted now, by aid.
fn wanted() -> BTreeMap<u32, Acc> {
    let s = store();
    let list = widgets::get();
    let mut m: BTreeMap<u32, Acc> = list
        .iter()
        .filter_map(|w| Some((*s.aid.get(&w.id)?, Acc { id: w.id.clone(), t: acc_type(w)?, name: acc_name(w), n: 0 })))
        .collect();
    for t in chosen_things(&s, &list) {
        if t["kind"] == "button" {
            let id = format!("z:{}", t["id"].as_str().unwrap_or(""));
            if let Some(&aid) = s.aid.get(&id) {
                let name = t["name"].as_str().unwrap_or("Công tắc").chars().filter(|c| !c.is_control()).take(40).collect();
                m.insert(aid, Acc { id, t: HK_BUTTON as i32, name, n: buttons(&t) });
            }
            continue;
        }
        for w in thing_widgets(&t) {
            if let (Some(&aid), Some(ty)) = (s.aid.get(&w.id), acc_type(&w)) {
                m.insert(aid, Acc { id: w.id.clone(), t: ty, name: acc_name(&w), n: 0 });
            }
        }
    }
    m
}

/// Wireless button pressed (gateway event `button`, on the zgw task). Only queues an event.
pub fn button(thing: &str, button: i64, press: &str) {
    if !RUNNING.load(Ordering::Relaxed) {
        return;
    }
    let id = format!("z:{thing}");
    let Some(aid) = LIVE.lock().ok().and_then(|l| l.iter().find(|(_, a)| a.id == id).map(|(k, _)| *k)) else { return };
    let ev = match press {
        "single" | "on" | "toggle" | "press" => 0,
        "double" | "off" => 1,
        "hold" | "long" => 2,
        _ => return,
    };
    log::info!("hk: button {thing} {button} {press}");
    unsafe { hk_press(aid, button as i32, ev) };
}

/// Covers whose position is not known: Tuya shutters only tell the last command (open = 100,
/// close = 0, stop = where it was); Zigbee covers that never reported a position (TS130F before
/// its first full run) show the last position asked from Apple Home. Default: closed.
static GUESS_POS: Mutex<BTreeMap<u32, u8>> = Mutex::new(BTreeMap::new());

/// Push the state of one widget to its accessory.
fn push(aid: u32, w: &Widget, t: i32) {
    let up = widgets::link_up(w) && !widgets::zgw_offline(w);
    let mut online = false;
    match t as u32 {
        HK_SWITCH | HK_OUTLET => {
            if let Some(on) = widgets::is_on(w) {
                online = up;
                unsafe { hk_set(aid, if on { 1.0 } else { 0.0 }) };
            }
        }
        HK_CONTACT | HK_LEAK | HK_SMOKE | HK_MOTION | HK_OCCUPANCY => {
            // battery sensors (TS0203 door, TS0207 leak…) only report on a change: until the
            // first event the gateway has no state for them. Answering "no response" makes Apple
            // Home hide them, so a sensor the gateway knows counts as closed / dry until then.
            let known = if w.is_zgw() { crate::zgw::connected() && crate::zgw::thing(&w.thing).is_some() } else { false };
            if let Some(on) = widgets::is_on(w).or(known.then_some(false)) {
                online = up;
                unsafe { hk_set(aid, if on { 1.0 } else { 0.0 }) };
            }
        }
        HK_TEMP | HK_HUMID => {
            if let Some(n) = widgets::number(w) {
                online = up;
                unsafe { hk_set(aid, n as f32) };
            }
        }
        HK_COVER if w.is_zgw() => {
            if let Some(p) = widgets::raw(w).and_then(|v| v.as_f64()) {
                online = up;
                let p = p.round().clamp(0.0, 100.0) as u8;
                let mut mv = MOVING.lock().unwrap();
                let target = match mv.get(&aid) {
                    Some(&(t, at)) if t != p && at.elapsed().as_millis() < MOVE_MS as u128 => t,
                    _ => {
                        mv.remove(&aid);
                        p
                    }
                };
                let state = if target > p { 1 } else if target < p { 0 } else { 2 };
                unsafe { hk_set_cover(aid, p as i32, target as i32, state) };
            } else if crate::zgw::thing(&w.thing).is_some() {
                // the cover is there but has no position yet: still controllable (open / close)
                online = up;
                let p = GUESS_POS.lock().unwrap().get(&aid).copied().unwrap_or(0) as i32;
                unsafe { hk_set_cover(aid, p, p, 2) };
            }
        }
        HK_COVER => {
            if let Some(v) = widgets::raw(w) {
                online = up;
                let mut pos = GUESS_POS.lock().unwrap();
                let p = match v.as_str() {
                    Some(s) if s == w.open => 100,
                    Some(s) if s == w.close => 0,
                    _ => pos.get(&aid).copied().unwrap_or(0),
                };
                pos.insert(aid, p);
                unsafe { hk_set_cover(aid, p as i32, p as i32, 2) };
            }
        }
        _ => {}
    }
    unsafe { hk_set_online(aid, online) };
}

/// Make the bridge match the widget list: remove / add accessories, then push every value.
fn sync(full: bool) {
    if !RUNNING.load(Ordering::Relaxed) {
        return;
    }
    let want = wanted();
    let mut live = LIVE.lock().unwrap();
    if full {
        let gone: Vec<u32> = live.iter().filter(|(a, v)| want.get(a) != Some(v)).map(|(a, _)| *a).collect();
        for aid in gone {
            unsafe { hk_remove(aid) };
            let a = live.remove(&aid).unwrap();
            log::info!("hk: aid {aid} removed ({} \"{}\")", type_name(a.t), a.name);
        }
        for (aid, a) in &want {
            if live.contains_key(aid) {
                continue;
            }
            let Ok(c) = CString::new(a.name.as_str()) else { continue };
            let r = unsafe {
                if a.t == HK_BUTTON as i32 { hk_add_buttons(*aid, c.as_ptr(), a.n) } else { hk_add(*aid, a.t, c.as_ptr()) }
            };
            if r == 0 {
                log::info!("hk: aid {aid} = {} \"{}\" ({})", type_name(a.t), a.name, a.id);
                live.insert(*aid, a.clone());
            } else {
                log::error!("hk: aid {aid} \"{}\" not added ({r})", a.name);
            }
        }
    }
    for (aid, a) in live.iter() {
        if a.t != HK_BUTTON as i32 {
            if let Some(w) = lookup(&a.id) {
                push(*aid, &w, a.t);
            }
        }
    }
}

/// Write from Apple Home (runs on the HAP server task: only queue the command).
unsafe extern "C" fn on_write(aid: u32, value: i32) -> i32 {
    let Some(id) = LIVE.lock().ok().and_then(|l| l.get(&aid).map(|a| a.id.clone())) else { return -1 };
    let Some(w) = lookup(&id) else { return -1 };
    let res = match w.kind {
        Kind::Switch => widgets::run_on(&w, if value != 0 { Act::On } else { Act::Off }),
        Kind::Shutter if w.is_zgw() && value > 0 && value < 100 => {
            if crate::zgw::send(&w.thing, json!({ "cmd": "position", "position": value })) {
                Ok(())
            } else {
                Err("Chưa kết nối gateway Zigbee")
            }
        }
        Kind::Shutter => widgets::run_on(&w, if value > 0 { Act::Open } else { Act::Close }),
        _ => Err("Không điều khiển được"),
    };
    match res {
        Ok(()) => {
            log::info!("hk: \"{}\" <- {value}", w.name);
            if w.kind == Kind::Shutter && w.is_zgw() {
                MOVING.lock().unwrap().insert(aid, (value.clamp(0, 100) as u8, Instant::now()));
            }
            if w.kind == Kind::Shutter {
                let p = if w.is_zgw() { value.clamp(0, 100) as u8 } else if value > 0 { 100 } else { 0 };
                GUESS_POS.lock().unwrap().insert(aid, p);
            }
            0
        }
        Err(e) => {
            log::warn!("hk: \"{}\" <- {value}: {e}", w.name);
            -1
        }
    }
}

// ---------------------------------------------------------------- start / stop

fn set_error(e: String) {
    if !e.is_empty() {
        log::error!("hk: {e}");
    }
    *ERROR.lock().unwrap() = e;
}

/// Start the HAP server (first time: create the bridge). Ok = running. Writes NVS (pairing keys,
/// configuration number): only from a task with its stack in internal RAM (main, web server).
fn run() -> Result<(), String> {
    if RUNNING.load(Ordering::Relaxed) {
        return Ok(());
    }
    let s = store();
    if !INITED.load(Ordering::Relaxed) {
        let mut mac = [0u8; 6];
        unsafe { esp_idf_svc::sys::esp_efuse_mac_get_default(mac.as_mut_ptr()) };
        let serial = CString::new(format!("{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}", mac[0], mac[1], mac[2], mac[3], mac[4], mac[5])).unwrap();
        let name = CString::new(NAME).unwrap();
        let fw = CString::new(env!("CARGO_PKG_VERSION")).unwrap();
        let code = CString::new(s.code.as_str()).map_err(|e| e.to_string())?;
        let sid = CString::new(s.sid.as_str()).map_err(|e| e.to_string())?;
        let r = unsafe { hk_init(name.as_ptr(), serial.as_ptr(), fw.as_ptr(), code.as_ptr(), sid.as_ptr(), Some(on_write)) };
        if r != 0 {
            return Err(format!("Không khởi tạo được HomeKit ({r})"));
        }
        INITED.store(true, Ordering::Relaxed);
    }
    // the SDK refuses to start without a bridged accessory list built: add them first
    RUNNING.store(true, Ordering::Relaxed);
    sync(true);
    let r = unsafe { hk_start() };
    if r != 0 {
        RUNNING.store(false, Ordering::Relaxed);
        return Err(format!("Không chạy được máy chủ HomeKit ({r}), thử khởi động lại panel"));
    }
    // the accessory list may differ from the one controllers saw last (widgets edited while
    // Apple Home was off, new firmware): make them fetch it again
    unsafe { hk_bump() };
    log::warn!("hk: running on port {PORT}, {} accessories, {} paired", LIVE.lock().unwrap().len(), unsafe { hk_paired() });
    Ok(())
}

fn stop() {
    if RUNNING.swap(false, Ordering::Relaxed) {
        // not under LIVE: hap_stop waits for the HAP server task, which may be in on_write
        unsafe { hk_stop() };
        log::warn!("hk: stopped");
    }
}

/// Background task: keep the accessories in step with the widgets and push their values (checked
/// 5 times a second, full pass every second). No NVS writes here (hk_add / hk_remove only queue
/// the configuration number update to the HomeKit task).
fn task() {
    let mut seen = (u32::MAX, u32::MAX, u32::MAX);
    let mut last_full = Instant::now() - Duration::from_secs(10);
    let mut last_rebuild = Instant::now();
    loop {
        std::thread::sleep(Duration::from_millis(200));
        if !RUNNING.load(Ordering::Relaxed) {
            seen = (u32::MAX, u32::MAX, u32::MAX);
            continue;
        }
        let now = (GEN.load(Ordering::Relaxed), widgets::gen(), widgets::values_gen());
        // also rebuild every 5 s: chosen gateway things come and go with the gateway's snapshot
        let full = now.0 != seen.0 || now.1 != seen.1 || last_rebuild.elapsed() >= Duration::from_secs(5);
        if full {
            last_rebuild = Instant::now();
        }
        if full || now != seen || last_full.elapsed() >= Duration::from_secs(1) {
            sync(full);
            seen = now;
            last_full = Instant::now();
        }
    }
}

/// At boot, on the main task (after the network and mDNS are up).
pub fn start() {
    if store().on {
        if let Err(e) = run() {
            set_error(e);
        }
    }
    // 16 KB: building the accessories of gateway things (serde Widget, SDK calls, logging) left
    // only ~500 B of 6 KB free, and the panel restarted in a loop on a stack overflow (v0.7.31)
    crate::spawn_psram(c"hk", 16 * 1024, 4, Some(0), task);
}

// ---------------------------------------------------------------- web page

/// Turn the bridge on / off now (web server task). Err = saved, but the server did not start.
pub fn set_on(on: bool) -> Result<(), String> {
    let mut s = store();
    s.on = on;
    if !save(&s) {
        return Err("Lỗi lưu NVS".into());
    }
    *STORE.lock().unwrap() = Some(s);
    GEN.fetch_add(1, Ordering::Relaxed);
    set_error(String::new());
    if !on {
        stop();
        return Ok(());
    }
    run().inspect_err(|e| set_error(e.clone()))
}

/// Gateway things to show in Apple Home on their own (web server task: saves NVS).
pub fn set_zgw(ids: Vec<String>) -> Result<(), String> {
    let mut s = store();
    s.zgw = ids.into_iter().filter(|i| !i.is_empty() && i.len() <= 23).take(24).collect();
    s.zgw.sort_unstable();
    s.zgw.dedup();
    if !save(&s) {
        return Err("Lỗi lưu NVS".into());
    }
    *STORE.lock().unwrap() = Some(s);
    assign_aids(&widgets::get());
    GEN.fetch_add(1, Ordering::Relaxed);
    Ok(())
}

/// Forget every pairing and make a new setup code; the HomeKit core then restarts the panel.
/// Only while the bridge runs (the SDK does it on its own task).
pub fn reset() -> Result<bool, String> {
    if !RUNNING.load(Ordering::Relaxed) {
        return Err("Bật Apple Home trước rồi mới xoá ghép đôi".into());
    }
    let mut s = store();
    s.code = new_code();
    s.sid = new_sid();
    if !save(&s) {
        return Err("Lỗi lưu NVS".into());
    }
    *STORE.lock().unwrap() = Some(s);
    log::warn!("hk: pairings reset, restarting");
    unsafe { hk_reset_pairings() };
    Ok(true)
}

fn setup_uri(s: &Store) -> String {
    let (Ok(c), Ok(i)) = (CString::new(s.code.as_str()), CString::new(s.sid.as_str())) else { return String::new() };
    unsafe {
        let p = hk_setup_uri(c.as_ptr(), i.as_ptr());
        if p.is_null() { String::new() } else { std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned() }
    }
}

/// Short status for /api/status.
pub fn status_json() -> Value {
    let running = RUNNING.load(Ordering::Relaxed);
    json!({
        "on": store().on,
        "running": running,
        "paired": if INITED.load(Ordering::Relaxed) { unsafe { hk_paired() } } else { -1 },
        "conns": if running { unsafe { hk_conns() } } else { 0 },
        "error": ERROR.lock().unwrap().clone(),
    })
}

/// Everything the Apple Home card shows.
pub fn page_json() -> Value {
    let s = store();
    let list = widgets::get();
    let acc: Vec<Value> = list
        .iter()
        .map(|w| {
            json!({ "id": w.id, "name": w.name, "aid": s.aid.get(&w.id), "type": acc_type(w).map(type_name) })
        })
        .collect();
    // gateway things no widget uses: can be shown on their own
    let mut acc = acc;
    let things: Vec<Value> = crate::zgw::things()
        .into_iter()
        .filter(|t| ZGW_KINDS.contains(&t["kind"].as_str().unwrap_or("")))
        .filter(|t| !list.iter().any(|w| w.is_zgw() && t["id"] == w.thing.as_str()))
        .map(|t| {
            let id = t["id"].as_str().unwrap_or("").to_string();
            let on = s.zgw.contains(&id);
            if on {
                let name = t["name"].as_str().unwrap_or("");
                if t["kind"] == "button" {
                    acc.push(json!({ "id": format!("z:{id}"), "name": name, "type": "button", "n": buttons(&t) }));
                } else {
                    for w in thing_widgets(&t) {
                        acc.push(json!({ "id": w.id, "name": w.name, "type": acc_type(&w).map(type_name) }));
                    }
                }
            }
            json!({ "id": id, "name": t["name"], "kind": t["kind"], "model": t["model"], "on": on })
        })
        .collect();
    let mut j = status_json();
    j["zgw"] = Value::Array(things);
    j["code"] = json!(s.code);
    j["uri"] = json!(setup_uri(&s));
    j["port"] = json!(PORT);
    j["accessories"] = Value::Array(acc);
    j
}
