//! RTSP tunnelled through HTTP (the QuickTime scheme), H.264 video only.
//!
//! Two TCP connections to the NVR's web port share one `x-sessioncookie`:
//! - GET  `path`: the server sends RTSP responses and `$`-framed RTP packets on it;
//! - POST `path`: base64-encoded RTSP requests from us (the server never answers on it).
//!
//! OPTIONS → DESCRIBE (digest auth) → SETUP video track (RTP/AVP/TCP interleaved) → PLAY, then a
//! GET_PARAMETER keep-alive at half the session timeout. [`Depack`] turns the RTP packets back
//! into Annex-B access units for the decoder.

use std::io::{self, ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

use base64::Engine;

use crate::http::{self, Credentials};

/// Content-Length announced for the POST body. When the requests sent so far would exceed it,
/// a new POST connection is opened (same cookie) - but the Dahua NVR drops the GET side (the
/// video) when that happens: with 32767 the picture broke off every ~39 min of keep-alives.
/// So announce as much as a 32-bit length allows; at ~15 B/s of keep-alives that lasts years.
const POST_CL: usize = 0x7FFF_FFFF;
/// No video RTP for this long while the tunnel is still up: treat the stream as lost.
const NO_VIDEO: Duration = Duration::from_secs(15);

#[derive(Debug)]
#[allow(dead_code)] // payloads are only used for logging via Debug
pub enum Error {
    /// TCP connect failed.
    Connect(io::Error),
    /// Read/write failed or timed out.
    Io(io::Error),
    /// The GET/POST of the tunnel was refused with this HTTP status.
    Http(u16),
    /// An RTSP request was refused.
    Rtsp(&'static str, u16),
    /// Something we don't understand.
    Proto(&'static str),
}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error::Io(e)
    }
}

enum Item {
    Rtsp { status: u16, head: String, body: String },
    /// Interleaved packet: channel, offset and length in the read buffer.
    Rtp { ch: u8, at: usize, len: usize },
}

enum Parsed {
    Need,
    Skip(usize),
    Item(Item, usize),
}

pub struct Session<'a> {
    host: String,
    path: String,
    cookie: String,
    user: String,
    pass: String,
    addr: SocketAddr,
    timeout: Duration,
    /// WWW-Authenticate challenges of the HTTP tunnel (if it asked for auth).
    http_auth: Vec<String>,
    get: TcpStream,
    post: TcpStream,
    post_used: usize,
    rb: &'a mut [u8],
    start: usize,
    end: usize,
    cseq: u32,
    session: String,
    /// WWW-Authenticate challenges of the RTSP server.
    rtsp_auth: Vec<String>,
    /// Aggregate control URL (PLAY, keep-alive).
    url: String,
    keep_every: Duration,
    last_keep: Instant,
    keep_method: &'static str,
    keep_cseq: u32,
    /// Last video RTP packet: the NVR can keep the tunnel (RTCP, keep-alive replies) alive while
    /// the picture has stopped, which no socket timeout catches.
    last_video: Instant,
    /// RTP payload type of the video track (None = accept any).
    pub pt: Option<u8>,
    /// SPS + PPS from the SDP, Annex-B (may be empty).
    pub sps_pps: Vec<u8>,
}

fn connect(addr: &SocketAddr, timeout: Duration) -> Result<TcpStream, Error> {
    let s = TcpStream::connect_timeout(addr, timeout).map_err(Error::Connect)?;
    s.set_read_timeout(Some(timeout))?;
    s.set_write_timeout(Some(timeout))?;
    let _ = s.set_nodelay(true);
    Ok(s)
}

fn find(h: &[u8], n: &[u8]) -> Option<usize> {
    h.windows(n.len()).position(|w| w == n)
}

/// Value of the first header `name` (case-insensitive) in a response head.
fn header<'h>(head: &'h str, name: &str) -> Option<&'h str> {
    head.split("\r\n")
        .skip(1)
        .filter_map(|l| l.split_once(':'))
        .find(|(k, _)| k.trim().eq_ignore_ascii_case(name))
        .map(|(_, v)| v.trim())
}

