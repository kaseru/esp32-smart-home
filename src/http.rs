//! Minimal blocking HTTP/1.1 GET client for long-lived streams, with Basic/Digest (MD5) auth
//! and chunked transfer decoding.

use std::io::{self, ErrorKind, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

use md5::{Digest, Md5};

pub struct Response {
    pub status: u16,
    headers: Vec<(String, String)>,
    body: Body,
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
    fn headers_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> + 'a {
        self.headers.iter().filter(move |(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

impl Response {
    /// Read the whole body (bounded by Content-Length, chunked end, EOF or `max` bytes).
    pub fn read_to_string(&mut self, max: usize) -> io::Result<String> {
        let cl = self.header("Content-Length").and_then(|v| v.trim().parse::<usize>().ok());
        let mut out = Vec::new();
        let mut buf = [0u8; 1024];
        while out.len() < max && cl.map_or(true, |c| out.len() < c) {
            let want = cl.map_or(buf.len(), |c| c - out.len()).min(buf.len());
            match self.read(&mut buf[..want]) {
                Ok(0) => break,
                Ok(n) => out.extend_from_slice(&buf[..n]),
                Err(e) if !out.is_empty() && matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => break,
                Err(e) => return Err(e),
            }
        }
        Ok(String::from_utf8_lossy(&out).into_owned())
    }
}

impl Read for Response {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.body.read(buf)
    }
}

struct Body {
    sock: TcpStream,
    pending: Vec<u8>,
    pos: usize,
    chunked: bool,
    left: usize,
    done: bool,
}

impl Body {
    fn raw_read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.pos < self.pending.len() {
            let n = buf.len().min(self.pending.len() - self.pos);
            buf[..n].copy_from_slice(&self.pending[self.pos..self.pos + n]);
            self.pos += n;
            return Ok(n);
        }
        self.sock.read(buf)
    }

    fn read_line(&mut self) -> io::Result<String> {
        let mut line = Vec::new();
        let mut b = [0u8];
        loop {
            if self.raw_read(&mut b)? == 0 {
                return Err(ErrorKind::UnexpectedEof.into());
            }
            match b[0] {
                b'\n' => break,
                b'\r' => {}
                c if line.len() < 128 => line.push(c),
                _ => return Err(ErrorKind::InvalidData.into()),
            }
        }
        Ok(String::from_utf8_lossy(&line).into_owned())
    }

    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if !self.chunked {
            return self.raw_read(buf);
        }
        if self.done || buf.is_empty() {
            return Ok(0);
        }
        if self.left == 0 {
            let mut line = self.read_line()?;
            while line.is_empty() {
                line = self.read_line()?; // CRLF that terminates the previous chunk
            }
            let hex = line.split(';').next().unwrap_or("").trim();
            let size = usize::from_str_radix(hex, 16).map_err(|_| io::Error::from(ErrorKind::InvalidData))?;
            if size == 0 {
                self.done = true;
                return Ok(0);
            }
            self.left = size;
        }
        let n = buf.len().min(self.left);
        let n = self.raw_read(&mut buf[..n])?;
        self.left -= n;
        Ok(n)
    }
}

#[derive(Debug)]
#[allow(dead_code)] // payloads are only used for logging via Debug
pub enum Error {
    Connect(io::Error),
    Io(io::Error),
    BadResponse,
}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error::Io(e)
    }
}

pub struct Credentials<'a> {
    pub user: &'a str,
    pub pass: &'a str,
}

