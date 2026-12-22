//! HTTP server: config page, JSON API, door control and OTA upload.

use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use base64::Engine;
use esp_idf_svc::http::server::{Configuration, EspHttpConnection, EspHttpServer, Request};
use embedded_svc::http::Headers;
use esp_idf_svc::http::Method;
use esp_idf_svc::io::{Read, Write};
use esp_idf_svc::ota::EspOta;
use esp_idf_svc::sys::*;
use serde_json::json;

use crate::{battery, cam, config, homekit, net, notify, nvr, printer, rules, sysmon, sysui, tune, tuya, widgets, zgw};
use crate::syspaint::Phase;

/// Set by OTA / config handlers; the main loop shows a message and reboots.
pub static REBOOT_PENDING: AtomicBool = AtomicBool::new(false);
/// -1 idle, 0..100 while uploading.
pub static OTA_PROGRESS: AtomicI32 = AtomicI32::new(-1);

pub fn request_reboot() {
    REBOOT_PENDING.store(true, Ordering::Relaxed);
}
pub fn ota_progress() -> i32 {
    OTA_PROGRESS.load(Ordering::Relaxed)
}

const PAGE: &str = include_str!("web/index.html");
/// The page gzip-compressed at build time (build.rs), sent to every browser that accepts gzip.
const PAGE_GZ: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/index.html.gz"));
/// Changes with the page: a browser holding this copy gets 304 and nothing is sent again.
const PAGE_ETAG: &str = include_str!(concat!(env!("OUT_DIR"), "/index.etag"));
const FONTS: [(&str, &[u8]); 3] = [
    ("/f/400.woff2", include_bytes!("web/bvp-regular.woff2")),
    ("/f/500.woff2", include_bytes!("web/bvp-medium.woff2")),
    ("/f/600.woff2", include_bytes!("web/bvp-semibold.woff2")),
];
/// "Thêm vào màn hình chính": web app manifest + app icon (512 px PNG rendered from web/icon.svg,
/// full-bleed so it is also a maskable icon; iOS uses it as the apple-touch-icon).
const MANIFEST: &str = r##"{"id":"/","name":"Domus","short_name":"Domus","description":"Điều khiển nhà","start_url":"/","scope":"/","display":"standalone","background_color":"#FAFAF9","theme_color":"#FAFAF9","icons":[{"src":"/icon.png","sizes":"512x512","type":"image/png","purpose":"any"},{"src":"/icon.png","sizes":"512x512","type":"image/png","purpose":"maskable"}]}"##;
const ICON: &[u8] = include_bytes!("web/icon-512.png");

/// Settings saved through /api/config (or the serial console) take effect at once, no reboot: each
/// task that uses them is told to reconnect, and reads the new values from config::get() when it does.
/// `changed` = the keys whose value changed.
pub fn apply_live(changed: &[String]) {
    let any = |p: &str| changed.iter().any(|k| k.starts_with(p));
    if any("nvr_") {
        cam::restart();
    }
    if any("tuya_") {
        tuya::reconnect();
    }
    if any("zgw_") {
        zgw::reconnect();
    }
    if wifi_changed(changed) {
        crate::net::wifi_reconfigure();
    }
}

/// The home network itself changed (not the Wi-Fi tuning keys wifi_ps / wifi_txp / wifi_roam).
fn wifi_changed(changed: &[String]) -> bool {
    changed.iter().any(|k| k == "wifi_ssid" || k == "wifi_pass")
}

/// What the web page shows after saving `changed`.
fn live_msg(changed: &[String]) -> String {
    if !wifi_changed(changed) {
        return "Đã lưu, áp dụng ngay".into();
    }
    let ssid = config::get().wifi_ssid;
    if ssid.is_empty() {
        return "Đã lưu, đã bỏ Wi-Fi nhà và mở lại Wi-Fi cài đặt".into();
    }
    format!(
        "Đã lưu, đang nối Wi-Fi \"{ssid}\". Nối được thì Wi-Fi cài đặt tắt: điện thoại về lại Wi-Fi nhà rồi mở http://{}.local",
        crate::net::HOST
    )
}

/// Keys accepted by /api/tune.
const TUNE_KEYS: [&str; 25] = ["bl_auto", "bl_low", "bl_secs", "bl_cam", "bl_near", "cam_sens", "idle_min", "idle_bl", "night_from", "night_to", "lcd_rot", "show_bat", "heat_auto", "wifi_roam", "bl_level", "wifi_ps", "wifi_txp", "view_fps", "view_mode", "cpu_mhz", "show_cam", "sub_w", "sub_h", "sub_fps", "sub_kbps"];

type Req<'a, 'b> = Request<&'a mut EspHttpConnection<'b>>;
type HResult = anyhow::Result<()>;

// ---------------------------------------------------------------- auth
//
// Accounts are a table of users with a role (users.rs): admin = everything (on the LAN and
// through the Cloudflare Tunnel), user = the widgets only (user_allowed). No account yet -> the
// LAN page is open (the page warns) and the tunnel stays off. Browsers log in through POST
// /api/login and get a signed HttpOnly session cookie that survives a reboot, plus an optional
// remember token (session.rs); scripts can keep using Basic auth (tools/ota.sh).

use crate::users::{Role, User};

/// Wrong passwords in a row before logins are refused for LOCK_FOR (plans/CLOUDFLARE_TUNNEL_PLAN.md
/// stage 4). One counter for the LAN and one for the tunnel (behind it every visitor has the same
/// address), so guessing from the Internet can't lock the family out at home.
const MAX_FAILS: u8 = 5;
const LOCK_FOR: Duration = Duration::from_secs(5 * 60);
/// [LAN, tunnel]: (wrong passwords in a row, locked until)
static FAILS: Mutex<[(u8, Option<Instant>); 2]> = Mutex::new([(0, None); 2]);

enum Login {
    Ok(User),
    Bad,
    /// A user whose remote switch is off, through the tunnel (refused before the password is
    /// checked, so it tells nothing about the password).
    LocalOnly,
    /// Seconds left of the lock.
    Locked(u64),
}

/// Checks a user name / password (/api/login and Basic auth). While locked, even the right
/// password is refused, so guessing gains nothing.
fn check_login(user: &str, pass: &str, remote: bool) -> Login {
    {
        let mut all = FAILS.lock().unwrap_or_else(|e| e.into_inner());
        let f = &mut all[remote as usize];
        if let Some(until) = f.1 {
            let now = Instant::now();
            if now < until {
                return Login::Locked((until - now).as_secs() + 1);
            }
            *f = (0, None);
        }
    }
    if remote && crate::users::by_name(user).is_some_and(|u| !u.remote) {
        return Login::LocalOnly;
    }
    // the hash takes ~50 ms: not under the lock
    let found = crate::users::check(user, pass);
    let mut all = FAILS.lock().unwrap_or_else(|e| e.into_inner());
    let f = &mut all[remote as usize];
    if let Some(u) = found {
        f.0 = 0;
        return Login::Ok(u);
    }
    f.0 = f.0.saturating_add(1);
    if f.0 >= MAX_FAILS {
        f.1 = Some(Instant::now() + LOCK_FOR);
        let wh = if remote { "từ xa" } else { "trong mạng nhà" };
        log::warn!("đăng nhập {wh}: sai mật khẩu {MAX_FAILS} lần liên tiếp, khoá đăng nhập {} phút", LOCK_FOR.as_secs() / 60);
    }
    Login::Bad
}

fn session_cookie(req: &Req<'_, '_>) -> Option<String> {
    crate::session::from_header(req.header("Cookie")?)
}

/// Who sent the request.
struct Who {
    /// "" = nobody signed in (no account yet, LAN)
    id: String,
    name: String,
    role: Role,
}

/// By session cookie or Basic auth; None = not signed in. With no account yet everybody on the
/// LAN is admin, nobody through the tunnel.
fn who(req: &Req<'_, '_>) -> Option<Who> {
    if crate::users::is_empty() {
        return (!is_remote(req)).then(|| Who { id: String::new(), name: String::new(), role: Role::Admin });
    }
    let u = session_cookie(req).and_then(|sid| crate::session::cookie_user(&sid)).or_else(|| {
        req.header("Authorization")
            .and_then(|h| h.strip_prefix("Basic "))
            .and_then(|b| base64::engine::general_purpose::STANDARD.decode(b.trim()).ok())
            .and_then(|d| String::from_utf8(d).ok())
            .and_then(|s| s.split_once(':').and_then(|(u, p)| match check_login(u, p, is_remote(req)) {
                Login::Ok(u) => Some(u),
                _ => None,
            }))
    })?;
    // remote switch turned off: that user's sessions stop working through the tunnel at once
    if is_remote(req) && !u.remote {
        return None;
    }
    Some(Who { id: u.id, name: u.name, role: u.role })
}

