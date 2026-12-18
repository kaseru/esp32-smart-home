//! LAN printing (plans/LAN_PRINT_PLAN.md). The panel is only a relay: the web page uploads a PDF /
//! JPEG, the panel passes it on to the printer with IPP (HTTP port 631, what AirPrint / IPP Everywhere
//! printers speak) in 4 KB pieces, or raw on TCP 9100 as a fallback. Nothing is drawn or kept here.
//!
//! Internal RAM: no task of its own (runs on the web server's task), no static arrays, every buffer
//! is a heap Vec / String (> 16 B, so PSRAM: SPIRAM_MALLOC_ALWAYSINTERNAL=16), printer answers are
//! read piece by piece keeping only the few attributes used, the socket is closed when done.
//! Settings: NVS "app"/"printer".

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use esp_idf_svc::http::client::{Configuration, EspHttpConnection};
use esp_idf_svc::http::Method;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::config;

const NVS_KEY: &str = "printer";
/// A printer waking from deep sleep can take a while to answer.
const TIMEOUT: Duration = Duration::from_secs(20);
pub const IPP_PORT: u16 = 631;
pub const RAW_PORT: u16 = 9100;
const DEFAULT_PATH: &str = "/ipp/print";

// ---------------------------------------------------------------- settings

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Settings {
    /// IP or host name (".local" works through mDNS).
    pub host: String,
    pub port: u16,
    /// IPP resource, "/ipp/print" on most printers (unused on port 9100).
    #[serde(default)]
    pub path: String,
    /// Name shown on the page (from the search, or the printer's own name once asked).
    #[serde(default)]
    pub name: String,
}

impl Settings {
    /// "host", "host:port", "host/path", "host:port/path", with or without "ipp://" / "http://".
    pub fn parse_addr(addr: &str, name: &str) -> Result<Settings, String> {
        let a = addr.trim();
        let a = ["ipp://", "http://", "IPP://", "HTTP://"].iter().find_map(|p| a.strip_prefix(p)).unwrap_or(a);
        let (hp, path) = match a.find('/') {
            Some(i) => (&a[..i], &a[i..]),
            None => (a, ""),
        };
        let (host, port) = match hp.rsplit_once(':') {
            Some((h, p)) => (h, p.parse::<u16>().map_err(|_| format!("Cổng \"{p}\" không hợp lệ"))?),
            None => (hp, IPP_PORT),
        };
        if host.is_empty() || host.len() > 64 || !host.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b)) {
            return Err("Địa chỉ máy in không hợp lệ (vd 192.168.1.50 hoặc 192.168.1.50:631/ipp/print)".into());
        }
        if port == 0 || path.len() > 64 || path.bytes().any(|b| b <= b' ' || b == b'?' || b == b'#') {
            return Err("Địa chỉ máy in không hợp lệ".into());
        }
        let path = if path.is_empty() || path == "/" { DEFAULT_PATH.to_string() } else { path.to_string() };
        let name: String = name.trim().chars().take(48).collect();
        Ok(Settings { host: host.to_string(), port, path, name })
    }

    pub fn raw(&self) -> bool {
        self.port == RAW_PORT
    }

    /// As typed in the address box.
    pub fn addr(&self) -> String {
        if self.raw() {
            format!("{}:{}", self.host, self.port)
        } else {
            format!("{}:{}{}", self.host, self.port, self.path)
        }
    }

    fn http_url(&self) -> String {
        format!("http://{}:{}{}", self.host, self.port, self.path)
    }

    fn ipp_uri(&self) -> String {
        format!("ipp://{}:{}{}", self.host, self.port, self.path)
    }

    fn to_json(&self) -> Value {
        json!({ "addr": self.addr(), "host": self.host, "port": self.port, "path": self.path, "name": self.name, "raw": self.raw() })
    }
}

/// None = not loaded yet (read from NVS on first use, no work at boot).
static SETTINGS: Mutex<Option<Option<Settings>>> = Mutex::new(None);

/// The saved printer, None when none is set.
pub fn get() -> Option<Settings> {
    let mut g = SETTINGS.lock().unwrap();
    g.get_or_insert_with(|| config::load_str(NVS_KEY).and_then(|s| serde_json::from_str::<Settings>(&s).ok()).filter(|s| !s.host.is_empty()))
        .clone()
}

/// Save (Some) or forget (None) the printer.
pub fn set(s: Option<Settings>) -> Result<(), String> {
    let j = match &s {
        Some(s) => serde_json::to_string(s).map_err(|e| e.to_string())?,
        None => String::new(),
    };
    if !config::save_str(NVS_KEY, &j) {
        return Err("Lỗi lưu NVS".into());
    }
    log::info!("printer: {}", s.as_ref().map_or("none".to_string(), |s| s.addr()));
    *SETTINGS.lock().unwrap() = Some(s);
    Ok(())
}

// ---------------------------------------------------------------- IPP encoding (RFC 8010)