fn headers<'h>(head: &'h str, name: &'h str) -> impl Iterator<Item = &'h str> + 'h {
    head.split("\r\n")
        .skip(1)
        .filter_map(|l| l.split_once(':'))
        .filter(move |(k, _)| k.trim().eq_ignore_ascii_case(name))
        .map(|(_, v)| v.trim())
}

fn status_of(head: &str) -> u16 {
    head.split_whitespace().nth(1).and_then(|s| s.parse().ok()).unwrap_or(0)
}

/// One RTSP response or interleaved packet at the start of `b`.
fn parse(b: &[u8]) -> Parsed {
    if b.is_empty() {
        return Parsed::Need;
    }
    match b[0] {
        b'$' => {
            if b.len() < 4 {
                return Parsed::Need;
            }
            let len = u16::from_be_bytes([b[2], b[3]]) as usize;
            if b.len() < 4 + len {
                return Parsed::Need;
            }
            Parsed::Item(Item::Rtp { ch: b[1], at: 4, len }, 4 + len)
        }
        b'R' => {
            if b.len() < 5 {
                return Parsed::Need;
            }
            if &b[..5] != b"RTSP/" {
                return Parsed::Skip(1);
            }
            let Some(he) = find(b, b"\r\n\r\n") else {
                return if b.len() > 8192 { Parsed::Skip(1) } else { Parsed::Need };
            };
            let head = String::from_utf8_lossy(&b[..he]).into_owned();
            let cl = header(&head, "Content-Length").and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
            if b.len() < he + 4 + cl {
                return Parsed::Need;
            }
            let body = String::from_utf8_lossy(&b[he + 4..he + 4 + cl]).into_owned();
            Parsed::Item(Item::Rtsp { status: status_of(&head), head, body }, he + 4 + cl)
        }
        // garbage / server requests: skip to the next possible start
        _ => Parsed::Skip(b[1..].iter().position(|&c| c == b'$' || c == b'R').map_or(b.len(), |i| i + 1)),
    }
}

/// Resolve an SDP `a=control` value against the base URL.
fn resolve(base: &str, control: &str) -> String {
    if control.is_empty() || control == "*" {
        base.to_string()
    } else if control.starts_with("rtsp://") || control.starts_with("RTSP://") {
        control.to_string()
    } else if base.ends_with('/') {
        format!("{base}{control}")
    } else {
        format!("{base}/{control}")
    }
}

fn b64_decode(s: &str) -> Option<Vec<u8>> {
    use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};
    let s = s.trim();
    STANDARD.decode(s).ok().or_else(|| STANDARD_NO_PAD.decode(s.trim_end_matches('=')).ok())
}

/// From the SDP: (session control, video control, video payload type, Annex-B SPS+PPS).
fn parse_sdp(sdp: &str) -> (Option<String>, Option<String>, Option<u8>, Vec<u8>) {
    let (mut sess_ctl, mut ctl, mut pt, mut sps_pps) = (None, None, None, Vec::new());
    let mut media: Option<bool> = None; // None = session part, Some(is_video)
    for line in sdp.lines() {
        let l = line.trim();
        if let Some(m) = l.strip_prefix("m=") {
            let video = m.starts_with("video") && ctl.is_none();
            if video {
                pt = m.split_whitespace().nth(3).and_then(|p| p.parse().ok());
            }
            media = Some(video);
            continue;
        }
        match media {
            None => {
                if let Some(c) = l.strip_prefix("a=control:") {
                    sess_ctl = Some(c.trim().to_string());
                }
            }
            Some(true) => {
                if let Some(c) = l.strip_prefix("a=control:") {
                    ctl = Some(c.trim().to_string());
                } else if l.starts_with("a=fmtp:") {
                    if let Some(i) = l.find("sprop-parameter-sets=") {
                        let v = &l[i + "sprop-parameter-sets=".len()..];
                        let v = v.split(|c: char| c == ';' || c.is_whitespace()).next().unwrap_or("");
                        for ps in v.split(',').filter_map(b64_decode).filter(|p| !p.is_empty()) {
                            sps_pps.extend_from_slice(&[0, 0, 0, 1]);
                            sps_pps.extend_from_slice(&ps);
                        }
                    }
                }
            }
            Some(false) => {}
        }
    }
    (sess_ctl, ctl, pt, sps_pps)
}

