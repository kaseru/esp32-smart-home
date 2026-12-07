//! Tuya LAN protocol 3.3 client. Talks to a Wi-Fi device directly, or to a Zigbee gateway and
//! addresses the shutter switch by its node id (config `tuya_cid`).

use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use aes::cipher::{generic_array::GenericArray, BlockDecrypt, BlockEncrypt, KeyInit};
use aes::Aes128;
use serde_json::Value;

use crate::config::{self, Config};
use crate::net;

const PREFIX: u32 = 0x0000_55AA;
const SUFFIX: u32 = 0x0000_AA55;
const CMD_CONTROL: u32 = 7;
#[allow(dead_code)]
const CMD_STATUS: u32 = 8;
const CMD_HEARTBEAT: u32 = 9;
const CMD_DP_QUERY: u32 = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Open,
    Stop,
    Close,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Door {
    Unknown = 0,
    Open = 1,
    Closed = 2,
}

static CONNECTED: AtomicBool = AtomicBool::new(false);
static DOOR: AtomicU8 = AtomicU8::new(Door::Unknown as u8);
static MOTOR: Mutex<String> = Mutex::new(String::new());
static SEQ: AtomicU32 = AtomicU32::new(1);
static TX: OnceLock<SyncSender<Action>> = OnceLock::new();

fn is_configured(c: &Config) -> bool {
    !c.tuya_ip.is_empty() && !c.tuya_id.is_empty() && c.tuya_key.len() == 16
}
pub fn configured() -> bool {
    is_configured(&config::get())
}
pub fn connected() -> bool {
    CONNECTED.load(Ordering::Relaxed)
}
pub fn door() -> Door {
    match DOOR.load(Ordering::Relaxed) {
        1 => Door::Open,
        2 => Door::Closed,
        _ => Door::Unknown,
    }
}
/// Last reported control DP value ("open"/"stop"/"close") or "".
pub fn motor() -> String {
    MOTOR.lock().unwrap().clone()
}

/// Queue a command; returns false if not configured/connected.
pub fn send(a: Action) -> bool {
    match TX.get() {
        Some(tx) if configured() && connected() => tx.try_send(a).is_ok(),
        _ => false,
    }
}

// ---------------------------------------------------------------- crypto / framing

fn crc32_ieee(p: &[u8]) -> u32 {
    let mut c: u32 = 0xFFFF_FFFF;
    for &b in p {
        c ^= b as u32;
        for _ in 0..8 {
            c = (c >> 1) ^ (0xEDB8_8320 & (c & 1).wrapping_neg());
        }
    }
    !c
}

fn get32(p: &[u8]) -> u32 {
    u32::from_be_bytes([p[0], p[1], p[2], p[3]])
}

struct Session {
    sock: TcpStream,
    aes: Aes128,
    cfg: Config,
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

impl Session {
    fn send_frame(&mut self, cmd: u32, json: &str) -> std::io::Result<()> {
        // PKCS7 pad, AES-128-ECB
        let pad = 16 - json.len() % 16;
        let mut enc = json.as_bytes().to_vec();
        enc.resize(json.len() + pad, pad as u8);
        for blk in enc.chunks_exact_mut(16) {
            self.aes.encrypt_block(GenericArray::from_mut_slice(blk));
        }
        // 3.3 adds "3.3" + 12 x 00 to all but query/heartbeat
        let hdr = cmd == CMD_CONTROL;
        let pl = if hdr { 15 } else { 0 } + enc.len();
        let mut f = Vec::with_capacity(24 + pl);
        f.extend_from_slice(&PREFIX.to_be_bytes());
        f.extend_from_slice(&SEQ.fetch_add(1, Ordering::Relaxed).to_be_bytes());
        f.extend_from_slice(&cmd.to_be_bytes());
        f.extend_from_slice(&((pl + 8) as u32).to_be_bytes());
        if hdr {
            f.extend_from_slice(b"3.3");
            f.extend_from_slice(&[0u8; 12]);
        }
        f.extend_from_slice(&enc);
        let crc = crc32_ieee(&f);
        f.extend_from_slice(&crc.to_be_bytes());
        f.extend_from_slice(&SUFFIX.to_be_bytes());
        log::debug!("tx cmd {cmd} {json}");
        self.sock.write_all(&f)
    }