const TAG_OPERATION: u8 = 0x01;
const TAG_JOB: u8 = 0x02;
const TAG_END: u8 = 0x03;
const V_INTEGER: u8 = 0x21;
const V_ENUM: u8 = 0x23;
const V_RESOLUTION: u8 = 0x32;
const V_TEXT_LANG: u8 = 0x35;
const V_NAME_LANG: u8 = 0x36;
const V_NAME: u8 = 0x42;
const V_KEYWORD: u8 = 0x44;
const V_URI: u8 = 0x45;
const V_CHARSET: u8 = 0x47;
const V_LANGUAGE: u8 = 0x48;
const V_MIME: u8 = 0x49;

const OP_PRINT_JOB: u16 = 0x0002;
const OP_GET_PRINTER_ATTRIBUTES: u16 = 0x000B;

/// Request being built (heap, so PSRAM).
struct Ipp(Vec<u8>);

impl Ipp {
    /// Header + operation group with the attributes every request needs.
    fn new(op: u16, uri: &str) -> Ipp {
        let mut v = Vec::with_capacity(512);
        v.extend_from_slice(&[2, 0]); // IPP 2.0
        v.extend_from_slice(&op.to_be_bytes());
        v.extend_from_slice(&(unsafe { esp_idf_svc::sys::esp_random() } & 0x7fff_ffff).max(1).to_be_bytes());
        v.push(TAG_OPERATION);
        let mut r = Ipp(v);
        r.attr(V_CHARSET, "attributes-charset", "utf-8");
        r.attr(V_LANGUAGE, "attributes-natural-language", "en");
        r.attr(V_URI, "printer-uri", uri);
        r.attr(V_NAME, "requesting-user-name", "domus");
        r
    }

    fn attr(&mut self, tag: u8, name: &str, val: &str) -> &mut Ipp {
        self.0.push(tag);
        self.0.extend_from_slice(&(name.len() as u16).to_be_bytes());
        self.0.extend_from_slice(name.as_bytes());
        self.0.extend_from_slice(&(val.len() as u16).to_be_bytes());
        self.0.extend_from_slice(val.as_bytes());
        self
    }

    /// Another value of the attribute just added (1setOf).
    fn more(&mut self, tag: u8, val: &str) -> &mut Ipp {
        self.attr(tag, "", val)
    }

    fn group(&mut self, tag: u8) -> &mut Ipp {
        self.0.push(tag);
        self
    }

    fn end(mut self) -> Vec<u8> {
        self.0.push(TAG_END);
        self.0
    }
}

/// `s` cut to at most `max` bytes on a character boundary.
fn clip(s: &str, max: usize) -> &str {
    let mut end = s.len().min(max);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

// ---------------------------------------------------------------- IPP answer, read piece by piece

/// What we keep of an answer: status + the wanted attributes (values as text; integers / enums in decimal).
#[derive(Default)]
struct Reply {
    status: u16,
    attrs: Vec<(String, Vec<String>)>,
}

impl Reply {
    fn all(&self, name: &str) -> &[String] {
        self.attrs.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_slice()).unwrap_or(&[])
    }
    fn one(&self, name: &str) -> &str {
        self.all(name).first().map(String::as_str).unwrap_or("")
    }
}

/// Reads exactly what is asked from the HTTP answer (heap buffer, never the whole answer).
struct Body<'a> {
    c: &'a mut EspHttpConnection,
    /// Bytes still allowed to read (guards against an endless answer).
    left: usize,
}

impl Body<'_> {
    /// Fill `buf`; Ok(false) when the answer ended before the first byte.
    fn fill(&mut self, buf: &mut [u8]) -> Result<bool, String> {
        let mut got = 0;
        while got < buf.len() {
            if self.left == 0 {
                return Err("Trả lời của máy in quá dài".into());
            }
            let want = (buf.len() - got).min(self.left);
            let n = self.c.read(&mut buf[got..got + want]).map_err(|e| format!("Mất kết nối với máy in khi đọc trả lời ({e})"))?;
            if n == 0 {
                if got == 0 {
                    return Ok(false);
                }
                return Err("Máy in trả lời thiếu".into());
            }
            got += n;
            self.left -= n;
        }
        Ok(true)
    }

    fn exact(&mut self, buf: &mut [u8]) -> Result<(), String> {
        if self.fill(buf)? {
            Ok(())
        } else {
            Err("Máy in trả lời thiếu".into())
        }
    }

    fn u16(&mut self) -> Result<u16, String> {
        let mut b = [0u8; 2];
        self.exact(&mut b)?;
        Ok(u16::from_be_bytes(b))
    }

    fn bytes(&mut self, n: usize) -> Result<Vec<u8>, String> {
        let mut v = vec![0u8; n];
        self.exact(&mut v)?;
        Ok(v)
    }

    /// Skip `n` bytes through a small heap buffer.
    fn skip(&mut self, mut n: usize) -> Result<(), String> {
        let mut b = vec![0u8; n.min(256)];
        while n > 0 {
            let k = n.min(b.len());
            self.exact(&mut b[..k])?;
            n -= k;
        }
        Ok(())
    }
}