fn md5_hex(s: &str) -> String {
    Md5::digest(s.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

/// Parse `key=value, key="quoted, value"` auth parameters.
fn auth_params(s: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = s.trim();
    while !rest.is_empty() {
        let Some(eq) = rest.find('=') else { break };
        let key = rest[..eq].trim().trim_start_matches(',').trim().to_ascii_lowercase();
        rest = rest[eq + 1..].trim_start();
        let val;
        if let Some(r) = rest.strip_prefix('"') {
            let end = r.find('"').unwrap_or(r.len());
            val = r[..end].to_string();
            rest = r.get(end + 1..).unwrap_or("");
        } else {
            let end = rest.find(',').unwrap_or(rest.len());
            val = rest[..end].trim().to_string();
            rest = &rest[end..];
        }
        rest = rest.trim_start().trim_start_matches(',').trim_start();
        out.push((key, val));
    }
    out
}

/// Build an Authorization header value from a 401 challenge (also used for RTSP).
pub fn authorization(challenges: &[&str], cred: &Credentials, method: &str, path: &str) -> Option<String> {
    use base64::Engine;
    if let Some(d) = challenges.iter().find_map(|c| c.strip_prefix("Digest ").or_else(|| c.strip_prefix("digest "))) {
        let p = auth_params(d);
        let get = |k: &str| p.iter().find(|(kk, _)| kk == k).map(|(_, v)| v.as_str());
        let realm = get("realm").unwrap_or("");
        let nonce = get("nonce").unwrap_or("");
        let ha1 = md5_hex(&format!("{}:{realm}:{}", cred.user, cred.pass));
        let ha2 = md5_hex(&format!("{method}:{path}"));
        let qop_auth = get("qop").map(|q| q.split(',').any(|x| x.trim() == "auth")).unwrap_or(false);
        let mut h = format!(r#"Digest username="{}", realm="{realm}", nonce="{nonce}", uri="{path}", algorithm=MD5"#, cred.user);
        if qop_auth {
            let cnonce = format!("{:08x}{:08x}", unsafe { esp_idf_svc::sys::esp_random() }, unsafe {
                esp_idf_svc::sys::esp_random()
            });
            let nc = "00000001";
            let resp = md5_hex(&format!("{ha1}:{nonce}:{nc}:{cnonce}:auth:{ha2}"));
            h += &format!(r#", qop=auth, nc={nc}, cnonce="{cnonce}", response="{resp}""#);
        } else {
            h += &format!(r#", response="{}""#, md5_hex(&format!("{ha1}:{nonce}:{ha2}")));
        }
        if let Some(o) = get("opaque") {
            h += &format!(r#", opaque="{o}""#);
        }
        return Some(h);
    }
    if challenges.iter().any(|c| c.to_ascii_lowercase().starts_with("basic")) {
        let raw = format!("{}:{}", cred.user, cred.pass);
        return Some(format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(raw)));
    }
    None
}

fn get_once(host: &str, port: u16, path: &str, auth: Option<&str>, timeout: Duration, close: bool) -> Result<Response, Error> {
    let addr = (host, port)
        .to_socket_addrs()
        .map_err(Error::Connect)?
        .next()
        .ok_or_else(|| Error::Connect(ErrorKind::NotFound.into()))?;
    let mut sock = TcpStream::connect_timeout(&addr, timeout).map_err(Error::Connect)?;
    sock.set_read_timeout(Some(timeout))?;
    sock.set_write_timeout(Some(timeout))?;
    let host_hdr = if port == 80 { host.to_string() } else { format!("{host}:{port}") };
    let mut req = format!(
        "GET {path} HTTP/1.1\r\nHost: {host_hdr}\r\nUser-Agent: nvr-panel\r\nAccept: */*\r\nConnection: {}\r\n", if close { "close" } else { "keep-alive" });
    if let Some(a) = auth {
        req += &format!("Authorization: {a}\r\n");
    }
    req += "\r\n";
    sock.write_all(req.as_bytes())?;

    // Read the response head.
    let mut head = Vec::with_capacity(1024);
    let mut tmp = [0u8; 1024];
    let end = loop {
        let n = sock.read(&mut tmp)?;
        if n == 0 {
            return Err(Error::BadResponse);
        }
        head.extend_from_slice(&tmp[..n]);
        if let Some(i) = head.windows(4).position(|w| w == b"\r\n\r\n") {
            break i;
        }
        if head.len() > 8192 {
            return Err(Error::BadResponse);
        }
    };
    let pending = head.split_off(end + 4);
    let text = String::from_utf8_lossy(&head[..end]).into_owned();
    let mut lines = text.split("\r\n");
    let status = lines
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
        .ok_or(Error::BadResponse)?;
    let headers: Vec<(String, String)> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect();
    let chunked = headers.iter().any(|(k, v)| {
        k.eq_ignore_ascii_case("transfer-encoding") && v.to_ascii_lowercase().contains("chunked")
    });
    Ok(Response { status, headers, body: Body { sock, pending, pos: 0, chunked, left: 0, done: false } })
}

/// GET `path`, answering one 401 challenge with the credentials (auth learned from the server).
/// `close` = one-shot request (Connection: close) instead of a long-lived stream.
pub fn get(host: &str, port: u16, path: &str, cred: &Credentials, timeout: Duration, close: bool) -> Result<Response, Error> {
    let r = get_once(host, port, path, None, timeout, close)?;
    if r.status != 401 {
        return Ok(r);
    }
    let challenges: Vec<&str> = r.headers_named("WWW-Authenticate").collect();
    let Some(auth) = authorization(&challenges, cred, "GET", path) else { return Ok(r) };
    drop(challenges);
    drop(r);
    get_once(host, port, path, Some(&auth), timeout, close)
}
