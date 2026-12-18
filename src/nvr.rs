//! Read / write the encoding of the NVR channel's sub-stream through Dahua's
//! `configManager.cgi`, so the panel only receives (and decodes) what the small screen needs.

use std::time::Duration;

use crate::config::Config;
use crate::http;

/// `Encode[ch].ExtraFormat[n]` for the configured channel/stream, or None for the main stream.
fn stream_key(c: &Config) -> Option<String> {
    if c.nvr_subtype == 0 {
        return None;
    }
    Some(format!(
        "Encode[{}].ExtraFormat[{}]",
        c.nvr_channel.max(1) - 1,
        c.nvr_subtype - 1
    ))
}

fn get(c: &Config, path: &str) -> Result<String, String> {
    if c.nvr_host.is_empty() {
        return Err("Chưa cấu hình đầu thu".into());
    }
    let port = if c.nvr_port != 0 { c.nvr_port } else { 80 };
    let cred = http::Credentials { user: &c.nvr_user, pass: &c.nvr_pass };
    let mut r = http::get(&c.nvr_host, port, path, &cred, Duration::from_secs(6), true)
        .map_err(|e| format!("Không kết nối được đầu thu ({e:?})"))?;
    let body = r.read_to_string(64 * 1024).map_err(|e| format!("Lỗi đọc: {e}"))?;
    match r.status {
        200 => Ok(body),
        401 => Err("Sai tài khoản/mật khẩu đầu thu".into()),
        s => Err(format!("Đầu thu trả lỗi HTTP {s}: {}", body.trim())),
    }
}

/// Current `Video.*` settings of the configured stream, one `key=value` per line.
pub fn read(c: &Config) -> Result<String, String> {
    let body = get(c, "/cgi-bin/configManager.cgi?action=getConfig&name=Encode")?;
    let key = match stream_key(c) {
        Some(k) => k,
        None => format!("Encode[{}].MainFormat[0]", c.nvr_channel.max(1) - 1),
    };
    let prefix = format!("table.{key}.Video.");
    let lines: Vec<&str> = body
        .lines()
        .filter_map(|l| l.trim().strip_prefix(&prefix))
        .collect();
    if lines.is_empty() {
        return Err(format!("Không thấy {key} trong cấu hình đầu thu"));
    }
    Ok(lines.join("\n"))
}

/// Write the sub-stream settings from the config (size, fps, bitrate, H.264 Baseline).
pub fn apply(c: &Config) -> Result<String, String> {
    let Some(key) = stream_key(c) else {
        return Err("Đang xem luồng chính: chỉ ghi được cho luồng phụ (để không làm giảm chất lượng ghi hình)".into());
    };
    if c.sub_w < 160 || c.sub_h < 120 || c.sub_fps == 0 || c.sub_kbps < 32 {
        return Err("Thông số luồng phụ không hợp lệ".into());
    }
    let v = format!("{key}.Video");
    let path = format!(
        "/cgi-bin/configManager.cgi?action=setConfig\
         &{v}.Compression=H.264&{v}.Profile=Baseline\
         &{v}.Width={}&{v}.Height={}&{v}.FPS={}&{v}.BitRate={}",
        c.sub_w, c.sub_h, c.sub_fps, c.sub_kbps
    );
    log::info!("NVR setConfig {path}");
    let body = get(c, &path)?;
    if body.trim() == "OK" {
        Ok(format!("Đã ghi {}x{} {} fps {} kbps H.264B", c.sub_w, c.sub_h, c.sub_fps, c.sub_kbps))
    } else {
        Err(format!("Đầu thu trả: {}", body.trim()))
    }
}

/// Channels of the NVR as (1-based channel, title), from the `ChannelTitle` config.
pub fn cameras(c: &Config) -> Result<Vec<(u8, String)>, String> {
    let body = get(c, "/cgi-bin/configManager.cgi?action=getConfig&name=ChannelTitle")?;
    // table.ChannelTitle[0].Name=Cổng trước
    let mut list: Vec<(u8, String)> = body
        .lines()
        .filter_map(|l| {
            let rest = l.trim().strip_prefix("table.ChannelTitle[")?;
            let (idx, rest) = rest.split_once(']')?;
            let name = rest.strip_prefix(".Name=")?;
            let ch = idx.parse::<u8>().ok()?.checked_add(1)?;
            Some((ch, name.trim().to_string()))
        })
        .collect();
    if list.is_empty() {
        return Err("Đầu thu không trả danh sách kênh".into());
    }
    list.sort_unstable_by_key(|(ch, _)| *ch);
    Ok(list)
}

/// Open a JPEG snapshot of channel `ch` (1-based); the caller streams the body.
/// `snapshot.cgi` first; some NVRs refuse it with 403 "Authorization Failed" (account without
/// the snapshot right, or the NVR forwarding it to a camera that rejects it) while the ONVIF
/// snapshot URL of the same box works, so that one is tried next.
pub fn snapshot(c: &Config, ch: u8) -> Result<http::Response, String> {
    if c.nvr_host.is_empty() {
        return Err("Chưa cấu hình đầu thu".into());
    }
    let port = if c.nvr_port != 0 { c.nvr_port } else { 80 };
    let cred = http::Credentials { user: &c.nvr_user, pass: &c.nvr_pass };
    let paths = [
        format!("/cgi-bin/snapshot.cgi?channel={ch}"),
        format!("/onvifsnapshot/media_service/snapshot?channel={ch}&subtype=0"),
    ];
    let mut first_err = String::new();
    for path in &paths {
        let mut r = http::get(&c.nvr_host, port, path, &cred, Duration::from_secs(8), true)
            .map_err(|e| format!("Không kết nối được đầu thu ({e:?})"))?;
        match r.status {
            200 => return Ok(r),
            401 => return Err("Sai tài khoản/mật khẩu đầu thu".into()),
            s => {
                let body = r.read_to_string(512).unwrap_or_default();
                log::warn!("snapshot {path}: HTTP {s}: {}", body.trim());
                if first_err.is_empty() {
                    first_err = if s == 403 {
                        format!(
                            "Đầu thu từ chối chụp ảnh (HTTP 403) dù đăng nhập đúng. Cấp quyền xem/chụp kênh cho tài khoản \"{}\" trên đầu thu, hoặc dùng tài khoản admin.",
                            c.nvr_user
                        )
                    } else {
                        format!("Đầu thu trả lỗi HTTP {s}: {}", body.trim())
                    };
                }
                if s != 403 && s != 404 {
                    break;
                }
            }
        }
    }
    Err(first_err)
}