/// Text of one value, None for value types we don't use.
fn value_text(tag: u8, v: &[u8]) -> Option<String> {
    match tag {
        // resolution: x, y (i32), units (3 = dpi, 4 = dots per cm) -> "300x300" in dpi
        V_RESOLUTION if v.len() == 9 => {
            let (x, y) = (i32::from_be_bytes([v[0], v[1], v[2], v[3]]), i32::from_be_bytes([v[4], v[5], v[6], v[7]]));
            let k = if v[8] == 4 { 2.54 } else { 1.0 };
            Some(format!("{}x{}", (x as f32 * k).round() as i32, (y as f32 * k).round() as i32))
        }
        V_INTEGER | V_ENUM if v.len() == 4 => Some(i32::from_be_bytes([v[0], v[1], v[2], v[3]]).to_string()),
        0x41..=0x49 => Some(String::from_utf8_lossy(v).into_owned()),
        // with-language: u16 language length, language, u16 text length, text
        V_TEXT_LANG | V_NAME_LANG if v.len() >= 4 => {
            let l = u16::from_be_bytes([v[0], v[1]]) as usize;
            let t = v.get(l + 4..)?;
            Some(String::from_utf8_lossy(t).into_owned())
        }
        _ => None,
    }
}

/// Parse an IPP answer, keeping only the attributes named in `want`.
fn read_reply(c: &mut EspHttpConnection, want: &[&str]) -> Result<Reply, String> {
    let mut b = Body { c, left: 256 * 1024 };
    let mut head = [0u8; 8];
    if !b.fill(&mut head)? {
        return Err("Máy in không trả lời gì".into());
    }
    let mut r = Reply { status: u16::from_be_bytes([head[2], head[3]]), attrs: Vec::new() };
    let mut cur: Option<usize> = None; // index in r.attrs of the attribute being read, None = skipping it
    loop {
        let mut tag = [0u8; 1];
        if !b.fill(&mut tag)? {
            break; // no end tag: take what came
        }
        let tag = tag[0];
        if tag == TAG_END {
            break;
        }
        if tag < 0x10 {
            cur = None; // next group
            continue;
        }
        let nl = b.u16()? as usize;
        if nl > 0 {
            if nl > 128 {
                b.skip(nl)?;
                cur = None;
            } else {
                let name = String::from_utf8_lossy(&b.bytes(nl)?).into_owned();
                cur = if want.contains(&name.as_str()) {
                    r.attrs.push((name, Vec::new()));
                    Some(r.attrs.len() - 1)
                } else {
                    None
                };
            }
        }
        let vl = b.u16()? as usize;
        match cur {
            Some(i) if vl <= 1024 && r.attrs[i].1.len() < 64 => {
                let v = b.bytes(vl)?;
                if let Some(t) = value_text(tag, &v) {
                    r.attrs[i].1.push(t);
                }
            }
            _ => b.skip(vl)?,
        }
    }
    Ok(r)
}

// ---------------------------------------------------------------- IPP over HTTP

fn new_conn() -> Result<EspHttpConnection, String> {
    EspHttpConnection::new(&Configuration {
        timeout: Some(TIMEOUT),
        buffer_size: Some(1024),
        buffer_size_tx: Some(512),
        ..Default::default()
    })
    .map_err(|e| format!("Không tạo được kết nối ({e})"))
}

/// `EspHttpConnection::write_all` loops for ever when the printer stops reading: on a send timeout
/// esp_http_client_write returns 0 bytes, not an error. Here 0 = timed out (after TIMEOUT) = error,
/// so a stuck printer ends the print instead of holding the upload (and with it the Wi-Fi receive
/// buffers its unread data sits in: the whole panel lost the network) until a reboot.
fn write_all(c: &mut EspHttpConnection, mut b: &[u8]) -> Result<(), esp_idf_svc::sys::EspError> {
    while !b.is_empty() {
        match c.write(b)? {
            0 => return Err(esp_idf_svc::sys::EspError::from_infallible::<{ esp_idf_svc::sys::ESP_ERR_TIMEOUT }>()),
            n => b = &b[n..],
        }
    }
    Ok(())
}

fn neterr(s: &Settings, what: &str, e: esp_idf_svc::sys::EspError) -> String {
    format!("Không kết nối được máy in {} ({what}: {e}). Máy in đã bật và cùng mạng chưa?", s.host)
}

/// Meaning of an HTTP status from the printer, None = 200.
fn http_error(status: u16) -> Option<String> {
    match status {
        200 => None,
        401 | 403 => Some("Máy in đòi đăng nhập để in qua mạng (tắt yêu cầu này trong trang quản trị của máy in)".into()),
        404 => Some("Sai đường dẫn máy in (thường là /ipp/print)".into()),
        426 => Some("Máy in chỉ nhận kết nối mã hoá (IPPS), panel chưa hỗ trợ: bật lại IPP thường trong trang quản trị của máy in".into()),
        s => Some(format!("Máy in trả lời lỗi HTTP {s}")),
    }
}

/// Meaning of an IPP status code (>= 0x0400 = error).
fn ipp_error(status: u16, msg: &str) -> String {
    let t = match status {
        0x0400 => "Máy in không hiểu lệnh",
        0x0401 | 0x0403 => "Máy in từ chối lệnh in",
        0x0402 => "Máy in đòi đăng nhập để in qua mạng",
        0x0406 => "Sai đường dẫn máy in",
        0x040A => "Máy in không nhận định dạng file này",
        0x040B => "Máy in không nhận tuỳ chọn in (1 / 2 mặt)",
        0x0506 => "Máy in đang không nhận lệnh in",
        0x0507 => "Máy in đang bận, thử lại sau",
        _ => "",
    };
    let t = if t.is_empty() { format!("Máy in báo lỗi 0x{status:04x}") } else { t.to_string() };
    if msg.is_empty() {
        t
    } else {
        format!("{t} ({msg})")
    }
}