    fn handle_json(&self, cmd: u32, js: &str) {
        log::info!("rx cmd {cmd}: {}", js.get(..200).unwrap_or(js));
        let Ok(j) = serde_json::from_str::<Value>(js) else { return };
        let src = match j.get("data") {
            Some(d) if d.is_object() => d,
            _ => &j,
        };
        let cid = src.get("cid").or_else(|| j.get("cid")).and_then(Value::as_str).unwrap_or("");
        let Some(dps) = src.get("dps").and_then(Value::as_object) else { return };
        let c = &self.cfg;
        let is_switch = if c.tuya_cid.is_empty() { cid.is_empty() } else { cid == c.tuya_cid };
        if is_switch {
            if let Some(v) = dps.get(&c.tuya_dp.to_string()).and_then(Value::as_str) {
                let mut m = MOTOR.lock().unwrap();
                *m = v.chars().take(11).collect();
            }
        } else if !c.tuya_door_cid.is_empty() && cid == c.tuya_door_cid {
            if let Some(v) = dps.get("1").and_then(Value::as_bool) {
                DOOR.store(if v { Door::Open } else { Door::Closed } as u8, Ordering::Relaxed);
            }
        }
    }

    /// Parse every complete frame in `buf`; returns bytes consumed.
    fn parse_frames(&self, buf: &[u8]) -> usize {
        let mut pos = 0;
        while buf.len() - pos >= 24 {
            let f = &buf[pos..];
            if get32(f) != PREFIX {
                pos += 1; // resync
                continue;
            }
            let cmd = get32(&f[8..]);
            let l = get32(&f[12..]) as usize;
            if l > 4096 {
                pos += 4;
                continue;
            }
            if f.len() < 16 + l {
                break;
            }
            let mut p = &f[16..16 + l.saturating_sub(8)]; // minus crc + suffix
            if p.len() >= 4 && get32(p) & 0xFFFF_FF00 == 0 {
                p = &p[4..]; // return code
            }
            if p.len() >= 15 && &p[..3] == b"3.3" {
                p = &p[15..];
            }
            if !p.is_empty() && p.len() % 16 == 0 {
                let mut out = p.to_vec();
                for blk in out.chunks_exact_mut(16) {
                    self.aes.decrypt_block(GenericArray::from_mut_slice(blk));
                }
                let pad = *out.last().unwrap() as usize;
                if (1..=16).contains(&pad) {
                    out.truncate(out.len() - pad);
                }
                if out.first() == Some(&b'{') {
                    self.handle_json(cmd, &String::from_utf8_lossy(&out));
                }
            }
            pos += 16 + l;
        }
        pos
    }