impl<'a> Session<'a> {
    /// Open the tunnel and start playing. `rb` is the read buffer (must hold one interleaved
    /// packet: > 64 KB).
    pub fn open(host: &str, port: u16, path: &str, cred: &Credentials, rb: &'a mut [u8], timeout: Duration) -> Result<Self, Error> {
        let addr = (host, port)
            .to_socket_addrs()
            .map_err(Error::Connect)?
            .next()
            .ok_or_else(|| Error::Connect(ErrorKind::NotFound.into()))?;
        let cookie: String =
            (0..2).map(|_| format!("{:08x}", unsafe { esp_idf_svc::sys::esp_random() })).collect();
        let host_hdr = if port == 80 { host.to_string() } else { format!("{host}:{port}") };
        let url = if port == 554 { format!("rtsp://{host}{path}") } else { format!("rtsp://{host}:{port}{path}") };

        // GET (answering one HTTP auth challenge if the web server asks for it)
        let mut http_auth: Vec<String> = Vec::new();
        let (get, start, end) = loop {
            let mut s = connect(&addr, timeout)?;
            let mut req = format!(
                "GET {path} HTTP/1.0\r\nHost: {host_hdr}\r\nUser-Agent: domus\r\nx-sessioncookie: {cookie}\r\n\
                 Accept: application/x-rtsp-tunnelled\r\nPragma: no-cache\r\nCache-Control: no-cache\r\n"
            );
            if let Some(a) = Self::auth_hdr(&http_auth, cred, "GET", path) {
                req += &format!("Authorization: {a}\r\n");
            }
            req += "\r\n";
            s.write_all(req.as_bytes())?;
            let mut end = 0;
            let he = loop {
                if end == rb.len() {
                    return Err(Error::Proto("HTTP head too long"));
                }
                let n = s.read(&mut rb[end..])?;
                if n == 0 {
                    return Err(Error::Proto("tunnel closed"));
                }
                end += n;
                if let Some(i) = find(&rb[..end], b"\r\n\r\n") {
                    break i;
                }
            };
            let head = String::from_utf8_lossy(&rb[..he]).into_owned();
            let st = status_of(&head);
            if st == 401 && http_auth.is_empty() {
                http_auth = headers(&head, "WWW-Authenticate").map(str::to_string).collect();
                if !http_auth.is_empty() {
                    continue;
                }
            }
            if st != 200 {
                return Err(Error::Http(st));
            }
            log::info!("tunnel: {}", head.lines().next().unwrap_or(""));
            break (s, he + 4, end);
        };

        let post = Self::open_post(&addr, timeout, path, &host_hdr, &cookie, &http_auth, cred)?;
        let mut s = Session {
            host: host_hdr,
            path: path.to_string(),
            cookie,
            user: cred.user.to_string(),
            pass: cred.pass.to_string(),
            addr,
            timeout,
            http_auth,
            get,
            post,
            post_used: 0,
            rb,
            start,
            end,
            cseq: 0,
            session: String::new(),
            rtsp_auth: Vec::new(),
            url: url.clone(),
            keep_every: Duration::from_secs(30),
            last_keep: Instant::now(),
            keep_method: "GET_PARAMETER",
            keep_cseq: 0,
            last_video: Instant::now(),
            pt: None,
            sps_pps: Vec::new(),
        };

        // only a connectivity check: some servers refuse OPTIONS, that's fine
        if let Err(e @ Error::Io(_)) = s.request("OPTIONS", &url, "") {
            return Err(e);
        }

        let (head, sdp) = s.request("DESCRIBE", &url, "Accept: application/sdp\r\n")?;
        let base = header(&head, "Content-Base")
            .or_else(|| header(&head, "Content-Location"))
            .map(str::to_string)
            .unwrap_or_else(|| url.clone());
        let (sess_ctl, ctl, pt, sps_pps) = parse_sdp(&sdp);
        let Some(ctl) = ctl else { return Err(Error::Proto("no video track in SDP")) };
        s.pt = pt;
        s.sps_pps = sps_pps;
        let track = resolve(&base, &ctl);
        s.url = sess_ctl.map(|c| resolve(&base, &c)).unwrap_or_else(|| base.clone());
        log::info!("rtsp: track {track}, pt {:?}, sps/pps {} B", s.pt, s.sps_pps.len());

        let (head, _) = s.request("SETUP", &track, "Transport: RTP/AVP/TCP;unicast;interleaved=0-1\r\n")?;
        let sess = header(&head, "Session").ok_or(Error::Proto("no Session in SETUP reply"))?;
        let mut parts = sess.split(';');
        s.session = parts.next().unwrap_or("").trim().to_string();
        if let Some(t) = parts.find_map(|p| p.trim().strip_prefix("timeout=")).and_then(|t| t.trim().parse::<u64>().ok()) {
            s.keep_every = Duration::from_secs((t / 2).clamp(5, 30));
        }

        let play_url = s.url.clone();
        s.request("PLAY", &play_url, "Range: npt=0.000-\r\n")?;
        s.last_keep = Instant::now();
        s.last_video = Instant::now();
        Ok(s)
    }