// ---------------------------------------------------------------- printer info

const INFO_ATTRS: [&str; 13] = [
    "printer-name",
    "printer-make-and-model",
    "printer-info",
    "printer-state",
    "printer-state-reasons",
    "printer-state-message",
    "document-format-supported",
    "sides-supported",
    "sides-default",
    // for printers that only take raster pages (the page draws them in the browser)
    "pwg-raster-document-resolution-supported",
    "pwg-raster-document-type-supported",
    "pwg-raster-document-sheet-back",
    "media-default",
];

/// What the page shows about the printer.
#[derive(Default)]
pub struct Info {
    pub name: String,
    /// 3 idle, 4 printing, 5 stopped (IPP printer-state), 0 = unknown (raw port).
    pub state: u8,
    /// Vietnamese text of the problems the printer reports (out of paper, jam...).
    pub problems: Vec<String>,
    pub formats: Vec<String>,
    pub duplex: bool,
    /// The printer prints 2-sided unless told otherwise.
    pub duplex_default: bool,
    /// PWG raster: resolutions ("300x300", dpi), color types ("sgray_8"...), how 2-sided back pages are
    /// laid out ("normal", "rotated", "flipped", "manual-tumble"); empty when the printer doesn't say.
    pub pwg_res: Vec<String>,
    pub pwg_types: Vec<String>,
    pub pwg_back: String,
    /// Paper size the printer uses by default (PWG name, e.g. "iso_a4_210x297mm").
    pub media: String,
}

impl Info {
    fn to_json(&self) -> Value {
        json!({ "name": self.name, "state": self.state, "problems": self.problems, "formats": self.formats,
                "duplex": self.duplex, "duplex_default": self.duplex_default,
                "pwg": { "res": self.pwg_res, "types": self.pwg_types, "back": self.pwg_back }, "media": self.media })
    }

    /// The printer takes this MIME type (an empty list = it didn't say, let it try).
    /// "application/octet-stream" (auto-detect) only counts when the printer names nothing else: raster-only
    /// printers (HP M211dw: PCLm, PWG raster, URF + octet-stream) list it too and then refuse a PDF.
    pub fn takes(&self, mime: &str) -> bool {
        const ANY: &str = "application/octet-stream";
        self.formats.iter().any(|f| f.eq_ignore_ascii_case(mime)) || self.formats.iter().all(|f| f.eq_ignore_ascii_case(ANY))
    }
}

/// Vietnamese for an IPP printer-state-reasons keyword, None = nothing worth showing.
fn reason_text(r: &str) -> Option<String> {
    let base = r.trim_end_matches("-error").trim_end_matches("-warning").trim_end_matches("-report");
    let t = match base {
        "none" | "" => return None,
        "media-empty" | "media-needed" => "Hết giấy",
        "media-jam" => "Kẹt giấy",
        "door-open" | "cover-open" | "interlock-open" => "Đang mở nắp máy in",
        "toner-low" | "marker-supply-low" => "Sắp hết mực",
        "toner-empty" | "marker-supply-empty" => "Hết mực",
        "offline" | "shutdown" => "Máy in đang ngoại tuyến",
        "paused" => "Máy in đang tạm dừng",
        "output-area-full" => "Khay giấy ra đã đầy",
        "media-low" => "Sắp hết giấy",
        // reports and things that don't stop printing
        _ if r.ends_with("-report") => return None,
        _ => return Some(format!("Máy in báo: {r}")),
    };
    Some(t.to_string())
}

/// Ask the printer for its name, state, formats and 2-sided printing (IPP Get-Printer-Attributes).
pub fn query(s: &Settings) -> Result<Info, String> {
    if s.raw() {
        // port 9100 has nothing to ask: just check that it accepts a connection
        let addr = std::net::ToSocketAddrs::to_socket_addrs(&(s.host.as_str(), s.port))
            .ok()
            .and_then(|mut a| a.next())
            .ok_or_else(|| format!("Không tìm thấy máy in {}", s.host))?;
        std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(5))
            .map_err(|e| format!("Không kết nối được máy in {}:{} ({e}). Máy in đã bật và cùng mạng chưa?", s.host, s.port))?;
        return Ok(Info { name: s.name.clone(), ..Default::default() });
    }
    let mut req = Ipp::new(OP_GET_PRINTER_ATTRIBUTES, &s.ipp_uri());
    req.attr(V_KEYWORD, "requested-attributes", INFO_ATTRS[0]);
    for a in &INFO_ATTRS[1..] {
        req.more(V_KEYWORD, a);
    }
    let body = req.end();
    let mut c = new_conn()?;
    let len = body.len().to_string();
    c.initiate_request(Method::Post, &s.http_url(), &[("Content-Type", "application/ipp"), ("Content-Length", &len)])
        .map_err(|e| neterr(s, "mở", e))?;
    write_all(&mut c, &body).map_err(|e| neterr(s, "gửi", e))?;
    drop(body);
    c.initiate_response().map_err(|e| neterr(s, "chờ trả lời", e))?;
    if let Some(e) = http_error(c.status()) {
        return Err(e);
    }
    let r = read_reply(&mut c, &INFO_ATTRS)?;
    if r.status >= 0x0400 {
        return Err(ipp_error(r.status, r.one("status-message")));
    }
    let name = [r.one("printer-info"), r.one("printer-make-and-model"), r.one("printer-name")]
        .into_iter()
        .find(|n| !n.is_empty())
        .unwrap_or("")
        .to_string();
    let mut problems: Vec<String> = r.all("printer-state-reasons").iter().filter_map(|x| reason_text(x)).collect();
    problems.dedup();
    let sides = r.all("sides-supported");
    Ok(Info {
        name,
        state: r.one("printer-state").parse().unwrap_or(0),
        problems,
        formats: r.all("document-format-supported").to_vec(),
        duplex: sides.iter().any(|x| x == "two-sided-long-edge"),
        duplex_default: r.one("sides-default").starts_with("two-sided"),
        pwg_res: r.all("pwg-raster-document-resolution-supported").to_vec(),
        pwg_types: r.all("pwg-raster-document-type-supported").to_vec(),
        pwg_back: r.one("pwg-raster-document-sheet-back").to_string(),
        media: r.one("media-default").to_string(),
    })
}