/// Request came in through the Cloudflare Tunnel. The tunnel adds this header itself and passes
/// only a fixed list of the visitor's headers, so it can't be faked from outside.
fn is_remote(req: &Req<'_, '_>) -> bool {
    req.header(REMOTE_HEADER).is_some()
}
const REMOTE_HEADER: &str = "X-Domus-Remote";

/// NVS strings carried by /api/backup and /api/restore next to "cfg". Not the board's own: "hw",
/// "touch_cal", and "hk" (Apple Home pairings live in the HAP namespace, a new board pairs again).
const BACKUP_KEYS: &[&str] = &["tunnel", "users", "sess_key", "widgets", "rules", "notify", "printer", "grid", "grid_A", "grid_B", "grid_C", "grid_D", "grid_E", "grid_F"];
/// Config keys a restore leaves alone: this board's Wi-Fi and hardware / power tuning.
const LOCAL_CFG: &[&str] = &[
    "wifi_ssid", "wifi_pass", "wifi_ps", "wifi_txp", "wifi_roam", "admin_user", "admin_pass", "bl_level", "bl_auto", "bl_low", "bl_secs", "bl_cam", "bl_near", "cam_sens", "view_fps",
    "heat_auto", "view_mode", "cpu_mhz", "show_bat", "lcd_rot",
];

/// What the "user" role may do: read the widgets and their state, and press them. No settings,
/// widget editing, rules, camera, printing, diagnostics, OTA or reboot.
fn user_allowed(method: Method, path: &str) -> bool {
    match path {
        "/api/status" | "/api/widgets" => method == Method::Get,
        "/api/widget" | "/api/door" => method == Method::Post,
        _ => false,
    }
}

/// Passes the request through with its sender when signed in and allowed, otherwise answers 401
/// (JSON, no browser popup) or 403.
fn authorized_who<'a, 'b>(req: Req<'a, 'b>) -> anyhow::Result<Option<(Req<'a, 'b>, Who)>> {
    let Some(w) = who(&req) else {
        send(req, 401, "application/json", br#"{"error":"login"}"#)?;
        return Ok(None);
    };
    if w.role == Role::User {
        let path = req.uri().split('?').next().unwrap_or("");
        if !user_allowed(req.method(), path) {
            send(req, 403, "text/plain; charset=utf-8", "Tài khoản này chỉ dùng được widget.".as_bytes())?;
            return Ok(None);
        }
    }
    Ok(Some((req, w)))
}

fn authorized<'a, 'b>(req: Req<'a, 'b>) -> anyhow::Result<Option<Req<'a, 'b>>> {
    Ok(authorized_who(req)?.map(|(r, _)| r))
}

/// Admin only (account management): 403 for the rest.
fn admin_who<'a, 'b>(req: Req<'a, 'b>) -> anyhow::Result<Option<(Req<'a, 'b>, Who)>> {
    let Some((req, w)) = authorized_who(req)? else { return Ok(None) };
    if w.role != Role::Admin {
        send(req, 403, "text/plain; charset=utf-8", "Chỉ quản trị dùng được.".as_bytes())?;
        return Ok(None);
    }
    Ok(Some((req, w)))
}

fn send(req: Req<'_, '_>, status: u16, ctype: &str, body: &[u8]) -> HResult {
    req.into_response(status, None, &[("Content-Type", ctype)])?.write_all(body)?;
    Ok(())
}

fn read_body(req: &mut Req<'_, '_>, max: usize) -> anyhow::Result<Option<Vec<u8>>> {
    let len = req.content_len().unwrap_or(0) as usize;
    if len > max {
        return Ok(None);
    }
    let mut buf = vec![0u8; len];
    req.read_exact(&mut buf).map_err(|e| anyhow::anyhow!("{e:?}"))?;
    Ok(Some(buf))
}

fn status_json() -> String {
    let (st, msg, fps) = (cam::state(), cam::message(), cam::fps());
    let m = sysmon::get();
    let c = config::get();
    let b = battery::get();
    let (heat_auto, eff) = tune::in_force();
    let bat = b.present.then(|| json!({ "level": b.level, "mv": b.mv, "charging": b.charging }));
    json!({
        "version": env!("CARGO_PKG_VERSION"),
        // board in force and its screen size; touch: {"on", "cal", "calibrating", "last"}
        "board": crate::board::hw().board,
        "screen": [crate::board::w(), crate::board::h()],
        "touch": crate::touch::status_json(),
        "frame_ms": crate::lcd::frame_ms(),
        "ip": net::ip(),
        "rssi": net::rssi(),
        "uptime": unsafe { esp_timer_get_time() } / 1_000_000,
        "last_reset": crate::last_reset(),
        // remote access (Cloudflare Tunnel): {"built", "token", "status", "error", "hostnames"}
        "tunnel": crate::tunnel::status_json(),
        "stuck": crate::stuck(),
        "heap_int": unsafe { heap_caps_get_free_size(MALLOC_CAP_INTERNAL) },
        "heap_psram": unsafe { heap_caps_get_free_size(MALLOC_CAP_SPIRAM) },
        "cam_state": st as u8,
        "cam": msg,
        "cam_fps": fps,
        "cam_src": cam::source(),
        "cam_src_why": cam::source_why(),
        "cpu0": m.cpu[0],
        "cpu1": m.cpu[1],
        "temp": if m.temp_c.is_nan() { -1.0 } else { m.temp_c },
        "heap_int_min": m.ram_min,
        "heap_int_total": m.ram_total,
        "heap_psram_total": m.psram_total,
        "flash": sysmon::flash_json(),
        "bl_level": c.bl_level,
        // automatic brightness: at the low level right now?
        "scr_dim": tune::dimmed(),
        // on-board camera watching for motion (null = no camera)
        "eye": crate::presence::status_json(),
        "wifi_ps": c.wifi_ps,
        "wifi_ps_label": tune::wifi_ps_label(c.wifi_ps),
        "view_fps": c.view_fps,
        "cpu_mhz": c.cpu_mhz,
        "view_mode": c.view_mode,
        // heat governor: on?, level 0..3, and the values in force right now (<= the saved settings)
        "heat_auto": heat_auto,
        "heat_level": tune::level(),
        "eff": json!({ "bl_level": eff.bl, "view_fps": eff.view_fps, "cpu_mhz": eff.cpu_max, "cpu_auto": eff.cpu_auto,
                       "wifi_txp": eff.txp, "view_mode": eff.eco as u8 }),
        // seconds between key frames from the NVR (0 = unknown) = picture rate of the eco view mode
        "key_int": (cam::key_interval() * 10.0).round() / 10.0,
        "dec_us": cam::dec_us().0,
        "show_us": cam::dec_us().1,
        // how far the picture is behind the NVR
        "lag_ms": cam::lag_ms(),
        // SPI panels: pictures drawn per second and the share of the screen sent for each, %
        "drawn_fps": cam::drawn().0,
        "drawn_pct": cam::drawn().1,
        "draw_us": cam::draw_us(),
        "wifi_txp": c.wifi_txp,
        "show_cam": c.show_cam != 0,
        "show_bat": c.show_bat != 0,
        "lcd_rot": c.lcd_rot.min(3),
        // screen rest: resting now?, why it last woke up ("chạm", "nút", "thông báo"; "" = not yet)
        "scr_rest": tune::rest_state().0,
        "wake_why": tune::rest_state().1,
        "charging": m.charging,
        "heap_int_largest": m.ram_largest,
        // null when no battery is fitted; mv = -1 if the ADC calibration is unavailable
        "battery": bat,
        "tuya": tuya::connected(),
        "tuya_cfg": tuya::configured(),
        // Zigbee gateway: {"cfg", "up", "error", "things"}
        "zgw": zgw::status_json(),
        "ap": net::ap_active(),
        "ota": ota_progress(),
        "widgets": widgets::status_json(),
        // Telegram delivery problem ("" = fine / off)
        "notify_err": if notify::get().on { notify::last_error() } else { String::new() },
        // Apple Home bridge: {"on", "running", "paired" (-1 = not started this boot), "conns", "error"}
        "hk": homekit::status_json(),
    })
    .to_string()
}

/// /api/status for the "user" role: only what the widget page shows (no addresses, tunnel or
/// diagnostics).
fn user_status_json() -> String {
    let z = zgw::status_json();
    json!({
        "version": env!("CARGO_PKG_VERSION"),
        "widgets": widgets::status_json(),
        "zgw": { "cfg": z["cfg"], "up": z["up"] },
        "tuya": tuya::connected(),
        "tuya_cfg": tuya::configured(),
    })
    .to_string()
}

/// Value of `key` in the query string of `uri` (no percent-decoding: only used for numbers).
fn query_param<'a>(uri: &'a str, key: &str) -> Option<&'a str> {
    uri.split_once('?')?
        .1
        .split('&')
        .filter_map(|kv| kv.split_once('='))
        .find(|(k, _)| *k == key)
        .map(|(_, v)| v)
}