    fn auth_hdr(chal: &[String], cred: &Credentials, method: &str, uri: &str) -> Option<String> {
        if chal.is_empty() {
            return None;
        }
        let refs: Vec<&str> = chal.iter().map(String::as_str).collect();
        http::authorization(&refs, cred, method, uri)
    }

    fn open_post(
        addr: &SocketAddr,
        timeout: Duration,
        path: &str,
        host_hdr: &str,
        cookie: &str,
        http_auth: &[String],
        cred: &Credentials,
    ) -> Result<TcpStream, Error> {
        let mut s = connect(addr, timeout)?;
        let mut req = format!(
            "POST {path} HTTP/1.0\r\nHost: {host_hdr}\r\nUser-Agent: domus\r\nx-sessioncookie: {cookie}\r\n\
             Content-Type: application/x-rtsp-tunnelled\r\nPragma: no-cache\r\nCache-Control: no-cache\r\n\
             Content-Length: {POST_CL}\r\nExpires: Sun, 9 Jan 1972 00:00:00 GMT\r\n"
        );
        if let Some(a) = Self::auth_hdr(http_auth, cred, "POST", path) {
            req += &format!("Authorization: {a}\r\n");
        }
        req += "\r\n";
        s.write_all(req.as_bytes())?;
        Ok(s)
    }

    /// Send one RTSP request on the POST connection; returns its CSeq.
    fn send(&mut self, method: &str, url: &str, extra: &str) -> Result<u32, Error> {
        self.cseq += 1;
        let mut req = format!("{method} {url} RTSP/1.0\r\nCSeq: {}\r\nUser-Agent: domus\r\n", self.cseq);
        if !self.session.is_empty() {
            req += &format!("Session: {}\r\n", self.session);
        }
        let cred = Credentials { user: &self.user, pass: &self.pass };
        if let Some(a) = Self::auth_hdr(&self.rtsp_auth, &cred, method, url) {
            req += &format!("Authorization: {a}\r\n");
        }
        req += extra;
        req += "\r\n";
        let b64 = base64::engine::general_purpose::STANDARD.encode(req.as_bytes());
        if self.post_used + b64.len() > POST_CL {
            log::info!("rtsp: new POST connection");
            let cred = Credentials { user: &self.user, pass: &self.pass };
            self.post = Self::open_post(&self.addr, self.timeout, &self.path, &self.host, &self.cookie, &self.http_auth, &cred)?;
            self.post_used = 0;
        }
        self.post.write_all(b64.as_bytes())?;
        self.post_used += b64.len();
        Ok(self.cseq)
    }