// ---------------------------------------------------------------- printing

/// Biggest upload accepted: a file is at most 50 MB (checked by the page), the raster pages the page draws
/// for printers without PDF (~0.3-1 MB a text page at 300 dpi) can be bigger. Comes in pieces of CHUNK.
pub const MAX_SIZE: usize = 200 * 1024 * 1024;
/// File types the page sends (it turns other images into JPEG, or everything into PWG raster pages for
/// printers that take nothing else; refuses the rest).
const MIMES: [&str; 4] = ["application/pdf", "image/jpeg", "image/png", "image/pwg-raster"];
/// Prints kept for the page.
const HISTORY_LEN: usize = 10;

/// One print at a time (one socket to the printer, one upload).
static BUSY: AtomicBool = AtomicBool::new(false);

/// Clears BUSY when the print ends, whatever the outcome.
pub struct Busy(());

impl Drop for Busy {
    fn drop(&mut self) {
        BUSY.store(false, Ordering::Release);
    }
}

/// What the page asks to print (from the query string of POST /api/print).
pub struct Job {
    pub name: String,
    pub mime: String,
    /// 1 or 2 (2 = two-sided, long edge).
    pub sides: u8,
    /// Counted by the browser, 0 = unknown (only shown in the history).
    pub pages: u32,
    pub size: usize,
}

struct Done {
    /// Vietnam time (seconds since 1970), 0 = clock not set yet.
    at: i64,
    name: String,
    size: usize,
    pages: u32,
    sides: u8,
    ok: bool,
    msg: String,
}

static HISTORY: Mutex<Vec<Done>> = Mutex::new(Vec::new());

fn history_json() -> Value {
    let h = HISTORY.lock().unwrap();
    Value::Array(
        h.iter()
            .rev()
            .map(|d| json!({ "at": d.at, "name": d.name, "size": d.size, "pages": d.pages, "sides": d.sides, "ok": d.ok, "msg": d.msg }))
            .collect(),
    )
}

/// Checks that need no network, done before anything is received. Ok = BUSY taken + the printer settings.
fn check(j: &Job) -> Result<(Busy, Settings), (u16, String)> {
    let Some(s) = get() else {
        return Err((409, "Chưa cài máy in".into()));
    };
    if j.size == 0 {
        return Err((400, "File rỗng".into()));
    }
    if j.size > MAX_SIZE {
        return Err((413, format!("File lớn quá (tối đa {} MB)", MAX_SIZE / 1024 / 1024)));
    }
    if !MIMES.contains(&j.mime.as_str()) {
        return Err((415, "Chỉ in được PDF và ảnh JPG / PNG. File Word, Excel... hãy lưu thành PDF rồi in".into()));
    }
    if !(1..=2).contains(&j.sides) {
        return Err((400, "Mặt in không hợp lệ".into()));
    }
    if s.raw() && j.mime != "application/pdf" {
        return Err((415, "Qua cổng 9100 chỉ gửi được PDF".into()));
    }
    if s.raw() && j.sides == 2 {
        return Err((400, "Qua cổng 9100 không chọn được in 2 mặt".into()));
    }
    if BUSY.swap(true, Ordering::Acquire) {
        return Err((409, "Đang in file khác, chờ xong rồi in tiếp".into()));
    }
    Ok((Busy(()), s))
}

// ---------------------------------------------------------------- print task (upload in pieces)
//
// The page sends the file in pieces of at most CHUNK bytes. The web server reads each piece whole into PSRAM
// and hands it to the print task, which writes it to the printer at the printer's pace; the web server
// answers at once and stays free for the rest of the page (it used to wait for the printer, up to 16 s
// measured). The page asks GET /api/print/state for when the next piece may come: at most PIECES are held
// (one being written, the rest waiting), so no upload ever waits unread in the Wi-Fi receive buffers (that
// took the camera and everything else off the network). Any file size, one print job, one connection.
// Pieces stay small: a 256 KB piece let the browser push a whole 64 KB TCP window at once, the 64 Wi-Fi
// receive buffers ran out, frames were dropped for every connection and TCP backed off for up to 30 s
// (web stuck, camera down to 1 fps). 32 KB pieces: no piece over 1 s, the job was faster too.
// The print task asks the printer, connects, writes, reads the answer, then ends; its 8 KB stack is in PSRAM
// (network only, no flash writes) and exists only during a print.