    fn query(&mut self, cid: &str) -> std::io::Result<()> {
        let t = now_secs();
        let id = &self.cfg.tuya_id;
        let js = if !cid.is_empty() {
            format!(r#"{{"t":{t},"cid":"{cid}"}}"#)
        } else {
            format!(r#"{{"gwId":"{id}","devId":"{id}","uid":"{id}","t":"{t}"}}"#)
        };
        self.send_frame(CMD_DP_QUERY, &js)
    }

    fn query_all(&mut self) -> std::io::Result<()> {
        let (sw, door) = (self.cfg.tuya_cid.clone(), self.cfg.tuya_door_cid.clone());
        self.query(&sw)?;
        if !door.is_empty() {
            self.query(&door)?;
        }
        Ok(())
    }

    fn send_action(&mut self, a: Action) -> std::io::Result<()> {
        let c = &self.cfg;
        let v = match a {
            Action::Open => &c.tuya_open,
            Action::Stop => &c.tuya_stop,
            Action::Close => &c.tuya_close,
        };
        let (t, dp, id) = (now_secs(), c.tuya_dp, &c.tuya_id);
        let js = if !c.tuya_cid.is_empty() {
            format!(r#"{{"t":{t},"cid":"{}","dps":{{"{dp}":"{v}"}}}}"#, c.tuya_cid)
        } else {
            format!(r#"{{"devId":"{id}","uid":"{id}","t":"{t}","dps":{{"{dp}":"{v}"}}}}"#)
        };
        log::warn!("COMMAND {v}");
        self.send_frame(CMD_CONTROL, &js)
    }
}

// ---------------------------------------------------------------- task

fn run_session(cfg: Config, rx: &Receiver<Action>) -> std::io::Result<()> {
    let ip: Ipv4Addr = cfg.tuya_ip.parse().map_err(|_| std::io::Error::from(ErrorKind::InvalidInput))?;
    let sock = TcpStream::connect_timeout(&SocketAddr::from((ip, 6668)), Duration::from_secs(5))?;
    sock.set_write_timeout(Some(Duration::from_secs(5)))?;
    sock.set_read_timeout(Some(Duration::from_millis(50)))?;
    sock.set_nodelay(true)?;
    log::info!("connected to {}", cfg.tuya_ip);
    let aes = Aes128::new(GenericArray::from_slice(cfg.tuya_key.as_bytes()));
    let mut s = Session { sock, aes, cfg };
    CONNECTED.store(true, Ordering::Relaxed);
    while rx.try_recv().is_ok() {} // drop commands queued while disconnected
    s.query_all()?;

    let mut rxbuf = vec![0u8; 4096];
    let mut have = 0;
    let (mut last_rx, mut last_hb, mut last_q) = (Instant::now(), Instant::now(), Instant::now());
    loop {
        if let Ok(a) = rx.try_recv() {
            s.send_action(a)?;
        }
        match s.sock.read(&mut rxbuf[have..]) {
            Ok(0) => {
                log::warn!("closed by peer");
                return Ok(());
            }
            Ok(n) => {
                have += n;
                last_rx = Instant::now();
                let used = s.parse_frames(&rxbuf[..have]);
                if used > 0 {
                    rxbuf.copy_within(used..have, 0);
                    have -= used;
                }
                if have == rxbuf.len() {
                    have = 0;
                }
            }
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(e) => return Err(e),
        }
        let now = Instant::now();
        if now - last_hb > Duration::from_secs(10) {
            let id = s.cfg.tuya_id.clone();
            s.send_frame(CMD_HEARTBEAT, &format!(r#"{{"gwId":"{id}","devId":"{id}"}}"#))?;
            last_hb = now;
        }
        // Gateways don't always push sub-device updates: poll every 5 s.
        if now - last_q > Duration::from_secs(5) {
            s.query_all()?;
            last_q = now;
        }
        if now - last_rx > Duration::from_secs(30) {
            log::warn!("rx timeout");
            return Ok(());
        }
    }
}

fn task(rx: Receiver<Action>) {
    loop {
        CONNECTED.store(false, Ordering::Relaxed);
        let cfg = config::get();
        if !is_configured(&cfg) || net::sta_state() != net::StaState::Connected {
            std::thread::sleep(Duration::from_secs(1));
            continue;
        }
        let ip = cfg.tuya_ip.clone();
        let was_up = match run_session(cfg, &rx) {
            Ok(()) => true,
            Err(e) => {
                log::warn!("{ip}: {e}");
                connected()
            }
        };
        CONNECTED.store(false, Ordering::Relaxed);
        std::thread::sleep(if was_up { Duration::from_secs(2) } else { Duration::from_secs(5) });
    }
}

pub fn start() {
    let (tx, rx) = sync_channel(4);
    let _ = TX.set(tx);
    crate::spawn_psram(c"tuya", 8192, 6, Some(0), move || task(rx));
}