/// One snapshot at a time: the NVR is slow to encode them and each one holds a socket.
static SNAPSHOT_BUSY: AtomicBool = AtomicBool::new(false);

/// snapshot.cgi was refused and a frame grab worked instead: go straight to the grab until reboot.
static SNAPSHOT_CGI_REFUSED: AtomicBool = AtomicBool::new(false);

/// Channels whose snapshot failed because of the NVR (no answer, wrong codec...): (channel, when,
/// message). Opening the page would otherwise wait ~6 s again for every dead camera; the
/// "Tải lại ảnh" button (fresh=1) skips this.
static GRAB_FAILS: Mutex<Vec<(u8, Instant, String)>> = Mutex::new(Vec::new());
const GRAB_FAIL_KEEP: Duration = Duration::from_secs(600);

/// Errors that come from the NVR or the camera, so asking again soon gives the same answer.
fn lasting_grab_error(e: &str) -> bool {
    e.starts_with("Đầu thu không trả lời")
        || e.starts_with("Không mở được luồng phụ")
        || e.starts_with("Luồng phụ kênh")
        || e.contains("không nhận được khung hình chính")
}

fn snapshot(req: Req<'_, '_>, ch: u8, fresh: bool) -> HResult {
    {
        let mut f = GRAB_FAILS.lock().unwrap_or_else(|e| e.into_inner());
        f.retain(|(c, t, _)| *c != ch || (!fresh && t.elapsed() < GRAB_FAIL_KEEP));
        if let Some((_, _, e)) = f.iter().find(|(c, _, _)| *c == ch) {
            return send(req, 502, "text/plain; charset=utf-8", e.as_bytes());
        }
    }
    let mut cgi_err = None;
    if !SNAPSHOT_CGI_REFUSED.load(Ordering::Relaxed) {
        match nvr::snapshot(&config::get(), ch) {
            Ok(r) => return snapshot_stream(req, r, ch),
            Err(e) => {
                log::warn!("snapshot ch{ch}: {e}; grabbing a frame of the stream instead");
                cgi_err = Some(e);
            }
        }
    }
    // The NVR's own snapshot didn't work: take a key frame of the channel's sub-stream (RTSP).
    match cam::grab_bmp(ch) {
        Ok(bmp) => {
            if cgi_err.is_some() {
                SNAPSHOT_CGI_REFUSED.store(true, Ordering::Relaxed);
            }
            req.into_response(200, None, &[("Content-Type", "image/bmp"), ("Cache-Control", "no-store")])?.write_all(&bmp)?;
            Ok(())
        }
        Err(e) => {
            log::warn!("snapshot ch{ch}: grab: {e}");
            if lasting_grab_error(&e) {
                GRAB_FAILS.lock().unwrap_or_else(|e| e.into_inner()).push((ch, Instant::now(), e.clone()));
            }
            send(req, 502, "text/plain; charset=utf-8", e.as_bytes())
        }
    }
}

fn snapshot_stream(req: Req<'_, '_>, mut r: crate::http::Response, ch: u8) -> HResult {
    let ctype = r.header("Content-Type").unwrap_or("image/jpeg").to_string();
    let ctype = if ctype.starts_with("image/") { ctype } else { "image/jpeg".to_string() };
    let mut resp = req.into_response(200, None, &[("Content-Type", &ctype), ("Cache-Control", "no-store")])?;
    let mut buf = vec![0u8; 4096];
    loop {
        match std::io::Read::read(&mut r, &mut buf) {
            Ok(0) => break,
            Ok(n) => resp.write_all(&buf[..n])?,
            Err(e) => {
                log::warn!("snapshot ch{ch}: {e}");
                break;
            }
        }
    }
    Ok(())
}

/// Settings sent by the page for a test / chat search: the saved ones overridden by the body,
/// "on" ignored (a test works before notifications are switched on).
fn notify_body(j: &serde_json::Value) -> Result<notify::Settings, String> {
    let saved = notify::get();
    let mut j = j.clone();
    if !j.is_object() {
        j = json!({});
    }
    j["on"] = json!(false);
    if j.get("token").and_then(|v| v.as_str()).map_or(true, |t| t.trim().is_empty()) {
        j["token"] = json!("***");
    }
    if j.get("chats").is_none() {
        j["chats"] = serde_json::to_value(&saved.chats).unwrap_or_default();
    }
    let s = notify::Settings::parse(&j, &saved)?;
    if s.token.is_empty() {
        return Err("Chưa nhập token bot".into());
    }
    Ok(s)
}

fn ota(mut req: Req<'_, '_>) -> HResult {
    let total = req.content_len().unwrap_or(0) as usize;
    let mut ota = EspOta::new()?;
    // shown before the erase inside initiate_update, which takes ~10 s
    sysui::ota_bytes(0, total);
    OTA_PROGRESS.store(0, Ordering::Relaxed);
    sysui::ota_phase(Phase::Prepare);
    let mut upd = match ota.initiate_update() {
        Ok(u) => u,
        Err(e) => {
            OTA_PROGRESS.store(-1, Ordering::Relaxed);
            sysui::ota_phase(Phase::Failed);
            return send(req, 500, "text/plain", format!("ota begin failed: {e}").as_bytes());
        }
    };
    log::info!("OTA {total} bytes");
    sysui::ota_phase(Phase::Write);
    let mut buf = vec![0u8; 4096];
    let mut remaining = total;
    let mut err: Option<String> = None;
    let mut timeouts = 0;
    while remaining > 0 {
        let n = match req.read(&mut buf[..remaining.min(4096)]) {
            Ok(0) => {
                err = Some("connection closed".into());
                break;
            }
            Ok(n) => n,
            // HTTPD_SOCK_ERR_TIMEOUT (-3): the client is just slow (Wi-Fi power save) - keep waiting,
            // like the C firmware did, but give up after ~1 minute of silence.
            Err(e) if e.0.code() == -3 && timeouts < 12 => {
                timeouts += 1;
                continue;
            }
            Err(e) => {
                err = Some(format!("recv: {e:?}"));
                break;
            }
        };
        timeouts = 0;
        if let Err(e) = upd.write(&buf[..n]) {
            err = Some(format!("write: {e}"));
            break;
        }
        remaining -= n;
        sysui::ota_bytes(total - remaining, total);
        OTA_PROGRESS.store((100 * (total - remaining) / total.max(1)) as i32, Ordering::Relaxed);
    }
    let res = match err {
        None if total > 0 => {
            sysui::ota_phase(Phase::Check);
            upd.complete().map_err(|e| e.to_string())
        }
        None => {
            let _ = upd.abort();
            Err("empty body".into())
        }
        Some(e) => {
            let _ = upd.abort();
            Err(e)
        }
    };
    sysui::ota_phase(if res.is_ok() { Phase::Done } else { Phase::Failed });
    OTA_PROGRESS.store(-1, Ordering::Relaxed);
    match res {
        Ok(()) => {
            // restart even when the client is gone: the new firmware is in place
            let sent = send(req, 200, "text/plain", b"OTA OK, rebooting\n");
            request_reboot();
            sent
        }
        Err(e) => {
            log::error!("OTA failed: {e}");
            send(req, 500, "text/plain", e.as_bytes())
        }
    }
}

// Printing (printer.rs): POST /api/print/start?name=&type=&sides=&pages=&size= starts the print task, then
// POST /api/print/data?off=N with pieces of at most printer::CHUNK bytes, each read whole and handed to the
// print task; nothing here waits for the printer.
fn print_start(req: Req<'_, '_>) -> HResult {
    let uri = req.uri().to_string();
    let job = printer::Job {
        name: printer::pct_decode(query_param(&uri, "name").unwrap_or("")),
        mime: printer::pct_decode(query_param(&uri, "type").unwrap_or("")),
        sides: query_param(&uri, "sides").and_then(|v| v.parse().ok()).unwrap_or(1),
        pages: query_param(&uri, "pages").and_then(|v| v.parse().ok()).unwrap_or(0),
        size: query_param(&uri, "size").and_then(|v| v.parse().ok()).unwrap_or(0),
    };
    drop(uri);
    match printer::start(job) {
        Ok(()) => send(req, 200, "application/json", format!("{{\"chunk\":{}}}", printer::CHUNK).as_bytes()),
        Err((st, e)) => send(req, st, "text/plain; charset=utf-8", e.as_bytes()),
    }
}

