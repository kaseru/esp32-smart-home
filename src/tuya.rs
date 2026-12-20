//! Tuya LAN protocol 3.3 client. Talks to a Wi-Fi device directly, or to a Zigbee gateway and
//! addresses its sub-devices by node id (`cid`). Every DP reported for a device is kept, so the
//! widgets (see widgets.rs) can read any of them.

use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use aes::cipher::{generic_array::GenericArray, BlockDecrypt, BlockEncrypt, KeyInit};
use aes::Aes128;
use serde_json::{Map, Value};

use crate::config::{self, Config};
use crate::{net, widgets};

const PREFIX: u32 = 0x0000_55AA;
const SUFFIX: u32 = 0x0000_AA55;
const CMD_CONTROL: u32 = 7;
#[allow(dead_code)]
const CMD_STATUS: u32 = 8;
const CMD_HEARTBEAT: u32 = 9;
const CMD_DP_QUERY: u32 = 10;

/// "Set DP `dp` of device `cid` to `val`".
struct Cmd {
    cid: String,
    dp: u8,
    val: Value,
}

/// Cap on remembered (cid, dp) values; a gateway can report many devices we don't show.
const MAX_DPS: usize = 64;

static CONNECTED: AtomicBool = AtomicBool::new(false);
/// Set when Tuya is switched on / off from the web page: the open session ends, the task
/// re-reads the config (no reboot).
static RECONNECT: AtomicBool = AtomicBool::new(false);
/// Last reported value per (cid, dp); cid "" = the Wi-Fi device itself.
static DPS: Mutex<Vec<(String, String, Value)>> = Mutex::new(Vec::new());
/// Bumped whenever a reported value changes (the panel redraws on change).
static VALUES_GEN: AtomicU32 = AtomicU32::new(0);
static SEQ: AtomicU32 = AtomicU32::new(1);
static TX: OnceLock<SyncSender<Cmd>> = OnceLock::new();

fn is_configured(c: &Config) -> bool {
    c.tuya_on != 0 && !c.tuya_ip.is_empty() && !c.tuya_id.is_empty() && c.tuya_key.len() == 16
}
pub fn configured() -> bool {
    is_configured(&config::get())
}
pub fn connected() -> bool {
    CONNECTED.load(Ordering::Relaxed)
}
pub fn reconnect() {
    RECONNECT.store(true, Ordering::Relaxed);
}
/// Last reported value of DP `dp` of device `cid`.
pub fn value(cid: &str, dp: u8) -> Option<Value> {
    let dp = dp.to_string();
    DPS.lock().unwrap().iter().find(|(c, d, _)| c == cid && *d == dp).map(|(_, _, v)| v.clone())
}
pub fn values_gen() -> u32 {
    VALUES_GEN.load(Ordering::Relaxed)
}

/// Queue "set DP"; returns false if not configured/connected.
pub fn send_dp(cid: &str, dp: u8, val: Value) -> bool {
    match TX.get() {
        Some(tx) if configured() && connected() => tx.try_send(Cmd { cid: cid.into(), dp, val }).is_ok(),
        _ => false,
    }
}

