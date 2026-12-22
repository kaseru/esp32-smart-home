//! Client of the Zigbee gateway (kaseru/esp32-zigbee-router, `docs/API.md` there): its "things"
//! (one controllable / readable endpoint of a Zigbee device) are kept up to date from the
//! gateway's event stream (WebSocket `/api/v1/events`), commands go out as
//! `POST /api/v1/things/<id>/command`. Auth = API key created on the gateway's web page.
//!
//! No polling: the gateway pushes a full `snapshot` on connect, then one message per change.

use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use base64::Engine;
use serde_json::{json, Value};

use crate::config::{self, Config};
use crate::net;

static CONNECTED: AtomicBool = AtomicBool::new(false);
/// Things of the last snapshot + changes since (gateway JSON objects, see API.md).
static THINGS: Mutex<Vec<Value>> = Mutex::new(Vec::new());
/// Bumped on every change of THINGS (the panel redraws on change).
static GEN: AtomicU32 = AtomicU32::new(0);
/// Why the last connection failed ("" = none).
static ERROR: Mutex<String> = Mutex::new(String::new());
static TX: OnceLock<SyncSender<(String, Value)>> = OnceLock::new();
/// Address found for the gateway's host name, so commands don't wait for an mDNS lookup.
static ADDR: Mutex<Option<(String, SocketAddr)>> = Mutex::new(None);
/// Set when the address / key changed: drop the current stream and connect again right away.
static RECONNECT: AtomicBool = AtomicBool::new(false);

/// The gateway settings changed (web page): reconnect with them, no reboot.
pub fn reconnect() {
    *ADDR.lock().unwrap() = None;
    THINGS.lock().unwrap().clear();
    set_error("");
    RECONNECT.store(true, Ordering::Relaxed);
    GEN.fetch_add(1, Ordering::Relaxed);
}

/// No message for this long (the gateway pings every 30 s) = dead link.
const SILENCE: Duration = Duration::from_secs(75);
/// Largest event message accepted (a snapshot of ~60 things is ~20 KB).
const MAX_MSG: usize = 96 * 1024;

/// Host used when the address field is left empty.
const DEFAULT_HOST: &str = "zgw.local";

/// The gateway is used when it is switched on and an API key is set (empty address = zgw.local).
fn active(c: &config::Config) -> bool {
    c.zgw_on != 0 && !c.zgw_key.is_empty()
}
fn inactive_reason(c: &config::Config) -> String {
    (if c.zgw_key.is_empty() { "Chưa cài gateway Zigbee" } else { "Gateway Zigbee đang tắt" }).into()
}
pub fn configured() -> bool {
    active(&config::get())
}
pub fn connected() -> bool {
    CONNECTED.load(Ordering::Relaxed)
}
pub fn gen() -> u32 {
    GEN.load(Ordering::Relaxed)
}
pub fn error() -> String {
    ERROR.lock().unwrap().clone()
}
fn set_error(e: &str) {
    *ERROR.lock().unwrap() = e.to_string();
}

/// One thing by id (`<ieee hex>-<ep>`).
pub fn thing(id: &str) -> Option<Value> {
    THINGS.lock().unwrap().iter().find(|t| t["id"] == id).cloned()
}
/// Kind of a thing ("climate", "water", "motion"…), without copying the thing.
pub fn thing_kind(id: &str) -> Option<String> {
    THINGS.lock().unwrap().iter().find(|t| t["id"] == id).and_then(|t| t["kind"].as_str().map(str::to_string))
}
/// Every thing the gateway reported (for the widget editor and /api/zgw/things).
pub fn things() -> Vec<Value> {
    THINGS.lock().unwrap().clone()
}

/// Queue a command for the panel's buttons (never blocks). false = not connected / queue full.
pub fn send(id: &str, body: Value) -> bool {
    match TX.get() {
        Some(tx) if connected() => tx.try_send((id.to_string(), body)).is_ok(),
        _ => false,
    }
}

// ---------------------------------------------------------------- HTTP (commands, key check)

/// `host[:port]` of the config.
fn host_port(c: &Config) -> (String, u16) {
    let h = c.zgw_host.trim();
    let h = if h.is_empty() { DEFAULT_HOST } else { h };
    match h.rsplit_once(':') {
        Some((h, p)) if p.parse::<u16>().is_ok() => (h.to_string(), p.parse().unwrap()),
        _ => (h.to_string(), 80),
    }
}