    /// Send a request and wait for its response (answering one digest challenge). Returns the
    /// response head and body; non-2xx is an error.
    fn request(&mut self, method: &'static str, url: &str, extra: &str) -> Result<(String, String), Error> {
        for attempt in 0..2 {
            let cseq = self.send(method, url, extra)?;
            let (status, head, body) = self.response(cseq)?;
            if status == 401 && attempt == 0 {
                let chal: Vec<String> = headers(&head, "WWW-Authenticate").map(str::to_string).collect();
                if !chal.is_empty() {
                    self.rtsp_auth = chal;
                    continue;
                }
            }
            if !(200..300).contains(&status) {
                log::warn!("rtsp {method}: {}", head.lines().next().unwrap_or(""));
                return Err(Error::Rtsp(method, status));
            }
            return Ok((head, body));
        }
        Err(Error::Rtsp(method, 401))
    }

    fn response(&mut self, cseq: u32) -> Result<(u16, String, String), Error> {
        loop {
            if let Item::Rtsp { status, head, body } = self.next_item()? {
                let n = header(&head, "CSeq").and_then(|v| v.parse::<u32>().ok());
                if n == Some(cseq) {
                    return Ok((status, head, body));
                }
            }
        }
    }

    fn next_item(&mut self) -> Result<Item, Error> {
        loop {
            match parse(&self.rb[self.start..self.end]) {
                Parsed::Item(Item::Rtp { ch, at, len }, used) => {
                    let at = self.start + at;
                    self.start += used;
                    return Ok(Item::Rtp { ch, at, len });
                }
                Parsed::Item(it, used) => {
                    self.start += used;
                    return Ok(it);
                }
                Parsed::Skip(n) => {
                    self.start += n;
                    continue;
                }
                Parsed::Need => {}
            }
            if self.start > 0 {
                self.rb.copy_within(self.start..self.end, 0);
                self.end -= self.start;
                self.start = 0;
            }
            if self.end == self.rb.len() {
                return Err(Error::Proto("packet larger than the read buffer"));
            }
            let n = self.get.read(&mut self.rb[self.end..])?;
            if n == 0 {
                return Err(Error::Io(ErrorKind::UnexpectedEof.into()));
            }
            self.end += n;
        }
    }

    /// Next RTP packet of the video channel (sends the keep-alive when due).
    pub fn next_rtp(&mut self) -> Result<(usize, usize), Error> {
        loop {
            if self.last_keep.elapsed() >= self.keep_every {
                self.last_keep = Instant::now();
                let (m, url) = (self.keep_method, self.url.clone());
                self.keep_cseq = self.send(m, &url, "")?;
            }
            if self.last_video.elapsed() > NO_VIDEO {
                return Err(Error::Io(ErrorKind::TimedOut.into()));
            }
            match self.next_item()? {
                Item::Rtp { ch: 0, at, len } => {
                    self.last_video = Instant::now();
                    return Ok((at, len));
                }
                Item::Rtp { .. } => {} // RTCP
                Item::Rtsp { status, head, .. } => {
                    let n = header(&head, "CSeq").and_then(|v| v.parse::<u32>().ok());
                    if n == Some(self.keep_cseq) && !(200..300).contains(&status) && self.keep_method != "OPTIONS" {
                        log::warn!("rtsp: {} refused ({status}), keep-alive with OPTIONS", self.keep_method);
                        self.keep_method = "OPTIONS";
                    }
                }
            }
        }
    }

    /// The bytes of a packet returned by [`next_rtp`](Self::next_rtp).
    pub fn packet(&self, at: usize, len: usize) -> &[u8] {
        &self.rb[at..at + len]
    }

    /// TEARDOWN (best effort) so the NVR frees the session right away.
    pub fn close(mut self) {
        let url = self.url.clone();
        let _ = self.send("TEARDOWN", &url, "");
    }
}

/// RTP (RFC 6184: single NAL, STAP-A, FU-A) → Annex-B access units.
pub struct Depack {
    pub len: usize,
    broken: bool,
    in_fu: bool,
    has_sps: bool,
    has_idr: bool,
    last_seq: Option<u16>,
    ts: Option<u32>,
    /// RTP timestamp (90 kHz) of the last complete unit.
    pub au_ts: u32,
}

impl Depack {
    pub fn new() -> Self {
        Depack { len: 0, broken: false, in_fu: false, has_sps: false, has_idr: false, last_seq: None, ts: None, au_ts: 0 }
    }