fn store(cid: &str, dps: &Map<String, Value>) {
    let mut all = DPS.lock().unwrap();
    let mut changed = false;
    for (dp, v) in dps {
        match all.iter().position(|(c, d, _)| c == cid && d == dp) {
            Some(k) => {
                if all[k].2 != *v {
                    all[k].2 = v.clone();
                    changed = true;
                }
            }
            None if all.len() < MAX_DPS => {
                all.push((cid.to_string(), dp.clone(), v.clone()));
                changed = true;
            }
            None => {}
        }
    }
    if changed {
        VALUES_GEN.fetch_add(1, Ordering::Relaxed);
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
        // cmd 10 = answer to the status poll every few seconds: at info level it pushed every
        // other line out of the 120-line web log within minutes.
        if cmd == 10 {
            log::debug!("rx cmd {cmd}: {}", js.get(..200).unwrap_or(js));
        } else {
            log::info!("rx cmd {cmd}: {}", js.get(..200).unwrap_or(js));
        }
        let Ok(j) = serde_json::from_str::<Value>(js) else { return };
        let src = match j.get("data") {
            Some(d) if d.is_object() => d,
            _ => &j,
        };
        let cid = src.get("cid").or_else(|| j.get("cid")).and_then(Value::as_str).unwrap_or("");
        let Some(dps) = src.get("dps").and_then(Value::as_object) else { return };
        store(cid, dps);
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

    /// Ask every device used by a widget for its DPs (each cid once).
    fn query_all(&mut self) -> std::io::Result<()> {
        let mut cids: Vec<String> = Vec::new();
        for w in widgets::get() {
            if !cids.contains(&w.cid) {
                cids.push(w.cid);
            }
        }
        for cid in &cids {
            self.query(cid)?;
        }
        Ok(())
    }

    fn send_cmd(&mut self, c: &Cmd) -> std::io::Result<()> {
        let mut dps = Map::new();
        dps.insert(c.dp.to_string(), c.val.clone());
        let (t, id) = (now_secs(), &self.cfg.tuya_id);
        let mut m = Map::new();
        if !c.cid.is_empty() {
            m.insert("t".into(), t.into());
            m.insert("cid".into(), c.cid.clone().into());
        } else {
            m.insert("devId".into(), id.clone().into());
            m.insert("uid".into(), id.clone().into());
            m.insert("t".into(), t.to_string().into());
        }
        m.insert("dps".into(), Value::Object(dps));
        let js = Value::Object(m).to_string();
        log::warn!("COMMAND {} dp{}={}", c.cid, c.dp, c.val);
        self.send_frame(CMD_CONTROL, &js)
    }
}

// ---------------------------------------------------------------- task

fn run_session(cfg: Config, rx: &Receiver<Cmd>) -> std::io::Result<()> {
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
    let mut gen = widgets::gen();
    loop {
        if RECONNECT.swap(false, Ordering::Relaxed) {
            log::info!("tuya: settings changed, closing");
            return Ok(());
        }
        if let Ok(c) = rx.try_recv() {
            s.send_cmd(&c)?;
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
        // ...and right away when the widget list changed.
        if now - last_q > Duration::from_secs(5) || gen != widgets::gen() {
            gen = widgets::gen();
            s.query_all()?;
            last_q = now;
        }
        if now - last_rx > Duration::from_secs(30) {
            log::warn!("rx timeout");
            return Ok(());
        }
    }
}

fn task(rx: Receiver<Cmd>) {
    // Failed connects in a row: only the first is logged (one every 10 s would flush the flash log).
    let mut fails = 0u32;
    loop {
        CONNECTED.store(false, Ordering::Relaxed);
        let cfg = config::get();
        RECONNECT.store(false, Ordering::Relaxed);
        if !is_configured(&cfg) || net::sta_state() != net::StaState::Connected {
            std::thread::sleep(Duration::from_secs(1));
            continue;
        }
        let ip = cfg.tuya_ip.clone();
        let was_up = match run_session(cfg, &rx) {
            Ok(()) => true,
            Err(e) => {
                let up = connected();
                if up {
                    log::warn!("{ip}: {e}");
                } else if fails == 0 {
                    log::warn!("{ip}: {e} (lỗi lặp lại không ghi nữa)");
                } else {
                    log::debug!("{ip}: {e}");
                }
                up
            }
        };
        fails = if was_up { 0 } else { fails + 1 };
        CONNECTED.store(false, Ordering::Relaxed);
        std::thread::sleep(if was_up { Duration::from_secs(2) } else { Duration::from_secs(5) });
    }
}

pub fn start() {
    let (tx, rx) = sync_channel(4);
    let _ = TX.set(tx);
    crate::spawn_psram(c"tuya", 8192, 6, Some(0), move || task(rx));
}