/// `fresh` = look the name up again (new event-stream session) instead of using the cached address.
fn resolve(host: &str, port: u16, fresh: bool) -> Result<SocketAddr, String> {
    let key = format!("{host}:{port}");
    if !fresh {
        if let Some((k, a)) = ADDR.lock().unwrap().as_ref() {
            if *k == key {
                return Ok(*a);
            }
        }
    }
    let a = (host, port)
        .to_socket_addrs()
        .map_err(|e| format!("Không tìm thấy {host}: {e}"))?
        .next()
        .ok_or_else(|| format!("Không tìm thấy {host}"))?;
    *ADDR.lock().unwrap() = Some((key, a));
    Ok(a)
}

/// One HTTP/1.1 request with `Connection: close`; returns (status, body).
fn request(addr: SocketAddr, host: &str, key: &str, method: &str, path: &str, body: Option<&str>) -> Result<(u16, String), String> {
    let t = Duration::from_secs(5);
    let mut s = TcpStream::connect_timeout(&addr, t).map_err(|e| format!("Không kết nối được gateway: {e}"))?;
    let _ = s.set_read_timeout(Some(t));
    let _ = s.set_write_timeout(Some(t));
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: domus\r\nAuthorization: Bearer {key}\r\nConnection: close\r\n"
    );
    if let Some(b) = body {
        req += &format!("Content-Type: application/json\r\nContent-Length: {}\r\n", b.len());
    }
    req += "\r\n";
    req += body.unwrap_or("");
    s.write_all(req.as_bytes()).map_err(|e| format!("Gửi tới gateway lỗi: {e}"))?;
    // ESP-IDF's server keeps the socket open after answering: stop at the end of the body
    // (Content-Length or the last chunk) instead of waiting for EOF.
    let mut out = Vec::new();
    let mut buf = [0u8; 1024];
    let mut head_end = None;
    loop {
        match s.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => out.extend_from_slice(&buf[..n]),
            Err(e) if out.is_empty() => return Err(format!("Gateway không trả lời: {e}")),
            Err(_) => break,
        }
        if out.len() > 64 * 1024 {
            break;
        }
        if head_end.is_none() {
            head_end = out.windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + 4);
        }
        let Some(he) = head_end else { continue };
        let head = String::from_utf8_lossy(&out[..he]).to_ascii_lowercase();
        let cl = head.lines().find_map(|l| l.strip_prefix("content-length:")).and_then(|v| v.trim().parse::<usize>().ok());
        let done = match cl {
            Some(cl) => out.len() >= he + cl,
            None if head.contains("transfer-encoding: chunked") => out[he..].ends_with(b"0\r\n\r\n"),
            None => false,
        };
        if done {
            break;
        }
    }
    let he = head_end.ok_or("Gateway trả lời sai định dạng")?;
    let head = String::from_utf8_lossy(&out[..he]).into_owned();
    let status = head.split_whitespace().nth(1).and_then(|s| s.parse().ok()).ok_or("Gateway trả lời sai định dạng")?;
    let raw = &out[he..];
    let body = if head.to_ascii_lowercase().contains("transfer-encoding: chunked") { dechunk(raw) } else { raw.to_vec() };
    Ok((status, String::from_utf8_lossy(&body).into_owned()))
}

/// Body of a chunked transfer (stops at the first malformed size line).
fn dechunk(mut p: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some(i) = p.windows(2).position(|w| w == b"\r\n") {
        let hex = String::from_utf8_lossy(&p[..i]);
        let Ok(n) = usize::from_str_radix(hex.split(';').next().unwrap_or("").trim(), 16) else { break };
        if n == 0 || p.len() < i + 2 + n {
            break;
        }
        out.extend_from_slice(&p[i + 2..i + 2 + n]);
        p = &p[(i + 4 + n).min(p.len())..];
    }
    out
}

/// `{"error": "..."}` of a gateway answer, or the body itself.
fn err_text(status: u16, body: &str) -> String {
    let msg = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|j| j.get("error").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_else(|| body.chars().take(80).collect());
    match status {
        401 => "Khoá API của gateway sai hoặc đã bị xoá".into(),
        404 => "Gateway không có thiết bị này".into(),
        503 => "Gateway đang bận, thử lại sau 1–2 giây".into(),
        _ => format!("Gateway báo lỗi {status}: {msg}"),
    }
}

