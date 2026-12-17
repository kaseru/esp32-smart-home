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
const NAME: &str = "NVR Panel";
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
}

static STORE: Mutex<Option<Store>> = Mutex::new(None);
/// hk_init done (once per boot).
static INITED: AtomicBool = AtomicBool::new(false);
/// HAP server running.
static RUNNING: AtomicBool = AtomicBool::new(false);
static ERROR: Mutex<String> = Mutex::new(String::new());
/// Bumped when the settings change, so the sync task rebuilds the accessories.
static GEN: AtomicU32 = AtomicU32::new(0);
/// Accessories in the bridge now: aid -> (widget id, type, name).
static LIVE: Mutex<BTreeMap<u32, (String, i32, String)>> = Mutex::new(BTreeMap::new());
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

/// Give an accessory id to every widget that has none, drop the ids of deleted widgets.
/// Saves when something changed. Must run on a task with its stack in internal RAM (NVS write):
/// called at boot and from the web server when the widget list is saved.
pub fn assign_aids(list: &[Widget]) {
    let mut g = STORE.lock().unwrap();
    let Some(s) = g.as_mut() else { return };
    let before = s.aid.clone();
    s.aid.retain(|id, _| list.iter().any(|w| &w.id == id));
    s.next = s.next.max(2).max(s.aid.values().copied().max().unwrap_or(1) + 1);
    for w in list {
        if !s.aid.contains_key(&w.id) {
            s.aid.insert(w.id.clone(), s.next);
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
        _ => "?",
    }
}

/// Accessory names: at most 64 bytes, no control characters.
fn acc_name(w: &Widget) -> String {
    let n: String = w.name.chars().filter(|c| !c.is_control()).collect();
    let n = n.trim();
    if n.is_empty() { format!("Widget {}", w.id) } else { n.chars().take(40).collect() }
}

/// Accessories wanted now: aid -> (widget id, type, name).
fn wanted() -> BTreeMap<u32, (String, i32, String)> {
    let s = store();
    widgets::get()
        .iter()
        .filter_map(|w| Some((*s.aid.get(&w.id)?, (w.id.clone(), acc_type(w)?, acc_name(w)))))
        .collect()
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
        HK_SWITCH | HK_OUTLET | HK_CONTACT | HK_LEAK | HK_SMOKE | HK_MOTION | HK_OCCUPANCY => {
            if let Some(on) = widgets::is_on(w) {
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
            let (_, t, n) = live.remove(&aid).unwrap();
            log::info!("hk: aid {aid} removed ({} \"{n}\")", type_name(t));
        }
        for (aid, (id, t, n)) in &want {
            if live.contains_key(aid) {
                continue;
            }
            let Ok(c) = CString::new(n.as_str()) else { continue };
            let r = unsafe { hk_add(*aid, *t, c.as_ptr()) };
            if r == 0 {
                log::info!("hk: aid {aid} = {} \"{n}\" (widget {id})", type_name(*t));
                live.insert(*aid, (id.clone(), *t, n.clone()));
            } else {
                log::error!("hk: aid {aid} \"{n}\" not added ({r})");
            }
        }
    }
    let list = widgets::get();
    for (aid, (id, t, _)) in live.iter() {
        if let Some(w) = list.iter().find(|w| &w.id == id) {
            push(*aid, w, *t);
        }
    }
}

/// Write from Apple Home (runs on the HAP server task: only queue the command).
unsafe extern "C" fn on_write(aid: u32, value: i32) -> i32 {
    let Some(id) = LIVE.lock().ok().and_then(|l| l.get(&aid).map(|v| v.0.clone())) else { return -1 };
    let Some(i) = widgets::index_of(&id) else { return -1 };
    let Some(w) = widgets::get().get(i).cloned() else { return -1 };
    let res = match w.kind {
        Kind::Switch => widgets::run(i, if value != 0 { Act::On } else { Act::Off }),
        Kind::Shutter if w.is_zgw() && value > 0 && value < 100 => {
            if crate::zgw::send(&w.thing, json!({ "cmd": "position", "position": value })) {
                Ok(())
            } else {
                Err("Chưa kết nối gateway Zigbee")
            }
        }
        Kind::Shutter => widgets::run(i, if value > 0 { Act::Open } else { Act::Close }),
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
    loop {
        std::thread::sleep(Duration::from_millis(200));
        if !RUNNING.load(Ordering::Relaxed) {
            seen = (u32::MAX, u32::MAX, u32::MAX);
            continue;
        }
        let now = (GEN.load(Ordering::Relaxed), widgets::gen(), widgets::values_gen());
        let full = now.0 != seen.0 || now.1 != seen.1;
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
    crate::spawn_psram(c"hk", 6144, 4, Some(0), task);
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
    let mut j = status_json();
    j["code"] = json!(s.code);
    j["uri"] = json!(setup_uri(&s));
    j["port"] = json!(PORT);
    j["accessories"] = Value::Array(acc);
    j
}