/// Largest piece of a print upload.
pub const CHUNK: usize = 32 * 1024;
/// Pieces held at once (written + waiting), PSRAM.
const PIECES: usize = 4;
/// A print the page stopped sending is dropped after this (the printer drops the half job).
const IDLE: Duration = Duration::from_secs(60);

enum Conn {
    Ipp(EspHttpConnection),
    Raw(std::net::TcpStream),
}

/// What the web server and the print task share; locked only briefly, never across network I/O.
struct Ctl {
    name: String,
    size: usize,
    /// Bytes handed to the print task / written to the printer.
    accepted: usize,
    sent: usize,
    /// Connected to the printer, pieces may come.
    open: bool,
    /// Pieces handed over and not written yet.
    pending: usize,
    cancel: bool,
    /// Set when the print task ended.
    result: Option<Result<String, String>>,
    tx: Option<std::sync::mpsc::SyncSender<Vec<u8>>>,
}

static CTL: Mutex<Option<Ctl>> = Mutex::new(None);

fn record(j: &Job, res: &Result<String, String>) {
    log::info!(
        "print: {} ({} B, {} trang, {} mặt) -> {}",
        j.name,
        j.size,
        j.pages,
        j.sides,
        match res {
            Ok(m) => m.as_str(),
            Err(e) => e.as_str(),
        }
    );
    let mut h = HISTORY.lock().unwrap();
    if h.len() >= HISTORY_LEN {
        h.remove(0);
    }
    h.push(Done {
        at: crate::rules::local_now().unwrap_or(0),
        name: j.name.chars().take(80).collect(),
        size: j.size,
        pages: j.pages,
        sides: j.sides,
        ok: res.is_ok(),
        msg: match res {
            Ok(m) => m.clone(),
            Err(e) => e.clone(),
        },
    });
}

fn ctl<R>(f: impl FnOnce(&mut Ctl) -> R) -> Option<R> {
    CTL.lock().unwrap().as_mut().map(f)
}

/// Start a print: quick checks here (the answer comes at once), the rest in the print task.
pub fn start(j: Job) -> Result<(), (u16, String)> {
    let (busy, s) = check(&j)?;
    let (tx, rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(PIECES);
    *CTL.lock().unwrap() = Some(Ctl {
        name: j.name.clone(),
        size: j.size,
        accepted: 0,
        sent: 0,
        open: false,
        pending: 0,
        cancel: false,
        result: None,
        tx: Some(tx),
    });
    crate::spawn_psram(c"print", 8192, 4, None, move || {
        let res = run(&j, &s, rx);
        record(&j, &res);
        ctl(|c| {
            c.result = Some(res);
            c.open = false;
            c.tx = None;
        });
        drop(busy);
    });
    Ok(())
}

/// The print task: ask the printer, connect, write the pieces as they come, read the answer.
fn run(j: &Job, s: &Settings, rx: std::sync::mpsc::Receiver<Vec<u8>>) -> Result<String, String> {
    let mut conn = if s.raw() {
        let fail = |e: std::io::Error| format!("Không kết nối được máy in {}:{} ({e}). Máy in đã bật và cùng mạng chưa?", s.host, s.port);
        let addr = std::net::ToSocketAddrs::to_socket_addrs(&(s.host.as_str(), s.port))
            .map_err(fail)?
            .next()
            .ok_or_else(|| format!("Không tìm thấy máy in {}", s.host))?;
        let sock = std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(5)).map_err(fail)?;
        sock.set_write_timeout(Some(TIMEOUT)).map_err(fail)?;
        Conn::Raw(sock)
    } else {
        let info = query(s)?;
        if !info.takes(&j.mime) {
            return Err(format!("Máy in không nhận {}", if j.mime == "application/pdf" { "PDF" } else { "loại ảnh này" }));
        }
        if j.sides == 2 && !info.duplex {
            return Err("Máy in này không in được 2 mặt".into());
        }
        let mut req = Ipp::new(OP_PRINT_JOB, &s.ipp_uri());
        req.attr(V_NAME, "job-name", clip(&j.name, 200));
        req.attr(V_MIME, "document-format", &j.mime);
        if info.duplex {
            // only told to printers that know the attribute; the others print 1-sided anyway
            req.group(TAG_JOB);
            req.attr(V_KEYWORD, "sides", if j.sides == 2 { "two-sided-long-edge" } else { "one-sided" });
        }
        let head = req.end();
        let mut c = new_conn()?;
        let len = (head.len() + j.size).to_string();
        c.initiate_request(Method::Post, &s.http_url(), &[("Content-Type", "application/ipp"), ("Content-Length", &len)])
            .map_err(|e| neterr(s, "mở", e))?;
        write_all(&mut c, &head).map_err(|e| neterr(s, "gửi", e))?;
        Conn::Ipp(c)
    };
    ctl(|c| c.open = true);
    let mut sent = 0;
    let mut idle = std::time::Instant::now();
    while sent < j.size {
        if ctl(|c| c.cancel).unwrap_or(true) {
            return Err("Đã huỷ khi đang gửi".into());
        }
        let piece = match rx.recv_timeout(Duration::from_secs(1)) {
            Ok(p) => p,
            Err(_) if idle.elapsed() < IDLE => continue,
            Err(_) => return Err("Trình duyệt ngừng gửi giữa chừng, máy in bỏ lệnh in này".into()),
        };
        let wrote = match &mut conn {
            Conn::Ipp(c) => write_all(c, &piece).map_err(|e| neterr(s, "gửi file", e)),
            Conn::Raw(sock) => std::io::Write::write_all(sock, &piece).map_err(|e| format!("Máy in ngắt kết nối khi đang gửi ({e})")),
        };
        if let Err(e) = wrote {
            // the printer may have stopped reading because it refused the job: its answer says why
            return Err(match &mut conn {
                Conn::Ipp(c) => ipp_refusal(c, e),
                Conn::Raw(_) => e,
            });
        }
        sent += piece.len();
        idle = std::time::Instant::now();
        drop(piece);
        ctl(|c| {
            c.sent = sent;
            c.pending -= 1;
        });
    }
    match &mut conn {
        Conn::Ipp(c) => ipp_answer(c, s),
        Conn::Raw(sock) => {
            // closing the socket tells the printer the job is complete
            let _ = sock.shutdown(std::net::Shutdown::Write);
            Ok("Đã gửi tới máy in (cổng 9100)".into())
        }
    }
}