/// Send `body` (`{"cmd": ...}`) to thing `id` now (blocking, ≤ ~5 s; retried twice on 503).
/// Ok(gateway answer) / Err(Vietnamese reason). Used by the web API and the command queue.
pub fn command(id: &str, body: &Value) -> Result<Value, (u16, String)> {
    let c = config::get();
    if !active(&c) {
        return Err((409, inactive_reason(&c)));
    }
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        return Err((400, "Mã thiết bị không hợp lệ".into()));
    }
    let (host, port) = host_port(&c);
    let addr = resolve(&host, port, false).map_err(|e| (502, e))?;
    let path = format!("/api/v1/things/{id}/command");
    let b = body.to_string();
    for attempt in 0..3 {
        let (st, resp) = request(addr, &host, &c.zgw_key, "POST", &path, Some(&b)).map_err(|e| (502, e))?;
        match st {
            200..=299 => {
                log::info!("zgw {id} {b} -> {st}");
                return Ok(serde_json::from_str(&resp).unwrap_or(Value::Null));
            }
            503 if attempt < 2 => std::thread::sleep(Duration::from_millis(1200)),
            _ => {
                let e = err_text(st, &resp);
                log::warn!("zgw {id} {b}: {e}");
                return Err((if matches!(st, 400 | 401 | 404 | 503) { st } else { 502 }, e));
            }
        }
    }
    unreachable!()
}

/// Gateway health (`GET /api/v1/system`: firmware, RAM, CPU, temperature, WiFi, Zigbee network).
/// Asked only while the web page shows it, never in the background.
pub fn system() -> Result<Value, (u16, String)> {
    let c = config::get();
    if !active(&c) {
        return Err((409, inactive_reason(&c)));
    }
    let (host, port) = host_port(&c);
    let addr = resolve(&host, port, false).map_err(|e| (502, e))?;
    let (st, body) = request(addr, &host, &c.zgw_key, "GET", "/api/v1/system", None).map_err(|e| (502, e))?;
    match st {
        200 => serde_json::from_str(&body).map_err(|_| (502, "Gateway trả lời sai định dạng".to_string())),
        404 => Err((404, "Firmware gateway chưa có thông tin tình trạng (/api/v1/system), cần cập nhật gateway".into())),
        _ => Err((if matches!(st, 401 | 503) { st } else { 502 }, err_text(st, &body))),
    }
}

// ---------------------------------------------------------------- event stream (WebSocket)

