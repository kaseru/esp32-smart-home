//! HTTP server: config page, JSON API, door control and OTA upload.

use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

use base64::Engine;
use esp_idf_svc::http::server::{Configuration, EspHttpConnection, EspHttpServer, Request};
use embedded_svc::http::Headers;
use esp_idf_svc::http::Method;
use esp_idf_svc::io::{Read, Write};
use esp_idf_svc::ota::EspOta;
use esp_idf_svc::sys::*;
use serde_json::json;

use crate::{cam, config, net, nvr, sysmon, tune, tuya};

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

const PAGE: &str = include_str!("page.html");

/// Keys accepted by /api/tune.
const TUNE_KEYS: [&str; 7] = ["bl_level", "wifi_ps", "view_fps", "sub_w", "sub_h", "sub_fps", "sub_kbps"];

type Req<'a, 'b> = Request<&'a mut EspHttpConnection<'b>>;
type HResult = anyhow::Result<()>;

/// Basic auth (any user name, password = admin_pass). Sends the 401 itself when it fails.
fn authorized<'a, 'b>(req: Req<'a, 'b>) -> anyhow::Result<Option<Req<'a, 'b>>> {
    let pass = config::get().admin_pass;
    if pass.is_empty() {
        return Ok(Some(req));
    }
    let ok = req
        .header("Authorization")
        .and_then(|h| h.strip_prefix("Basic "))
        .and_then(|b| base64::engine::general_purpose::STANDARD.decode(b.trim()).ok())
        .and_then(|d| String::from_utf8(d).ok())
        .and_then(|s| s.split_once(':').map(|(_, p)| p == pass))
        .unwrap_or(false);
    if ok {
        return Ok(Some(req));
    }
    req.into_response(401, Some("Unauthorized"), &[("WWW-Authenticate", "Basic realm=\"nvr-panel\"")])?
        .write_all(b"auth required")?;
    Ok(None)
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
    json!({
        "version": env!("CARGO_PKG_VERSION"),
        "ip": net::ip(),
        "rssi": net::rssi(),
        "uptime": unsafe { esp_timer_get_time() } / 1_000_000,
        "heap_int": unsafe { heap_caps_get_free_size(MALLOC_CAP_INTERNAL) },
        "heap_psram": unsafe { heap_caps_get_free_size(MALLOC_CAP_SPIRAM) },
        "cam_state": st as u8,
        "cam": msg,
        "cam_fps": fps,
        "cpu0": m.cpu[0],
        "cpu1": m.cpu[1],
        "temp": if m.temp_c.is_nan() { -1.0 } else { m.temp_c },
        "heap_int_min": m.ram_min,
        "heap_int_total": m.ram_total,
        "heap_psram_total": m.psram_total,
        "bl_level": c.bl_level,
        "wifi_ps": c.wifi_ps,
        "wifi_ps_label": tune::wifi_ps_label(c.wifi_ps),
        "view_fps": c.view_fps,
        "tuya": tuya::connected(),
        "motor": tuya::motor(),
        "door": tuya::door() as u8,
    })
    .to_string()
}

fn ota(mut req: Req<'_, '_>) -> HResult {
    let total = req.content_len().unwrap_or(0) as usize;
    let mut ota = EspOta::new()?;
    let mut upd = match ota.initiate_update() {
        Ok(u) => u,
        Err(e) => return send(req, 500, "text/plain", format!("ota begin failed: {e}").as_bytes()),
    };
    log::info!("OTA {total} bytes");
    OTA_PROGRESS.store(0, Ordering::Relaxed);
    let mut buf = vec![0u8; 4096];
    let mut remaining = total;
    let mut err: Option<String> = None;
    while remaining > 0 {
        let n = match req.read(&mut buf[..remaining.min(4096)]) {
            Ok(0) => {
                err = Some("connection closed".into());
                break;
            }
            Ok(n) => n,
            Err(e) => {
                err = Some(format!("recv: {e:?}"));
                break;
            }
        };
        if let Err(e) = upd.write(&buf[..n]) {
            err = Some(format!("write: {e}"));
            break;
        }
        remaining -= n;
        OTA_PROGRESS.store((100 * (total - remaining) / total.max(1)) as i32, Ordering::Relaxed);
    }
    let res = match err {
        None if total > 0 => upd.complete().map_err(|e| e.to_string()),
        None => {
            let _ = upd.abort();
            Err("empty body".into())
        }
        Some(e) => {
            let _ = upd.abort();
            Err(e)
        }
    };
    OTA_PROGRESS.store(-1, Ordering::Relaxed);
    match res {
        Ok(()) => {
            send(req, 200, "text/plain", b"OTA OK, rebooting\n")?;
            request_reboot();
            Ok(())
        }
        Err(e) => {
            log::error!("OTA failed: {e}");
            send(req, 500, "text/plain", e.as_bytes())
        }
    }
}

pub fn start() -> anyhow::Result<EspHttpServer<'static>> {
    let mut s = EspHttpServer::new(&Configuration {
        stack_size: 10240,
        max_uri_handlers: 12,
        ..Default::default()
    })?;

    s.fn_handler("/", Method::Get, |req| -> HResult {
        let Some(req) = authorized(req)? else { return Ok(()) };
        send(req, 200, "text/html; charset=utf-8", PAGE.as_bytes())
    })?;

    s.fn_handler("/api/status", Method::Get, |req| -> HResult {
        send(req, 200, "application/json", status_json().as_bytes())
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
        let Ok(j) = serde_json::from_slice::<serde_json::Value>(&body) else {
            return send(req, 400, "text/plain", b"bad json");
        };
        let (n, ok) = config::apply_and_save(&j);
        cam::restart();
        let msg = if ok { "Đã lưu, thiết bị đang khởi động lại…" } else { "Lỗi lưu NVS" };
        send(req, 200, "text/plain; charset=utf-8", msg.as_bytes())?;
        log::info!("config: {n} keys applied, saved={ok}");
        if ok {
            request_reboot();
        }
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

    s.fn_handler("/ota", Method::Post, |req| -> HResult {
        let Some(req) = authorized(req)? else { return Ok(()) };
        ota(req)
    })?;

    s.fn_handler("/api/reboot", Method::Post, |req| -> HResult {
        let Some(req) = authorized(req)? else { return Ok(()) };
        send(req, 200, "text/plain", b"rebooting\n")?;
        request_reboot();
        Ok(())
    })?;

    // POST /api/door  body: open | stop | close
    s.fn_handler("/api/door", Method::Post, |req| -> HResult {
        let Some(mut req) = authorized(req)? else { return Ok(()) };
        let mut b = [0u8; 15];
        let n = req.read(&mut b).unwrap_or(0);
        if n == 0 {
            return send(req, 400, "text/plain", b"body");
        }
        let a = match &b[..n] {
            x if x.starts_with(b"open") => tuya::Action::Open,
            x if x.starts_with(b"stop") => tuya::Action::Stop,
            x if x.starts_with(b"close") => tuya::Action::Close,
            _ => return send(req, 400, "text/plain", b"open|stop|close"),
        };
        let msg: &[u8] = if tuya::send(a) { b"sent\n" } else { b"not connected\n" };
        send(req, 200, "text/plain", msg)
    })?;

    Ok(s)
}