fn print_data(mut req: Req<'_, '_>) -> HResult {
    let off: Option<usize> = query_param(req.uri(), "off").and_then(|v| v.parse().ok());
    let len = req.content_len().unwrap_or(0) as usize;
    let Some(off) = off.filter(|_| len > 0 && len <= printer::CHUNK) else {
        printer::cancel();
        return send(req, 400, "text/plain; charset=utf-8", "Phần gửi không hợp lệ".as_bytes());
    };
    // not taken now (the page asks /api/print/state first): answer before reading the piece
    if let Err((st, e)) = printer::next_off() {
        return send(req, st, "text/plain; charset=utf-8", e.as_bytes());
    }
    // the whole piece first (heap, PSRAM), so nothing waits in the Wi-Fi receive buffers meanwhile
    let mut piece = vec![0u8; len];
    let mut got = 0;
    let mut timeouts = 0;
    while got < len {
        match req.read(&mut piece[got..]) {
            Ok(0) => break,
            Ok(n) => {
                got += n;
                timeouts = 0;
            }
            // HTTPD_SOCK_ERR_TIMEOUT (-3): slow client, keep waiting up to ~1 minute (as for OTA)
            Err(e) if e.0.code() == -3 && timeouts < 12 => timeouts += 1,
            Err(_) => break,
        }
    }
    if got < len {
        printer::cancel();
        return send(req, 400, "text/plain; charset=utf-8", "Trình duyệt ngắt kết nối giữa chừng, máy in bỏ lệnh in này".as_bytes());
    }
    match printer::data(off, piece) {
        Ok(()) => send(req, 200, "application/json", printer::state_json().to_string().as_bytes()),
        Err((st, e)) => send(req, st, "text/plain; charset=utf-8", e.as_bytes()),
    }
}