/// Client frame (always masked, RFC 6455).
fn ws_frame(opcode: u8, payload: &[u8]) -> Vec<u8> {
    let mut f = Vec::with_capacity(payload.len() + 14);
    f.push(0x80 | opcode);
    match payload.len() {
        n if n < 126 => f.push(0x80 | n as u8),
        n if n < 65536 => {
            f.push(0x80 | 126);
            f.extend_from_slice(&(n as u16).to_be_bytes());
        }
        n => {
            f.push(0x80 | 127);
            f.extend_from_slice(&(n as u64).to_be_bytes());
        }
    }
    let mask = unsafe { esp_idf_svc::sys::esp_random() }.to_ne_bytes();
    f.extend_from_slice(&mask);
    f.extend(payload.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
    f
}

/// Parse one complete frame at the start of `buf`: (fin, opcode, payload, bytes used).
fn ws_parse(buf: &[u8]) -> Option<Result<(bool, u8, Vec<u8>, usize), ()>> {
    if buf.len() < 2 {
        return None;
    }
    let (fin, op) = (buf[0] & 0x80 != 0, buf[0] & 0x0F);
    let masked = buf[1] & 0x80 != 0;
    let (len, mut pos) = match buf[1] & 0x7F {
        126 if buf.len() >= 4 => (u16::from_be_bytes([buf[2], buf[3]]) as usize, 4),
        127 if buf.len() >= 10 => {
            let l = u64::from_be_bytes(buf[2..10].try_into().unwrap());
            if l > MAX_MSG as u64 {
                return Some(Err(()));
            }
            (l as usize, 10)
        }
        126 | 127 => return None,
        n => (n as usize, 2),
    };
    if len > MAX_MSG {
        return Some(Err(()));
    }
    let mask = if masked {
        if buf.len() < pos + 4 {
            return None;
        }
        pos += 4;
        Some([buf[pos - 4], buf[pos - 3], buf[pos - 2], buf[pos - 1]])
    } else {
        None
    };
    if buf.len() < pos + len {
        return None;
    }
    let mut p = buf[pos..pos + len].to_vec();
    if let Some(m) = mask {
        p.iter_mut().enumerate().for_each(|(i, b)| *b ^= m[i % 4]);
    }
    Some(Ok((fin, op, p, pos + len)))
}

fn upsert(t: &Value) {
    let Some(id) = t.get("id").and_then(Value::as_str) else { return };
    let mut all = THINGS.lock().unwrap();
    match all.iter_mut().find(|x| x["id"] == id) {
        Some(x) if x == t => return,
        Some(x) => *x = t.clone(),
        None => all.push(t.clone()),
    }
    drop(all);
    GEN.fetch_add(1, Ordering::Relaxed);
}

fn handle_event(msg: &str) {
    let Ok(j) = serde_json::from_str::<Value>(msg) else {
        log::warn!("zgw: bad event {}", msg.get(..80).unwrap_or(msg));
        return;
    };
    match j["type"].as_str().unwrap_or("") {
        "snapshot" => {
            let list = j["things"].as_array().cloned().unwrap_or_default();
            log::info!("zgw: snapshot, {} things", list.len());
            *THINGS.lock().unwrap() = list;
            GEN.fetch_add(1, Ordering::Relaxed);
        }
        "state" | "added" => upsert(&j["thing"]),
        "removed" => {
            let id = j["id"].as_str().unwrap_or("");
            THINGS.lock().unwrap().retain(|t| t["id"] != id);
            GEN.fetch_add(1, Ordering::Relaxed);
        }
        "command_result" if j["ok"] == false => {
            let id = j["id"].as_str().unwrap_or("");
            let name = thing(id).and_then(|t| t["name"].as_str().map(str::to_string)).unwrap_or_else(|| id.to_string());
            log::warn!("zgw: {id} command failed: {}", j["error"]);
            crate::ui::toast(&format!("{name}: không trả lời"), crate::gfx::RED, 3000);
        }
        // every press of a wireless switch, even a repeat (Apple Home programmable switches)
        "button" => crate::homekit::button(j["id"].as_str().unwrap_or(""), j["button"].as_i64().unwrap_or(1), j["press"].as_str().unwrap_or("")),
        _ => {} // command_result ok, kinds added later
    }
}

fn run_session(c: &Config, rx: &Receiver<(String, Value)>) -> Result<(), String> {
    let (host, port) = host_port(c);
    let addr = resolve(&host, port, true)?;
    // The event stream answers the handshake before checking the key: check it here first,
    // so a wrong key gets a clear message instead of an endless connect / close loop.
    let (st, body) = request(addr, &host, &c.zgw_key, "GET", "/api/v1/things", None)?;
    if st != 200 {
        return Err(err_text(st, &body));
    }
    drop(body);

    let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(5)).map_err(|e| format!("Không kết nối được gateway: {e}"))?;
    s.set_write_timeout(Some(Duration::from_secs(5))).ok();
    s.set_read_timeout(Some(Duration::from_secs(5))).ok();
    s.set_nodelay(true).ok();
    let nonce: Vec<u8> = (0..4).flat_map(|_| unsafe { esp_idf_svc::sys::esp_random() }.to_ne_bytes()).collect();
    let key64 = base64::engine::general_purpose::STANDARD.encode(nonce);
    let hs = format!(
        "GET /api/v1/events HTTP/1.1\r\nHost: {host}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
         Sec-WebSocket-Key: {key64}\r\nSec-WebSocket-Version: 13\r\nAuthorization: Bearer {}\r\nUser-Agent: domus\r\n\r\n",
        c.zgw_key
    );
    s.write_all(hs.as_bytes()).map_err(|e| format!("Gửi tới gateway lỗi: {e}"))?;
    let mut buf: Vec<u8> = Vec::with_capacity(4096);
    let mut tmp = vec![0u8; 2048];
    let end = loop {
        let n = s.read(&mut tmp).map_err(|e| format!("Gateway không trả lời: {e}"))?;
        if n == 0 {
            return Err("Gateway đóng kết nối".into());
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
        if buf.len() > 4096 {
            return Err("Gateway trả lời sai định dạng".into());
        }
    };
    let head = String::from_utf8_lossy(&buf[..end]).into_owned();
    if head.split_whitespace().nth(1) != Some("101") {
        return Err(format!("Gateway không mở luồng sự kiện ({})", head.lines().next().unwrap_or("")));
    }
    buf.drain(..end);

    s.set_read_timeout(Some(Duration::from_millis(100))).ok();
    log::info!("zgw: connected to {host}");
    CONNECTED.store(true, Ordering::Relaxed);
    set_error("");
    while rx.try_recv().is_ok() {} // drop commands queued while disconnected

    let mut msg: Vec<u8> = Vec::new();
    let mut last_rx = Instant::now();
    loop {
        if let Ok((id, body)) = rx.try_recv() {
            if let Err((_, e)) = command(&id, &body) {
                crate::ui::toast(&e, crate::gfx::RED, 3000);
            }
        }
        match s.read(&mut tmp) {
            Ok(0) => return Err("Gateway đóng luồng sự kiện".into()),
            Ok(n) => {
                buf.extend_from_slice(&tmp[..n]);
                last_rx = Instant::now();
            }
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(e) => return Err(format!("Mất kết nối gateway: {e}")),
        }
        while let Some(r) = ws_parse(&buf) {
            let Ok((fin, op, payload, used)) = r else { return Err("Tin từ gateway quá lớn".into()) };
            buf.drain(..used);
            match op {
                0x0 | 0x1 => {
                    if msg.len() + payload.len() > MAX_MSG {
                        return Err("Tin từ gateway quá lớn".into());
                    }
                    msg.extend_from_slice(&payload);
                    if fin {
                        handle_event(&String::from_utf8_lossy(&msg));
                        msg.clear();
                    }
                }
                0x8 => return Err("Gateway đóng luồng sự kiện".into()),
                0x9 => s.write_all(&ws_frame(0xA, &payload)).map_err(|e| format!("Mất kết nối gateway: {e}"))?,
                _ => {}
            }
        }
        if RECONNECT.swap(false, Ordering::Relaxed) {
            return Err(String::new()); // settings changed: reconnect now, nothing to log
        }
        if last_rx.elapsed() > SILENCE {
            return Err("Gateway im lặng quá 75 giây".into());
        }
    }
}

fn task(rx: Receiver<(String, Value)>) {
    const BACKOFF: [u64; 5] = [1, 2, 5, 10, 30];
    let mut fails = 0usize;
    loop {
        CONNECTED.store(false, Ordering::Relaxed);
        let c = config::get();
        if !active(&c) || net::sta_state() != net::StaState::Connected {
            std::thread::sleep(Duration::from_secs(1));
            continue;
        }
        let t0 = Instant::now();
        RECONNECT.store(false, Ordering::Relaxed);
        let e = run_session(&c, &rx).err().unwrap_or_default();
        let was_up = connected();
        CONNECTED.store(false, Ordering::Relaxed);
        if was_up {
            GEN.fetch_add(1, Ordering::Relaxed); // widgets show "–" now
        }
        // A stream that lived a while was fine: start the backoff over.
        if t0.elapsed() > Duration::from_secs(60) {
            fails = 0;
        }
        if e.is_empty() || RECONNECT.swap(false, Ordering::Relaxed) {
            // settings changed (during the session or while connecting): try the new ones at once
            log::info!("zgw: settings changed, reconnecting");
            fails = 0;
            set_error("");
            continue;
        }
        // Only the first of a run of identical failures goes to the (flash) log.
        if was_up || fails == 0 || error() != e {
            log::warn!("zgw: {e}");
        }
        set_error(&e);
        let wait = if e.starts_with("Khoá API") { 60 } else { BACKOFF[fails.min(BACKOFF.len() - 1)] };
        fails += 1;
        for _ in 0..wait * 10 {
            if RECONNECT.load(Ordering::Relaxed) {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

pub fn start() {
    let (tx, rx) = sync_channel(4);
    let _ = TX.set(tx);
    crate::spawn_psram(c"zgw", 8192, 5, Some(0), move || task(rx));
}

/// Connection state for /api/status.
pub fn status_json() -> Value {
    json!({ "cfg": configured(), "up": connected(), "error": error(), "things": THINGS.lock().unwrap().len() })
}