/// Bytes the next piece must start at, or why no piece may come now: Err((status, reason));
/// Err((503, _)) = not yet (the page asks /api/print/state first).
pub fn next_off() -> Result<usize, (u16, String)> {
    ctl(|c| {
        if let Some(Err(e)) = &c.result {
            Err((502, e.clone()))
        } else if c.result.is_some() || c.accepted >= c.size {
            Err((409, "Đã nhận đủ file".into()))
        } else if !c.open || c.pending >= PIECES {
            Err((503, "Chưa nhận thêm được, chờ chút".into()))
        } else {
            Ok(c.accepted)
        }
    })
    .unwrap_or_else(|| Err((409, "Không có lệnh in nào đang gửi, hãy bấm In lại".into())))
}

/// Hand a piece read by the web server to the print task (checked with next_off just before).
pub fn data(off: usize, piece: Vec<u8>) -> Result<(), (u16, String)> {
    let mut g = CTL.lock().unwrap();
    let Some(c) = g.as_mut() else {
        return Err((409, "Không có lệnh in nào đang gửi, hãy bấm In lại".into()));
    };
    if off != c.accepted || piece.is_empty() || c.accepted + piece.len() > c.size {
        return Err((400, format!("Phần gửi lệch: panel đang chờ byte {}, nhận {} byte từ byte {off}", c.accepted, piece.len())));
    }
    let n = piece.len();
    match c.tx.as_ref().map(|tx| tx.try_send(piece)) {
        Some(Ok(())) => {
            c.accepted += n;
            c.pending += 1;
            Ok(())
        }
        _ => Err((503, "Chưa nhận thêm được, chờ chút".into())),
    }
}

/// For GET /api/print/state: progress of the current (or last) print.
pub fn state_json() -> Value {
    let g = CTL.lock().unwrap();
    let Some(c) = g.as_ref() else {
        return json!({ "active": false });
    };
    let ready = c.open && c.result.is_none() && c.pending < PIECES && c.accepted < c.size;
    let (done, error) = match &c.result {
        Some(Ok(m)) => (Value::from(m.as_str()), Value::Null),
        Some(Err(e)) => (Value::Null, Value::from(e.as_str())),
        None => (Value::Null, Value::Null),
    };
    json!({ "active": c.result.is_none(), "name": c.name, "size": c.size, "open": c.open, "ready": ready,
            "accepted": c.accepted, "sent": c.sent, "done": done, "error": error })
}

/// The page gave up: the print task drops the print (the printer drops the half job).
pub fn cancel() {
    ctl(|c| c.cancel = true);
}

/// Writing stopped with `e`: the printer's answer, if it sent one, says why.
fn ipp_refusal(c: &mut EspHttpConnection, e: String) -> String {
    if c.initiate_response().is_err() || c.status() != 200 {
        return e;
    }
    match read_reply(c, &["status-message"]) {
        Ok(r) if r.status >= 0x0400 => ipp_error(r.status, r.one("status-message")),
        _ => e,
    }
}

/// The printer's answer once the whole file went.
fn ipp_answer(c: &mut EspHttpConnection, s: &Settings) -> Result<String, String> {
    c.initiate_response().map_err(|e| neterr(s, "chờ trả lời", e))?;
    if let Some(e) = http_error(c.status()) {
        return Err(e);
    }
    let r = read_reply(c, &["job-id", "status-message"])?;
    if r.status >= 0x0400 {
        return Err(ipp_error(r.status, r.one("status-message")));
    }
    Ok(match r.one("job-id") {
        "" => "Máy in đã nhận".to_string(),
        id => format!("Máy in đã nhận (job {id})"),
    })
}

