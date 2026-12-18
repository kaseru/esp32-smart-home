//! LAN printing (plans/LAN_PRINT_PLAN.md). The panel is only a relay: the web page uploads a PDF /
//! JPEG, the panel passes it on to the printer with IPP (HTTP port 631, what AirPrint / IPP Everywhere
//! printers speak) in 4 KB pieces, or raw on TCP 9100 as a fallback. Nothing is drawn or kept here.
//!
//! Internal RAM: no task of its own (runs on the web server's task), no static arrays, every buffer
//! is a heap Vec / String (> 16 B, so PSRAM: SPIRAM_MALLOC_ALWAYSINTERNAL=16), printer answers are
//! read piece by piece keeping only the few attributes used, the socket is closed when done.
//! Settings: NVS "app"/"printer".

use std::sync::Mutex;
use std::time::Duration;

use embedded_svc::http::Headers;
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
        r.attr(V_NAME, "requesting-user-name", "nvr-panel");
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

const INFO_ATTRS: [&str; 9] = [
    "printer-name",
    "printer-make-and-model",
    "printer-info",
    "printer-state",
    "printer-state-reasons",
    "printer-state-message",
    "document-format-supported",
    "sides-supported",
    "sides-default",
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
}

impl Info {
    fn to_json(&self) -> Value {
        json!({ "name": self.name, "state": self.state, "problems": self.problems, "formats": self.formats,
                "duplex": self.duplex, "duplex_default": self.duplex_default })
    }

    /// The printer takes this MIME type (an empty list = it didn't say, let it try).
    pub fn takes(&self, mime: &str) -> bool {
        self.formats.is_empty() || self.formats.iter().any(|f| f.eq_ignore_ascii_case(mime) || f == "application/octet-stream")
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
    c.write_all(&body).map_err(|e| neterr(s, "gửi", e))?;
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
    })
}

// ---------------------------------------------------------------- web page

/// GET /api/printer: settings + the printer asked now (null when none is set).
pub fn status_json() -> Value {
    let Some(s) = get() else {
        return json!({ "printer": null, "info": null, "error": null });
    };
    let (info, err) = match query(&s) {
        Ok(i) => (i.to_json(), Value::Null),
        Err(e) => (Value::Null, json!(e)),
    };
    json!({ "printer": s.to_json(), "info": info, "error": err })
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
    Ok(json!({ "printer": s.to_json(), "info": info, "error": err }))
}