    fn clear(&mut self) {
        self.len = 0;
        self.broken = false;
        self.in_fu = false;
        self.has_sps = false;
        self.has_idr = false;
    }

    fn put(&mut self, au: &mut [u8], b: &[u8]) {
        if self.len + b.len() > au.len() {
            self.broken = true;
            return;
        }
        au[self.len..self.len + b.len()].copy_from_slice(b);
        self.len += b.len();
    }

    fn nal(&mut self, au: &mut [u8], hdr: u8, body: &[u8]) {
        match hdr & 0x1f {
            7 => self.has_sps = true,
            5 => self.has_idr = true,
            _ => {}
        }
        self.put(au, &[0, 0, 0, 1, hdr]);
        self.put(au, body);
    }

    /// Add one RTP packet. Returns true when `au[..self.len]` is a complete access unit (the
    /// next call starts a new one). Access units with lost packets are dropped. `sps_pps` is
    /// put in front of key frames that don't carry their own SPS.
    pub fn push(&mut self, pkt: &[u8], au: &mut [u8], pt: Option<u8>, sps_pps: &[u8]) -> bool {
        if self.len > 0 && !self.broken && self.ts.is_none() {
            self.clear(); // previous call returned a complete unit
        }
        if pkt.len() < 12 || pkt[0] >> 6 != 2 {
            return false;
        }
        if pt.is_some_and(|p| p != pkt[1] & 0x7f) {
            return false;
        }
        let marker = pkt[1] & 0x80 != 0;
        let seq = u16::from_be_bytes([pkt[2], pkt[3]]);
        let ts = u32::from_be_bytes([pkt[4], pkt[5], pkt[6], pkt[7]]);
        let mut off = 12 + 4 * (pkt[0] & 0x0f) as usize;
        if pkt[0] & 0x10 != 0 {
            if pkt.len() < off + 4 {
                return false;
            }
            off += 4 + 4 * u16::from_be_bytes([pkt[off + 2], pkt[off + 3]]) as usize;
        }
        let mut end = pkt.len();
        if pkt[0] & 0x20 != 0 {
            end = end.saturating_sub(pkt[end - 1] as usize);
        }
        if off >= end {
            return false;
        }

        // marker of the previous unit lost: drop it
        if self.ts.is_some_and(|t| t != ts) && self.len > 0 {
            self.clear();
        }
        let gap = self.last_seq.is_some_and(|l| seq != l.wrapping_add(1));
        self.last_seq = Some(seq);
        if gap && self.len > 0 {
            self.broken = true;
        }
        self.ts = Some(ts);

        let p = &pkt[off..end];
        match p[0] & 0x1f {
            1..=23 => self.nal(au, p[0], &p[1..]),
            24 => {
                // STAP-A: (size16, NAL)*
                let mut i = 1;
                while i + 2 <= p.len() {
                    let n = u16::from_be_bytes([p[i], p[i + 1]]) as usize;
                    i += 2;
                    if n == 0 || i + n > p.len() {
                        break;
                    }
                    self.nal(au, p[i], &p[i + 1..i + n]);
                    i += n;
                }
            }
            28 if p.len() > 2 => {
                let fu = p[1];
                if fu & 0x80 != 0 {
                    self.nal(au, (p[0] & 0xe0) | (fu & 0x1f), &p[2..]);
                    self.in_fu = true;
                } else if self.in_fu {
                    self.put(au, &p[2..]);
                } else {
                    self.broken = true; // start of the fragment lost
                }
                if fu & 0x40 != 0 {
                    self.in_fu = false;
                }
            }
            _ => {}
        }

        if !marker {
            return false;
        }
        self.ts = None;
        self.au_ts = ts;
        if self.broken || self.len == 0 {
            self.clear();
            return false;
        }
        if self.has_idr && !self.has_sps && !sps_pps.is_empty() && self.len + sps_pps.len() <= au.len() {
            au.copy_within(0..self.len, sps_pps.len());
            au[..sps_pps.len()].copy_from_slice(sps_pps);
            self.len += sps_pps.len();
        }
        true
    }
}