/// %XX-decoding of a query value (file names come through encodeURIComponent).
pub fn pct_decode(v: &str) -> String {
    let b = v.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
        match (b[i], b.get(i + 1).copied().and_then(hex), b.get(i + 2).copied().and_then(hex)) {
            (b'%', Some(h), Some(l)) => {
                out.push(h << 4 | l);
                i += 3;
            }
            (c, _, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

// ---------------------------------------------------------------- search (mDNS)

/// C string from the mDNS library ("" for NULL).
unsafe fn c_text(p: *const core::ffi::c_char) -> String {
    if p.is_null() {
        String::new()
    } else {
        core::ffi::CStr::from_ptr(p).to_string_lossy().into_owned()
    }
}

/// IPP printers announcing themselves on the LAN (`_ipp._tcp`, ~3 s): [{"name", "addr"}], addr ready
/// for the address box (IPv4:port/rp). Uses the mDNS service already running (memory in PSRAM).
pub fn find() -> Result<Value, String> {
    use esp_idf_svc::sys::{mdns_query_ptr, mdns_query_results_free, mdns_result_t, EspError};
    let mut res: *mut mdns_result_t = core::ptr::null_mut();
    let err = unsafe { mdns_query_ptr(c"_ipp".as_ptr(), c"_tcp".as_ptr(), 3000, 10, &mut res) };
    EspError::convert(err).map_err(|e| format!("Không dò được mạng ({e})"))?;
    let mut out: Vec<Value> = Vec::new();
    let mut r = res;
    while !r.is_null() {
        let x = unsafe { &*r };
        r = x.next;
        // first IPv4 address of the answer
        let mut ip = None;
        let mut a = x.addr;
        while !a.is_null() {
            let ad = unsafe { &*a };
            if ad.addr.type_ == 0 {
                // ESP_IPADDR_TYPE_V4; stored in network order
                ip = Some(std::net::Ipv4Addr::from(unsafe { ad.addr.u_addr.ip4.addr }.to_le_bytes()));
                break;
            }
            a = ad.next;
        }
        let Some(ip) = ip else { continue };
        // TXT "rp" = resource path ("ipp/print"), "ty" = make and model
        let (mut rp, mut ty) = (String::new(), String::new());
        for i in 0..x.txt_count {
            let t = unsafe { &*x.txt.add(i) };
            let key = unsafe { c_text(t.key) };
            let val = if t.value.is_null() {
                String::new()
            } else if x.txt_value_len.is_null() {
                unsafe { c_text(t.value) }
            } else {
                let n = unsafe { *x.txt_value_len.add(i) } as usize;
                String::from_utf8_lossy(unsafe { core::slice::from_raw_parts(t.value as *const u8, n) }).into_owned()
            };
            match key.to_ascii_lowercase().as_str() {
                "rp" => rp = val,
                "ty" => ty = val,
                _ => {}
            }
        }
        let path = if rp.is_empty() { DEFAULT_PATH.to_string() } else { format!("/{}", rp.trim_start_matches('/')) };
        let addr = format!("{ip}:{}{path}", if x.port == 0 { IPP_PORT } else { x.port });
        if out.iter().any(|v| v["addr"] == addr.as_str()) {
            continue; // same printer answered on several interfaces
        }
        let inst = unsafe { c_text(x.instance_name) };
        let name = if inst.is_empty() { ty.clone() } else { inst };
        out.push(json!({ "name": if name.is_empty() { ip.to_string() } else { name }, "model": ty, "addr": addr }));
    }
    if !res.is_null() {
        unsafe { mdns_query_results_free(res) };
    }
    Ok(Value::Array(out))
}

// ---------------------------------------------------------------- web page

/// GET /api/printer: settings + the printer asked now (null when none is set).
pub fn status_json() -> Value {
    let Some(s) = get() else {
        return json!({ "printer": null, "info": null, "error": null, "busy": false, "history": history_json() });
    };
    let (info, err) = match query(&s) {
        Ok(i) => (i.to_json(), Value::Null),
        Err(e) => (Value::Null, json!(e)),
    };
    json!({ "printer": s.to_json(), "info": info, "error": err, "busy": BUSY.load(Ordering::Relaxed), "history": history_json(),
            "chunk": CHUNK })
}

/// POST /api/printer {"addr": "...", "name": "..."}: save ("" = forget the printer), then ask it.
pub fn save_json(j: &Value) -> Result<Value, String> {
    let addr = j["addr"].as_str().unwrap_or("").trim();
    if addr.is_empty() {
        set(None)?;
        return Ok(status_json());
    }
    let mut s = Settings::parse_addr(addr, j["name"].as_str().unwrap_or(""))?;
    let res = query(&s);
    if let Ok(i) = &res {
        if s.name.is_empty() {
            s.name = i.name.chars().take(48).collect();
        }
    }
    set(Some(s.clone()))?;
    let (info, err) = match res {
        Ok(i) => (i.to_json(), Value::Null),
        Err(e) => (Value::Null, json!(e)),
    };
    Ok(json!({ "printer": s.to_json(), "info": info, "error": err, "busy": BUSY.load(Ordering::Relaxed), "history": history_json() }))
}