pub fn start() -> anyhow::Result<EspHttpServer<'static>> {
    let mut s = EspHttpServer::new(&Configuration {
        stack_size: 8192, // measured peak ~3.5 KB (v0.7.0)
        // Stack in internal RAM on both chips: OTA and settings write flash, which turns the cache off, and a
        // PSRAM stack cannot survive that (OTA panicked with one, v0.7.58).
        max_uri_handlers: 68, // 64 used (v0.7.62: + backup, restore); over the limit start() fails and the panel stays offline
        ..Default::default()
    })?;

    // The page itself is public; it shows the login form until /api/session says ok.
    s.fn_handler("/", Method::Get, |req| -> HResult {
        let base = [("Content-Type", "text/html; charset=utf-8"), ("Cache-Control", "no-cache"), ("ETag", PAGE_ETAG), ("Vary", "Accept-Encoding")];
        if req.header("If-None-Match").is_some_and(|v| v.split(',').any(|t| t.trim() == PAGE_ETAG)) {
            req.into_response(304, None, &base)?;
            return Ok(());
        }
        if req.header("Accept-Encoding").is_some_and(|v| v.contains("gzip")) {
            let mut h = base.to_vec();
            h.push(("Content-Encoding", "gzip"));
            req.into_response(200, None, &h)?.write_all(PAGE_GZ)?;
        } else {
            req.into_response(200, None, &base)?.write_all(PAGE.as_bytes())?;
        }
        Ok(())
    })?;

    s.fn_handler("/api/status", Method::Get, |req| -> HResult {
        let Some((req, w)) = authorized_who(req)? else { return Ok(()) };
        if w.role == Role::User {
            return send(req, 200, "application/json", user_status_json().as_bytes());
        }
        send(req, 200, "application/json", status_json().as_bytes())
    })?;

    for (path, data) in FONTS {
        s.fn_handler(path, Method::Get, move |req| -> HResult {
            req.into_response(200, None, &[("Content-Type", "font/woff2"), ("Cache-Control", "public, max-age=31536000, immutable")])?
                .write_all(data)?;
            Ok(())
        })?;
    }

    // Public like the page: the browser fetches them before anybody signs in.
    s.fn_handler("/manifest.webmanifest", Method::Get, |req| -> HResult {
        req.into_response(200, None, &[("Content-Type", "application/manifest+json"), ("Cache-Control", "public, max-age=86400")])?
            .write_all(MANIFEST.as_bytes())?;
        Ok(())
    })?;
    s.fn_handler("/icon.png", Method::Get, |req| -> HResult {
        req.into_response(200, None, &[("Content-Type", "image/png"), ("Cache-Control", "public, max-age=604800")])?.write_all(ICON)?;
        Ok(())
    })?;

    // Diagnostics: the 2-hour history, log, screen frame counters; with ?tasks=1 also per-task CPU / stack
    // (measured only while asked for, so the list is empty for the first ~6 s: sysmon::tasks).
    s.fn_handler("/api/diag", Method::Get, |req| -> HResult {
        let Some(req) = authorized(req)? else { return Ok(()) };
        let tasks: Vec<_> = if query_param(req.uri(), "tasks") == Some("1") { sysmon::tasks() } else { Vec::new() }
            .iter()
            .map(|t| json!({ "name": t.name, "cpu": (t.cpu * 10.0).round() / 10.0, "prio": t.prio,
                             "stack_free": t.stack_free, "psram": t.stack_psram }))
            .collect();
        let hist: Vec<_> = sysmon::history()
            .iter()
            .map(|h| json!([h.t, if h.temp.is_nan() { -1.0 } else { (h.temp * 10.0).round() / 10.0 }, h.cpu[0], h.cpu[1], h.ram_min_kb, h.level]))
            .collect();
        let body = json!({ "tasks": tasks, "history": hist, "dsi": crate::dsi::stats(), "log": crate::weblog::lines() }).to_string();
        send(req, 200, "application/json", body.as_bytes())
    })?;

    // Debug log kept in flash across resets (flashlog.rs): read / wipe.
    s.fn_handler("/api/log", Method::Get, |req| -> HResult {
        let Some(req) = authorized(req)? else { return Ok(()) };
        let t = crate::flashlog::text();
        req.into_response(200, None, &[("Content-Type", "text/plain; charset=utf-8"), ("Cache-Control", "no-store")])?
            .write_all(t.as_bytes())?;
        Ok(())
    })?;

    s.fn_handler("/api/log/clear", Method::Post, |req| -> HResult {
        let Some(req) = authorized(req)? else { return Ok(()) };
        crate::flashlog::clear();
        log::warn!("flash log cleared");
        send(req, 200, "text/plain; charset=utf-8", "Đã xoá log".as_bytes())
    })?;

    // Who am I: {"required": sign-in needed?, "ok": signed in?, "role": "admin" | "user" | null,
    // "user": name, "open": no account yet (LAN page open to all), "remote": through the tunnel}.
    // The page shows only the widgets to "user".
    s.fn_handler("/api/session", Method::Get, |req| -> HResult {
        let (remote, open, w) = (is_remote(&req), crate::users::is_empty(), who(&req));
        let body = json!({ "required": remote || !open, "ok": w.is_some(), "role": w.as_ref().map(|w| w.role.name()),
                           "user": w.as_ref().map(|w| w.name.clone()), "open": open, "remote": remote });
        // Sliding expiry: the page asks this on every load, so a browser in use stays signed in.
        let renewed = session_cookie(&req).and_then(|sid| crate::session::renew(&sid)).map(|n| crate::session::set_cookie(&n));
        let mut h = vec![("Content-Type", "application/json"), ("Cache-Control", "no-store")];
        if let Some(c) = &renewed {
            h.push(("Set-Cookie", c));
        }
        req.into_response(200, None, &h)?.write_all(body.to_string().as_bytes())?;
        Ok(())
    })?;

    s.fn_handler("/api/login", Method::Post, |mut req| -> HResult {
        let Some(body) = read_body(&mut req, 512)? else {
            return send(req, 400, "text/plain", b"too large");
        };
        let j: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
        let user = j.get("user").and_then(|v| v.as_str()).unwrap_or("");
        let pass = j.get("pass").and_then(|v| v.as_str()).unwrap_or("");
        let remote = is_remote(&req);
        let u = match check_login(user.trim(), pass, remote) {
            Login::Ok(u) => u,
            Login::Bad => {
                std::thread::sleep(std::time::Duration::from_millis(800)); // slow down guessing
                return send(req, 401, "text/plain; charset=utf-8", "Sai tên đăng nhập hoặc mật khẩu".as_bytes());
            }
            Login::LocalOnly => {
                std::thread::sleep(std::time::Duration::from_millis(800));
                let msg = "Tài khoản này đã tắt truy cập từ xa, chỉ đăng nhập được trong mạng nhà.";
                return send(req, 403, "text/plain; charset=utf-8", msg.as_bytes());
            }
            Login::Locked(s) => {
                let msg = format!("Sai mật khẩu quá {MAX_FAILS} lần. Đăng nhập bị khoá, thử lại sau {} phút.", s.div_ceil(60));
                return send(req, 429, "text/plain; charset=utf-8", msg.as_bytes());
            }
        };
        // "remember": also a remember token for localStorage (session.rs)
        let remember = j.get("remember").and_then(|v| v.as_bool()).unwrap_or(false);
        let (cookie, token) = crate::session::sign_in(&u.id, remember);
        let cookie = crate::session::set_cookie(&cookie);
        req.into_response(200, None, &[("Content-Type", "application/json"), ("Set-Cookie", &cookie)])?
            .write_all(json!({ "remember": token, "role": u.role.name(), "user": u.name }).to_string().as_bytes())?;
        Ok(())
    })?;

    // Sign in with a remember token instead of the password: {"token"} -> new cookie +
    // {"remember": new token, "role", "user"}. Also used by a signed-in page to swap its token daily.
    s.fn_handler("/api/login/remember", Method::Post, |mut req| -> HResult {
        let Some(body) = read_body(&mut req, 512)? else {
            return send(req, 400, "text/plain", b"too large");
        };
        let j: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
        let token = j.get("token").and_then(|v| v.as_str()).unwrap_or("");
        let old = session_cookie(&req);
        let remote = is_remote(&req);
        let Some((u, cookie, token)) = crate::session::use_remember(token, old.as_deref(), |u| !remote || u.remote) else {
            std::thread::sleep(Duration::from_millis(300));
            return send(req, 401, "text/plain; charset=utf-8", "Phiên đăng nhập đã hết hạn, nhập lại mật khẩu.".as_bytes());
        };
        let cookie = crate::session::set_cookie(&cookie);
        req.into_response(200, None, &[("Content-Type", "application/json"), ("Set-Cookie", &cookie)])?
            .write_all(json!({ "remember": token, "role": u.role.name(), "user": u.name }).to_string().as_bytes())?;
        Ok(())
    })?;

    s.fn_handler("/api/logout", Method::Post, |req| -> HResult {
        if let Some(sid) = session_cookie(&req) {
            crate::session::sign_out(&sid);
        }
        req.into_response(200, None, &[("Set-Cookie", "sid=; Path=/; Max-Age=0")])?.write_all(b"{}")?;
        Ok(())
    })?;

    s.fn_handler("/api/config", Method::Get, |req| -> HResult {
        let Some(req) = authorized(req)? else { return Ok(()) };
        send(req, 200, "application/json", config::get().to_json(true).to_string().as_bytes())
    })?;

    s.fn_handler("/api/config", Method::Post, |req| -> HResult {
        let Some(mut req) = authorized(req)? else { return Ok(()) };
        let Some(body) = read_body(&mut req, 4096)? else {
            return send(req, 400, "text/plain", b"too large");
        };
        let Ok(mut j) = serde_json::from_slice::<serde_json::Value>(&body) else {
            return send(req, 400, "text/plain", b"bad json");
        };
        // accounts live in the user table now (/api/users)
        if let Some(o) = j.as_object_mut() {
            o.remove("admin_user");
            o.remove("admin_pass");
        }
        let before = config::get().to_json(false);
        let (n, ok) = config::apply_and_save(&j);
        let after = config::get().to_json(false);
        let changed: Vec<String> = after
            .as_object()
            .map(|a| a.iter().filter(|(k, v)| before.get(k.as_str()) != Some(*v)).map(|(k, _)| k.clone()).collect())
            .unwrap_or_default();
        log::info!("config: {n} keys applied, changed {changed:?}, saved={ok}");
        if !ok {
            return send(req, 500, "text/plain; charset=utf-8", "Lỗi lưu NVS".as_bytes());
        }
        // answer first: a Wi-Fi change may take the setup AP (and this browser) away shortly after
        let wifi = wifi_changed(&changed);
        let msg = live_msg(&changed);
        send(req, 200, "application/json", json!({ "reboot": false, "msg": msg }).to_string().as_bytes())?;
        if wifi {
            std::thread::sleep(Duration::from_millis(300)); // let the answer leave before the radio moves
        }
        apply_live(&changed);
        Ok(())
    })?;

    // Live tuning (backlight, Wi-Fi power save, view fps, sub-stream values): saved, no reboot.
    s.fn_handler("/api/tune", Method::Post, |req| -> HResult {
        let Some(mut req) = authorized(req)? else { return Ok(()) };
        let Some(body) = read_body(&mut req, 1024)? else {
            return send(req, 400, "text/plain", b"too large");
        };
        let Ok(serde_json::Value::Object(mut j)) = serde_json::from_slice::<serde_json::Value>(&body) else {
            return send(req, 400, "text/plain", b"bad json");
        };
        j.retain(|k, _| TUNE_KEYS.contains(&k.as_str()));
        let (n, ok) = config::apply_and_save(&serde_json::Value::Object(j));
        tune::apply(&config::get(), true);
        let msg = if ok { format!("Đã áp dụng {n} mục") } else { "Lỗi lưu NVS".into() };
        send(req, if ok { 200 } else { 500 }, "text/plain; charset=utf-8", msg.as_bytes())
    })?;

    // Sub-stream encoding on the NVR: GET = read current values, POST = write sub_* values.
    s.fn_handler("/api/nvr", Method::Get, |req| -> HResult {
        let Some(req) = authorized(req)? else { return Ok(()) };
        match nvr::read(&config::get()) {
            Ok(t) => send(req, 200, "text/plain; charset=utf-8", t.as_bytes()),
            Err(e) => send(req, 502, "text/plain; charset=utf-8", e.as_bytes()),
        }
    })?;

    s.fn_handler("/api/nvr", Method::Post, |req| -> HResult {
        let Some(req) = authorized(req)? else { return Ok(()) };
        match nvr::apply(&config::get()) {
            Ok(t) => {
                cam::restart(); // reconnect to pick up the new stream parameters
                send(req, 200, "text/plain; charset=utf-8", t.as_bytes())
            }
            Err(e) => send(req, 502, "text/plain; charset=utf-8", e.as_bytes()),
        }
    })?;

    // Cameras of the NVR + the channel shown on the panel.
    s.fn_handler("/api/cameras", Method::Get, |req| -> HResult {
        let Some(req) = authorized(req)? else { return Ok(()) };
        let c = config::get();
        match nvr::cameras(&c) {
            Ok(list) => {
                let list: Vec<_> = list.iter().map(|(ch, name)| json!({ "ch": ch, "name": name })).collect();
                let body = json!({ "current": c.nvr_channel, "list": list }).to_string();
                send(req, 200, "application/json", body.as_bytes())
            }
            Err(e) => send(req, 502, "text/plain; charset=utf-8", e.as_bytes()),
        }
    })?;

    // JPEG snapshot of one channel, streamed from the NVR in small chunks (never held in RAM).
    s.fn_handler("/api/snapshot", Method::Get, |req| -> HResult {
        let Some(req) = authorized(req)? else { return Ok(()) };
        let ch = query_param(req.uri(), "ch").and_then(|v| v.parse::<u8>().ok()).unwrap_or(0);
        if !(1..=64).contains(&ch) {
            return send(req, 400, "text/plain; charset=utf-8", "Kênh không hợp lệ".as_bytes());
        }
        if SNAPSHOT_BUSY.swap(true, Ordering::Acquire) {
            return send(req, 429, "text/plain; charset=utf-8", "Đang chụp ảnh kênh khác".as_bytes());
        }
        let fresh = query_param(req.uri(), "fresh") == Some("1");
        let res = snapshot(req, ch, fresh);
        SNAPSHOT_BUSY.store(false, Ordering::Release);
        res
    })?;

    // What the device screen shows right now (BMP of the framebuffer).
    s.fn_handler("/api/screen", Method::Get, |req| -> HResult {
        let Some(req) = authorized(req)? else { return Ok(()) };
        match crate::lcd::screenshot_bmp() {
            Some(bmp) => {
                req.into_response(200, None, &[("Content-Type", "image/bmp"), ("Cache-Control", "no-store")])?.write_all(&bmp)?;
                Ok(())
            }
            None => send(req, 503, "text/plain; charset=utf-8", "Màn hình đang bị khoá (có thể bị treo)".as_bytes()),
        }
    })?;

    // The screen of another (or this) board drawn off-screen, for the preview on the hardware
    // card: ?board=zc154|s3_35&view=auto|video|info|board. X-View = the view drawn.
    s.fn_handler("/api/screen/preview", Method::Get, |req| -> HResult {
        let Some(req) = authorized(req)? else { return Ok(()) };
        let uri = req.uri().to_string();
        let board = query_param(&uri, "board").unwrap_or(crate::board::hw().board.as_str()).to_string();
        let view = query_param(&uri, "view").and_then(crate::ui::View::parse);
        match crate::ui::preview(&board, view) {
            Some((bmp, v)) => {
                req.into_response(200, None, &[("Content-Type", "image/bmp"), ("Cache-Control", "no-store"), ("X-View", v.name())])?
                    .write_all(&bmp)?;
                Ok(())
            }
            None => send(req, 400, "text/plain; charset=utf-8", "Loại bo không hợp lệ".as_bytes()),
        }
    })?;

    // A touch on that preview, handled like the touch panel (the command really runs).
    // body: {"board", "view", "ev": "tap|long|swipe", "x", "y", "dir": 1|-1}
    s.fn_handler("/api/touch/sim", Method::Post, |req| -> HResult {
        let Some(mut req) = authorized(req)? else { return Ok(()) };
        let Some(body) = read_body(&mut req, 256)? else {
            return send(req, 400, "text/plain", b"too large");
        };
        let j: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
        let num = |k: &str| j.get(k).and_then(|v| v.as_i64()).unwrap_or(-1) as i32;
        let board = j.get("board").and_then(|v| v.as_str()).unwrap_or(crate::board::hw().board.as_str()).to_string();
        let view = j.get("view").and_then(|v| v.as_str()).and_then(crate::ui::View::parse);
        let ev = j.get("ev").and_then(|v| v.as_str()).unwrap_or("");
        match crate::ui::sim_touch(&board, view, ev, num("x"), num("y"), num("dir").signum()) {
            Ok(()) => send(req, 200, "text/plain; charset=utf-8", "Đã chạm".as_bytes()),
            Err(e) => send(req, 400, "text/plain; charset=utf-8", e.as_bytes()),
        }
    })?;

    // Switch the channel shown on the panel, live (no reboot).  body: {"ch": N}
    s.fn_handler("/api/camera", Method::Post, |req| -> HResult {
        let Some(mut req) = authorized(req)? else { return Ok(()) };
        let Some(body) = read_body(&mut req, 256)? else {
            return send(req, 400, "text/plain", b"too large");
        };
        let j: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
        let ch = j.get("ch").and_then(|v| v.as_u64()).unwrap_or(0);
        if !(1..=64).contains(&ch) {
            return send(req, 400, "text/plain; charset=utf-8", "Kênh không hợp lệ".as_bytes());
        }
        let (_, ok) = config::apply_and_save(&json!({ "nvr_channel": ch }));
        cam::restart();
        if ok {
            send(req, 200, "text/plain; charset=utf-8", format!("Đang chuyển sang kênh {ch}").as_bytes())
        } else {
            send(req, 500, "text/plain; charset=utf-8", "Lỗi lưu NVS".as_bytes())
        }
    })?;

    // Widget list: GET = current list, POST = replace the whole list (applied live, no reboot).
    s.fn_handler("/api/widgets", Method::Get, |req| -> HResult {
        let Some(req) = authorized(req)? else { return Ok(()) };
        send(req, 200, "application/json", widgets::to_json(&widgets::get()).to_string().as_bytes())
    })?;

    s.fn_handler("/api/widgets", Method::Post, |req| -> HResult {
        let Some(mut req) = authorized(req)? else { return Ok(()) };
        let Some(body) = read_body(&mut req, 6144)? else {
            return send(req, 400, "text/plain; charset=utf-8", "Danh sách quá lớn".as_bytes());
        };
        let j: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
        match widgets::parse(&j).and_then(widgets::set) {
            Ok(()) => send(req, 200, "application/json", widgets::to_json(&widgets::get()).to_string().as_bytes()),
            Err(e) => send(req, 400, "text/plain; charset=utf-8", e.as_bytes()),
        }
    })?;

    // Zigbee gateway (zgw.rs): things it reported (live copy, no request to the gateway).
    s.fn_handler("/api/zgw/things", Method::Get, |req| -> HResult {
        let Some(req) = authorized(req)? else { return Ok(()) };
        let body = json!({ "status": zgw::status_json(), "things": zgw::things() }).to_string();
        send(req, 200, "application/json", body.as_bytes())
    })?;

    // Gateway health, asked from the gateway now (the page calls it every few seconds while it shows it).
    s.fn_handler("/api/zgw/system", Method::Get, |req| -> HResult {
        let Some(req) = authorized(req)? else { return Ok(()) };
        match zgw::system() {
            Ok(v) => send(req, 200, "application/json", v.to_string().as_bytes()),
            Err((st, e)) => send(req, st, "text/plain; charset=utf-8", e.as_bytes()),
        }
    })?;

    // Command to a gateway thing, passed through:  {"id": "<thing id>", "cmd": "on|off|toggle|open|close|stop|position",
    // "position": 0..100}. 202 + the gateway's answer once sent over Zigbee; the new state shows in
    // /api/zgw/things and /api/status after the device reports it.
    s.fn_handler("/api/zgw/command", Method::Post, |req| -> HResult {
        let Some(mut req) = authorized(req)? else { return Ok(()) };
        let Some(body) = read_body(&mut req, 256)? else {
            return send(req, 400, "text/plain", b"too large");
        };
        let j: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
        let id = j.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let Some(cmd) = j.get("cmd").and_then(|v| v.as_str()) else {
            return send(req, 400, "text/plain; charset=utf-8", "Thiếu cmd".as_bytes());
        };
        let mut b = json!({ "cmd": cmd });
        if let Some(p) = j.get("position") {
            b["position"] = p.clone();
        }
        match zgw::command(&id, &b) {
            Ok(r) => send(req, 202, "application/json", r.to_string().as_bytes()),
            Err((st, e)) => send(req, st, "text/plain; charset=utf-8", e.as_bytes()),
        }
    })?;

    // Apple Home bridge (homekit.rs): GET = state, setup code + QR payload, what each widget is in
    // Apple Home; POST {"on":bool} = turn on / off now.
    s.fn_handler("/api/homekit", Method::Get, |req| -> HResult {
        let Some(req) = authorized(req)? else { return Ok(()) };
        send(req, 200, "application/json", homekit::page_json().to_string().as_bytes())
    })?;

    s.fn_handler("/api/homekit", Method::Post, |req| -> HResult {
        let Some(mut req) = authorized(req)? else { return Ok(()) };
        let Some(body) = read_body(&mut req, 1024)? else {
            return send(req, 400, "text/plain", b"too large");
        };
        let j: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
        // {"zgw": [thing ids]} = gateway things shown on their own; {"on": bool} = turn on / off
        if let Some(a) = j["zgw"].as_array() {
            let ids = a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect();
            if let Err(e) = homekit::set_zgw(ids) {
                return send(req, 500, "text/plain; charset=utf-8", e.as_bytes());
            }
            if j.get("on").is_none() {
                return send(req, 200, "application/json", homekit::page_json().to_string().as_bytes());
            }
        }
        let Some(on) = j["on"].as_bool() else {
            return send(req, 400, "text/plain; charset=utf-8", "Thiếu \"on\"".as_bytes());
        };
        match homekit::set_on(on) {
            Ok(()) => send(req, 200, "application/json", homekit::page_json().to_string().as_bytes()),
            Err(e) => send(req, 500, "text/plain; charset=utf-8", e.as_bytes()),
        }
    })?;

    // Forget every pairing + new setup code; the panel restarts when the bridge was running.
    s.fn_handler("/api/homekit/reset", Method::Post, |req| -> HResult {
        let Some(req) = authorized(req)? else { return Ok(()) };
        match homekit::reset() {
            Ok(restart) => send(req, 200, "application/json", json!({ "restart": restart }).to_string().as_bytes()),
            Err(e) => send(req, 500, "text/plain; charset=utf-8", e.as_bytes()),
        }
    })?;

    // Telegram notifications (notify.rs): GET = settings (token masked) + recent events,
    // POST = save the settings (applied live).
    // Remote access through a Cloudflare Tunnel (plans/CLOUDFLARE_TUNNEL_PLAN.md). POST {"token": ...}
    // saves and connects at once (no reboot); "" disconnects and forgets the token.
    s.fn_handler("/api/tunnel", Method::Get, |req| -> HResult {
        let Some(req) = authorized(req)? else { return Ok(()) };
        send(req, 200, "application/json", crate::tunnel::status_json().to_string().as_bytes())
    })?;

    s.fn_handler("/api/tunnel", Method::Post, |req| -> HResult {
        let Some(mut req) = authorized(req)? else { return Ok(()) };
        let Some(body) = read_body(&mut req, 2048)? else {
            return send(req, 400, "text/plain", b"too large");
        };
        let j: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
        let token = j.get("token").and_then(|v| v.as_str()).unwrap_or("");
        match crate::tunnel::save_token(token) {
            Ok(()) => send(req, 200, "application/json", crate::tunnel::status_json().to_string().as_bytes()),
            Err(e) => send(req, 400, "text/plain; charset=utf-8", e.as_bytes()),
        }
    })?;

    s.fn_handler("/api/notify", Method::Get, |req| -> HResult {
        let Some(req) = authorized(req)? else { return Ok(()) };
        let body = json!({ "settings": notify::get().masked(), "status": notify::status_json() }).to_string();
        send(req, 200, "application/json", body.as_bytes())
    })?;

    s.fn_handler("/api/notify", Method::Post, |req| -> HResult {
        let Some(mut req) = authorized(req)? else { return Ok(()) };
        let Some(body) = read_body(&mut req, 2048)? else {
            return send(req, 400, "text/plain", b"too large");
        };
        let j: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
        match notify::Settings::parse(&j, &notify::get()).and_then(notify::set) {
            Ok(()) => send(req, 200, "application/json", notify::get().masked().to_string().as_bytes()),
            Err(e) => send(req, 400, "text/plain; charset=utf-8", e.as_bytes()),
        }
    })?;

    // Test message / chats that wrote to the bot. Body may carry the unsaved token ("***" or
    // missing = the saved one) and chat list, so they can be tried before saving.
    s.fn_handler("/api/notify/test", Method::Post, |req| -> HResult {
        let Some(mut req) = authorized(req)? else { return Ok(()) };
        let Some(body) = read_body(&mut req, 2048)? else {
            return send(req, 400, "text/plain", b"too large");
        };
        let j: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
        let res = notify_body(&j).and_then(|s| {
            if s.chats.is_empty() {
                return Err("Chưa có người nhận nào".into());
            }
            notify::test(s.token, s.chats)
        });
        match res {
            Ok(v) => send(req, 200, "application/json", v.to_string().as_bytes()),
            Err(e) => send(req, 400, "text/plain; charset=utf-8", e.as_bytes()),
        }
    })?;

    s.fn_handler("/api/notify/find", Method::Post, |req| -> HResult {
        let Some(mut req) = authorized(req)? else { return Ok(()) };
        let Some(body) = read_body(&mut req, 2048)? else {
            return send(req, 400, "text/plain", b"too large");
        };
        let j: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
        match notify_body(&j).and_then(|s| notify::find(s.token)) {
            Ok(v) => send(req, 200, "application/json", v.to_string().as_bytes()),
            Err(e) => send(req, 400, "text/plain; charset=utf-8", e.as_bytes()),
        }
    })?;

    // Automation rules (rules.rs): GET = rules + problems + recent runs, POST = replace the list (applied live).
    s.fn_handler("/api/rules", Method::Get, |req| -> HResult {
        let Some(req) = authorized(req)? else { return Ok(()) };
        send(req, 200, "application/json", rules::status_json().to_string().as_bytes())
    })?;

    s.fn_handler("/api/rules", Method::Post, |req| -> HResult {
        let Some(mut req) = authorized(req)? else { return Ok(()) };
        let Some(body) = read_body(&mut req, 8192)? else {
            return send(req, 400, "text/plain; charset=utf-8", "Danh sách quá lớn".as_bytes());
        };
        let j: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
        match rules::parse(&j).and_then(rules::set) {
            Ok(()) => send(req, 200, "application/json", rules::status_json().to_string().as_bytes()),
            Err(e) => send(req, 400, "text/plain; charset=utf-8", e.as_bytes()),
        }
    })?;

    // Run one rule now, skipping its conditions:  {"id": "<rule id>"}. The result shows in the history.
    s.fn_handler("/api/rules/run", Method::Post, |req| -> HResult {
        let Some(mut req) = authorized(req)? else { return Ok(()) };
        let Some(body) = read_body(&mut req, 256)? else {
            return send(req, 400, "text/plain", b"too large");
        };
        let j: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
        match rules::run_now(j.get("id").and_then(|v| v.as_str()).unwrap_or("")) {
            Ok(()) => send(req, 202, "text/plain; charset=utf-8", "Đang chạy, xem kết quả ở Lịch sử".as_bytes()),
            Err(e) => send(req, 404, "text/plain; charset=utf-8", e.as_bytes()),
        }
    })?;

    // 7" tile grid (grid.rs): GET = layout + templates + tile kinds + weather, POST = save the
    // layout {"tpl", "tiles": [...], "lat", "lon", "kept": {tpl: tiles}} (applied live).
    s.fn_handler("/api/grid", Method::Get, |req| -> HResult {
        let Some(req) = authorized(req)? else { return Ok(()) };
        send(req, 200, "application/json", crate::grid::status_json().to_string().as_bytes())
    })?;

    s.fn_handler("/api/grid", Method::Post, |req| -> HResult {
        let Some(mut req) = authorized(req)? else { return Ok(()) };
        let Some(body) = read_body(&mut req, 16 * 1024)? else {
            return send(req, 400, "text/plain; charset=utf-8", "Bố cục quá lớn".as_bytes());
        };
        let j: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
        match crate::grid::save(&j) {
            Ok(()) => send(req, 200, "application/json", crate::grid::status_json().to_string().as_bytes()),
            Err(e) => send(req, 400, "text/plain; charset=utf-8", e.as_bytes()),
        }
    })?;

    // LAN printer (printer.rs): GET = settings + the printer asked now, POST {"addr", "name"} = save
    // ("" = forget it) and ask it; "error" in the answer when the printer can't be reached.
    s.fn_handler("/api/printer", Method::Get, |req| -> HResult {
        let Some(req) = authorized(req)? else { return Ok(()) };
        send(req, 200, "application/json", printer::status_json().to_string().as_bytes())
    })?;

    s.fn_handler("/api/printer", Method::Post, |req| -> HResult {
        let Some(mut req) = authorized(req)? else { return Ok(()) };
        let Some(body) = read_body(&mut req, 512)? else {
            return send(req, 400, "text/plain", b"too large");
        };
        let j: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
        match printer::save_json(&j) {
            Ok(v) => send(req, 200, "application/json", v.to_string().as_bytes()),
            Err(e) => send(req, 400, "text/plain; charset=utf-8", e.as_bytes()),
        }
    })?;

    // Printers announcing IPP on the LAN (mDNS, ~3 s): [{"name", "model", "addr"}].
    s.fn_handler("/api/printer/find", Method::Post, |req| -> HResult {
        let Some(req) = authorized(req)? else { return Ok(()) };
        match printer::find() {
            Ok(v) => send(req, 200, "application/json", v.to_string().as_bytes()),
            Err(e) => send(req, 500, "text/plain; charset=utf-8", e.as_bytes()),
        }
    })?;

    // Print a file in pieces: start?name=<%-encoded>&type=<mime>&sides=1|2&pages=N&size=<bytes> (quick checks,
    // starts the print task; 200 {"chunk": max piece}); GET state = {active, open, ready, accepted, sent, done,
    // error}; data?off=<byte> with the next piece once state says ready (503 = not yet); the printer's answer
    // ("Máy in đã nhận (job N)") comes as state.done, a failure as state.error. cancel drops the print (one
    // not continued for 60 s is dropped anyway).
    s.fn_handler("/api/print/start", Method::Post, |req| -> HResult {
        let Some(req) = authorized(req)? else { return Ok(()) };
        print_start(req)
    })?;
    s.fn_handler("/api/print/data", Method::Post, |req| -> HResult {
        let Some(req) = authorized(req)? else { return Ok(()) };
        print_data(req)
    })?;
    s.fn_handler("/api/print/state", Method::Get, |req| -> HResult {
        let Some(req) = authorized(req)? else { return Ok(()) };
        send(req, 200, "application/json", printer::state_json().to_string().as_bytes())
    })?;
    s.fn_handler("/api/print/cancel", Method::Post, |req| -> HResult {
        let Some(req) = authorized(req)? else { return Ok(()) };
        printer::cancel();
        send(req, 200, "text/plain; charset=utf-8", b"ok")
    })?;

    s.fn_handler("/ota", Method::Post, |req| -> HResult {
        let Some(req) = authorized(req)? else { return Ok(()) };
        ota(req)
    })?;

    // Hardware (board, pins): GET = in force / saved / presets, POST = check + save + reboot.
    s.fn_handler("/api/hw", Method::Get, |req| -> HResult {
        let Some(req) = authorized(req)? else { return Ok(()) };
        send(req, 200, "application/json", crate::board::status_json().to_string().as_bytes())
    })?;

    s.fn_handler("/api/hw", Method::Post, |req| -> HResult {
        let Some(mut req) = authorized(req)? else { return Ok(()) };
        let Some(body) = read_body(&mut req, 1024)? else {
            return send(req, 400, "text/plain", b"too large");
        };
        let Ok(j) = serde_json::from_slice::<serde_json::Value>(&body) else {
            return send(req, 400, "text/plain", b"bad json");
        };
        match crate::board::save(&j) {
            Ok(_) => {
                send(req, 200, "text/plain; charset=utf-8", "Đã lưu, thiết bị đang khởi động lại…".as_bytes())?;
                request_reboot();
                Ok(())
            }
            Err(e) => send(req, 400, "text/plain; charset=utf-8", e.as_bytes()),
        }
    })?;

    // Open the touch calibration screen on the device.
    s.fn_handler("/api/touch/cal", Method::Post, |req| -> HResult {
        let Some(req) = authorized(req)? else { return Ok(()) };
        if crate::touch::request_cal() {
            send(req, 200, "text/plain; charset=utf-8", "Màn hình thiết bị đang hiện bước hiệu chỉnh".as_bytes())
        } else {
            send(req, 409, "text/plain; charset=utf-8", "Chưa cấu hình cảm ứng".as_bytes())
        }
    })?;

    s.fn_handler("/api/reboot", Method::Post, |req| -> HResult {
        let Some(req) = authorized(req)? else { return Ok(()) };
        send(req, 200, "text/plain", b"rebooting\n")?;
        request_reboot();
        Ok(())
    })?;

    // Move a panel's data to another one (S3 -> P4): GET = everything saved, secrets in clear
    // (tunnel token, password hashes, keys), POST = write it here and reboot. Admin, LAN only.
    s.fn_handler("/api/backup", Method::Get, |req| -> HResult {
        let Some((req, _)) = admin_who(req)? else { return Ok(()) };
        if is_remote(&req) {
            return send(req, 403, "text/plain; charset=utf-8", "Chỉ dùng được trong mạng nhà.".as_bytes());
        }
        let mut keys = serde_json::Map::new();
        keys.insert("cfg".into(), config::get().to_json(false));
        for k in BACKUP_KEYS {
            if let Some(v) = config::load_str(k) {
                keys.insert((*k).into(), v.into());
            }
        }
        let body = json!({ "app": "domus", "version": env!("CARGO_PKG_VERSION"), "chip": if cfg!(esp32p4) { "esp32p4" } else { "esp32s3" }, "keys": keys });
        send(req, 200, "application/json", body.to_string().as_bytes())
    })?;

    s.fn_handler("/api/restore", Method::Post, |req| -> HResult {
        let Some((mut req, _)) = admin_who(req)? else { return Ok(()) };
        if is_remote(&req) {
            return send(req, 403, "text/plain; charset=utf-8", "Chỉ dùng được trong mạng nhà.".as_bytes());
        }
        let Some(body) = read_body(&mut req, 64 * 1024)? else {
            return send(req, 400, "text/plain", b"too large");
        };
        let j: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
        let Some(keys) = j["keys"].as_object().filter(|_| j["app"] == "domus") else {
            return send(req, 400, "text/plain; charset=utf-8", "Không phải bản sao lưu Domus".as_bytes());
        };
        let mut done = Vec::new();
        if let Some(mut c) = keys.get("cfg").and_then(|v| v.as_object()).cloned() {
            // this board's own Wi-Fi and hardware tuning stay as they are
            c.retain(|k, _| !LOCAL_CFG.contains(&k.as_str()));
            config::update(|cfg| cfg.apply_json(&serde_json::Value::Object(c)));
            if !config::save() {
                return send(req, 500, "text/plain; charset=utf-8", "Lỗi lưu NVS".as_bytes());
            }
            done.push("cfg");
        }
        for k in BACKUP_KEYS {
            let Some(v) = keys.get(*k).and_then(|v| v.as_str()) else { continue };
            if !config::save_str(k, v) {
                return send(req, 500, "text/plain; charset=utf-8", format!("Lỗi lưu {k}").as_bytes());
            }
            done.push(k);
        }
        log::warn!("restore: {done:?}, rebooting");
        send(req, 200, "application/json", json!({ "restored": done, "reboot": true }).to_string().as_bytes())?;
        request_reboot();
        Ok(())
    })?;

    // POST /api/door  body: open | stop | close
    s.fn_handler("/api/door", Method::Post, |req| -> HResult {
        let Some((mut req, w)) = authorized_who(req)? else { return Ok(()) };
        let mut b = [0u8; 15];
        let n = req.read(&mut b).unwrap_or(0);
        if n == 0 {
            return send(req, 400, "text/plain", b"body");
        }
        let a = match &b[..n] {
            x if x.starts_with(b"open") => widgets::Act::Open,
            x if x.starts_with(b"stop") => widgets::Act::Stop,
            x if x.starts_with(b"close") => widgets::Act::Close,
            _ => return send(req, 400, "text/plain", b"open|stop|close"),
        };
        let i = widgets::first_shutter();
        let ok = i.is_some_and(|i| widgets::run(i, a).is_ok());
        if let Some(wg) = i.and_then(|i| widgets::get().get(i).cloned()) {
            crate::history::append(&w.name, &wg.name, a, ok, is_remote(&req));
        }
        let msg: &[u8] = if ok { b"sent\n" } else { b"not connected\n" };
        send(req, 200, "text/plain", msg)
    })?;

    // Press a widget from the web page.  body: {"i": index | "id": widget id, "a": "open|stop|close|toggle|on|off"}
    s.fn_handler("/api/widget", Method::Post, |req| -> HResult {
        let Some((mut req, w)) = authorized_who(req)? else { return Ok(()) };
        let Some(body) = read_body(&mut req, 256)? else {
            return send(req, 400, "text/plain", b"too large");
        };
        let j: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
        let i = match j.get("id").and_then(|v| v.as_str()) {
            Some(id) => widgets::index_of(id).unwrap_or(usize::MAX),
            None => j.get("i").and_then(|v| v.as_u64()).unwrap_or(u64::MAX) as usize,
        };
        let Some(a) = j.get("a").and_then(|v| v.as_str()).and_then(widgets::Act::parse) else {
            return send(req, 400, "text/plain; charset=utf-8", "Lệnh không hợp lệ".as_bytes());
        };
        let res = widgets::run(i, a);
        if let Some(wg) = widgets::get().get(i) {
            crate::history::append(&w.name, &wg.name, a, res.is_ok(), is_remote(&req));
        }
        match res {
            Ok(()) => send(req, 200, "text/plain; charset=utf-8", "Đã gửi lệnh".as_bytes()),
            Err(e) => send(req, 409, "text/plain; charset=utf-8", e.as_bytes()),
        }
    })?;

    // Accounts (users.rs), admin only. GET = [{"id", "name", "role", "me"}]; POST {"op": "add" |
    // "edit" | "del", ...} -> the new list.
    s.fn_handler("/api/users", Method::Get, |req| -> HResult {
        let Some((req, w)) = admin_who(req)? else { return Ok(()) };
        send(req, 200, "application/json", crate::users::list_json(&w.id).to_string().as_bytes())
    })?;

    s.fn_handler("/api/users", Method::Post, |req| -> HResult {
        let Some((mut req, w)) = admin_who(req)? else { return Ok(()) };
        let Some(body) = read_body(&mut req, 512)? else {
            return send(req, 400, "text/plain", b"too large");
        };
        let j: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
        // turning off one's own remote access from outside would lock this very browser out
        if is_remote(&req) && j["op"] == "edit" && j["id"].as_str() == Some(w.id.as_str()) && j["remote"] == false {
            return send(req, 400, "text/plain; charset=utf-8", "Bạn đang truy cập từ xa: tắt truy cập từ xa của chính mình khi ở nhà.".as_bytes());
        }
        match crate::users::apply(&j) {
            Ok(()) => {
                log::warn!("tài khoản: {} {} ({})", if w.name.is_empty() { "?" } else { &w.name },
                    j["op"].as_str().unwrap_or(""), j["name"].as_str().or(j["id"].as_str()).unwrap_or(""));
                // the first account: this browser has no session yet, the page signs in
                send(req, 200, "application/json", crate::users::list_json(&w.id).to_string().as_bytes())
            }
            Err(e) => send(req, 400, "text/plain; charset=utf-8", e.as_bytes()),
        }
    })?;

    // Widget presses from the web page (history.rs), admin only: ?n=<max, default 100>&user=<name>.
    s.fn_handler("/api/history", Method::Get, |req| -> HResult {
        let Some((req, _)) = admin_who(req)? else { return Ok(()) };
        let uri = req.uri().to_string();
        let n = query_param(&uri, "n").and_then(|v| v.parse().ok()).unwrap_or(100usize).clamp(1, 1000);
        let user = query_param(&uri, "user").map(printer::pct_decode).filter(|u| !u.is_empty());
        send(req, 200, "application/json", crate::history::json(n, user.as_deref()).to_string().as_bytes())
    })?;

    s.fn_handler("/api/history/clear", Method::Post, |req| -> HResult {
        let Some((req, _)) = admin_who(req)? else { return Ok(()) };
        crate::history::clear();
        send(req, 200, "text/plain; charset=utf-8", "Đã xoá lịch sử".as_bytes())
    })?;

    Ok(s)
}
