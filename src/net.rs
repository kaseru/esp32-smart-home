//! Wi-Fi: station with automatic reconnect. The setup access point (fixed password) opens only when
//! there is no configured network, or the saved one has never worked and is not joined within 45 s
//! (mistyped password). Once a network has worked, losing it only means retrying, for as long as it
//! takes: otherwise anybody nearby could make the panel open the setup AP by jamming the Wi-Fi.

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use esp_idf_svc::eventloop::{EspSubscription, EspSystemEventLoop, System};
use esp_idf_svc::hal::modem::Modem;
use esp_idf_svc::ipv4::Ipv4Addr;
use esp_idf_svc::mdns::EspMdns;
use esp_idf_svc::netif::IpEvent;
use esp_idf_svc::sys::*;
use esp_idf_svc::wifi::{
    AuthMethod, ClientConfiguration, Configuration, EspWifi, ScanMethod,
    ScanSortMethod, WifiEvent,
};

use crate::config;

pub const AP_PASS: &str = "12345678";
/// Open the setup AP if a network that never worked can't be joined for this long.
const STA_FAIL_AP: Duration = Duration::from_secs(45);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum StaState {
    Idle = 0,
    Connecting = 1,
    Connected = 2,
}

static STA: AtomicU8 = AtomicU8::new(StaState::Idle as u8);
static AP_ACTIVE: AtomicBool = AtomicBool::new(false);
static IP: Mutex<String> = Mutex::new(String::new());
static AP_SSID: Mutex<String> = Mutex::new(String::new());
/// When set, the setup AP is opened at this instant unless the station got connected.
static AP_DEADLINE: Mutex<Option<Instant>> = Mutex::new(None);

fn arm_ap_timer(on: bool) {
    *AP_DEADLINE.lock().unwrap() = on.then(|| Instant::now() + STA_FAIL_AP);
}

/// NVS "app": join_id of the last network that gave the panel an address.
const PROVEN_KEY: &str = "wifi_ok";
/// join_id of the network the driver is set to.
static JOINING: Mutex<String> = Mutex::new(String::new());
/// JOINING just got an address: ap_timer_task stores it.
static JOINED: AtomicBool = AtomicBool::new(false);

/// Identifies a name + password pair. Should the hash ever change with the compiler, the network
/// just counts as new until the next connect.
fn join_id(ssid: &str, pass: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (ssid, pass).hash(&mut h);
    format!("{:016x}", h.finish())
}

/// The driver was given this network: allow the setup AP only if it never worked. Reads NVS, so not
/// from a thread with a PSRAM stack.
fn joining(ssid: &str, pass: &str) {
    let id = join_id(ssid, pass);
    let proven = config::load_str(PROVEN_KEY).as_deref() == Some(id.as_str());
    *JOINING.lock().unwrap() = id;
    arm_ap_timer(!proven);
}

fn ap_timer_task() {
    loop {
        std::thread::sleep(Duration::from_millis(500));
        if JOINED.swap(false, Ordering::Relaxed) {
            let id = JOINING.lock().unwrap().clone();
            crate::on_main(move || {
                if config::load_str(PROVEN_KEY).as_deref() != Some(id.as_str()) {
                    config::save_str(PROVEN_KEY, &id);
                }
            });
        }
        let due = {
            let mut d = AP_DEADLINE.lock().unwrap();
            match *d {
                Some(t) if Instant::now() >= t => {
                    *d = None;
                    true
                }
                _ => false,
            }
        };
        if due && sta_state() != StaState::Connected {
            start_ap();
        }
    }
}

pub fn sta_state() -> StaState {
    match STA.load(Ordering::Relaxed) {
        1 => StaState::Connecting,
        2 => StaState::Connected,
        _ => StaState::Idle,
    }
}
fn set_sta(s: StaState) {
    STA.store(s as u8, Ordering::Relaxed);
}
pub fn ap_active() -> bool {
    AP_ACTIVE.load(Ordering::Relaxed)
}
/// Station IP or "" if none.
pub fn ip() -> String {
    IP.lock().unwrap().clone()
}
pub fn ap_ssid() -> String {
    AP_SSID.lock().unwrap().clone()
}
pub fn rssi() -> i32 {
    if sta_state() != StaState::Connected {
        return 0;
    }
    let mut r: wifi_ap_record_t = Default::default();
    if unsafe { esp_wifi_sta_get_ap_info(&mut r) } == ESP_OK {
        r.rssi as i32
    } else {
        0
    }
}

/// Keeps the Wi-Fi driver, event subscriptions, timer and mDNS alive.
pub struct Net {
    _wifi: Arc<Mutex<EspWifi<'static>>>,
    _subs: (EspSubscription<'static, System>, EspSubscription<'static, System>),
    _mdns: Option<EspMdns>,
}

fn start_ap() {
    if ap_active() {
        return;
    }
    let ssid = ap_ssid();
    unsafe {
        let mut mode: wifi_mode_t = 0;
        esp_wifi_get_mode(&mut mode);
        esp_wifi_set_mode(if mode == wifi_mode_t_WIFI_MODE_STA {
            wifi_mode_t_WIFI_MODE_APSTA
        } else {
            wifi_mode_t_WIFI_MODE_AP
        });
        let mut c: wifi_config_t = core::mem::zeroed();
        let ap = &mut c.ap;
        ap.ssid[..ssid.len()].copy_from_slice(ssid.as_bytes());
        ap.ssid_len = ssid.len() as u8;
        ap.password[..AP_PASS.len()].copy_from_slice(AP_PASS.as_bytes());
        ap.authmode = wifi_auth_mode_t_WIFI_AUTH_WPA2_PSK;
        ap.max_connection = 2;
        ap.channel = 1;
        esp_wifi_set_config(wifi_interface_t_WIFI_IF_AP, &mut c);
    }
    AP_ACTIVE.store(true, Ordering::Relaxed);
    crate::tune::apply_wifi(); // setup AP runs at full transmit power
    log::warn!("setup AP '{ssid}' (pass {AP_PASS}) at {}", ap_url());
}

/// Address of the setup AP's web page (the AP netif's own IP; esp-idf-svc's default is 192.168.71.1).
static AP_IP: Mutex<String> = Mutex::new(String::new());

pub fn ap_url() -> String {
    let ip = AP_IP.lock().unwrap();
    format!("http://{}", if ip.is_empty() { "192.168.71.1" } else { ip.as_str() })
}

/// mDNS name. Since 2026-12-21 the 7" P4 panel is the main one and answers `domus.local` (bookmarks,
/// OTA scripts); the S3 panels are `domus3.local`.
#[cfg(not(esp32p4))]
pub const HOST: &str = "domus3";
#[cfg(esp32p4)]
pub const HOST: &str = "domus";
/// Former names still answered: S3 was "NVR Panel" (`nvr-panel.local`), P4 was `domus7.local`.
#[cfg(not(esp32p4))]
const OLD_HOST: &core::ffi::CStr = c"nvr-panel";
#[cfg(esp32p4)]
const OLD_HOST: &core::ffi::CStr = c"domus7";

fn stop_ap() {
    if !ap_active() {
        return;
    }
    unsafe { esp_wifi_set_mode(wifi_mode_t_WIFI_MODE_STA) };
    AP_ACTIVE.store(false, Ordering::Relaxed);
    crate::tune::apply_wifi(); // back to the configured transmit power
}

fn wifi_connect() {
    unsafe { esp_wifi_connect() };
}

/// The Wi-Fi settings were saved: join the new network without a reboot. The setup AP stays up
/// until the station gets an address (the phone that sent the settings keeps its page meanwhile),
/// and comes back after STA_FAIL_AP when a new network cannot be joined. Empty SSID = forget the
/// network and open the setup AP.
pub fn wifi_reconfigure() {
    let cfg = config::get();
    log::warn!("wifi: settings changed, joining '{}' without a reboot", cfg.wifi_ssid);
    unsafe {
        esp_wifi_disconnect();
        if cfg.wifi_ssid.is_empty() {
            set_sta(StaState::Idle);
            IP.lock().unwrap().clear();
            arm_ap_timer(false);
            start_ap();
            return;
        }
        let mut mode: wifi_mode_t = 0;
        esp_wifi_get_mode(&mut mode);
        if mode == wifi_mode_t_WIFI_MODE_AP {
            // the station interface starts now; StaStarted then connects
            esp_wifi_set_mode(wifi_mode_t_WIFI_MODE_APSTA);
        }
        let mut c: wifi_config_t = core::mem::zeroed();
        let sta = &mut c.sta;
        let (ssid, pass) = (cfg.wifi_ssid.as_bytes(), cfg.wifi_pass.as_bytes());
        sta.ssid[..ssid.len().min(32)].copy_from_slice(&ssid[..ssid.len().min(32)]);
        sta.password[..pass.len().min(64)].copy_from_slice(&pass[..pass.len().min(64)]);
        // same as the boot-time ClientConfiguration: every channel, strongest access point first
        sta.scan_method = wifi_scan_method_t_WIFI_ALL_CHANNEL_SCAN;
        sta.sort_method = wifi_sort_method_t_WIFI_CONNECT_AP_BY_SIGNAL;
        sta.threshold.authmode = if pass.is_empty() { wifi_auth_mode_t_WIFI_AUTH_OPEN } else { wifi_auth_mode_t_WIFI_AUTH_WPA_PSK };
        esp_wifi_set_config(wifi_interface_t_WIFI_IF_STA, &mut c);
        set_sta(StaState::Connecting);
        IP.lock().unwrap().clear();
        joining(&cfg.wifi_ssid, &cfg.wifi_pass);
        wifi_connect();
    }
}

pub fn start(modem: Modem<'static>, sysloop: EspSystemEventLoop) -> anyhow::Result<Net> {
    let cfg = config::get();
    // No NVS for the driver: credentials come from our own config (WIFI_STORAGE_RAM).
    let wifi = EspWifi::new(modem, sysloop.clone(), None)?;
    if let Ok(i) = wifi.ap_netif().get_ip_info() {
        *AP_IP.lock().unwrap() = i.ip.to_string();
    }
    let wifi = Arc::new(Mutex::new(wifi));

    let mut mac = [0u8; 6];
    #[cfg(not(esp32p4))]
    unsafe { esp_read_mac(mac.as_mut_ptr(), esp_mac_type_t_ESP_MAC_WIFI_SOFTAP) };
    // P4: no Wi-Fi MAC in its eFuse, the radio is the ESP32-C6's: ask it (esp_wifi_remote)
    #[cfg(esp32p4)]
    unsafe { esp_wifi_get_mac(wifi_interface_t_WIFI_IF_AP, mac.as_mut_ptr()) };
    *AP_SSID.lock().unwrap() = format!("Domus-{:02X}{:02X}", mac[4], mac[5]);

    let client = (!cfg.wifi_ssid.is_empty()).then(|| ClientConfiguration {
        ssid: cfg.wifi_ssid.as_str().try_into().unwrap_or_default(),
        password: cfg.wifi_pass.as_str().try_into().unwrap_or_default(),
        auth_method: if cfg.wifi_pass.is_empty() { AuthMethod::None } else { AuthMethod::WPA },
        scan_method: ScanMethod::CompleteScan(ScanSortMethod::Signal),
        ..Default::default()
    });

    crate::spawn_psram(c"ap_timer", 3072, 3, None, ap_timer_task);

    let wifi_sub = sysloop.subscribe::<WifiEvent, _>(move |ev| match ev {
        WifiEvent::StaStarted => {
            set_sta(StaState::Connecting);
            wifi_connect();
        }
        WifiEvent::StaDisconnected(d) => {
            log::warn!("disconnected (reason {}), retrying", d.reason());
            set_sta(StaState::Connecting);
            IP.lock().unwrap().clear();
            wifi_connect();
        }
        _ => {}
    })?;

    let ip_sub = sysloop.subscribe::<IpEvent, _>(move |ev| {
        if let IpEvent::DhcpIpAssigned(a) = ev {
            let ip: Ipv4Addr = a.ip();
            *IP.lock().unwrap() = ip.to_string();
            set_sta(StaState::Connected);
            old_host_alias(ip);
            crate::weather::kick();
            crate::market::kick();
            arm_ap_timer(false);
            JOINED.store(true, Ordering::Relaxed);
            stop_ap();
            log::info!("got ip {ip}");
        }
    })?;

    {
        let mut w = wifi.lock().unwrap();
        match &client {
            Some(c) => {
                w.set_configuration(&Configuration::Client(c.clone()))?;
                joining(&cfg.wifi_ssid, &cfg.wifi_pass);
            }
            None => start_ap(),
        }
        w.start()?;
    }

    let mdns = match EspMdns::take() {
        Ok(mut m) => {
            let _ = m.set_hostname(HOST);
            let _ = m.add_service(None, "_http", "_tcp", 80, &[]);
            if let Ok(ip) = IP.lock().unwrap().parse::<Ipv4Addr>() {
                old_host_alias(ip);
            }
            Some(m)
        }
        Err(e) => {
            log::warn!("mdns: {e}");
            None
        }
    };

    Ok(Net { _wifi: wifi, _subs: (wifi_sub, ip_sub), _mdns: mdns })
}

/// Keep answering the former name (OLD_HOST) too, so old bookmarks and OTA scripts still find it.
/// Called on every new IP and once mDNS is up (whichever comes last does the work; before mDNS
/// starts it fails).
fn old_host_alias(ip: Ipv4Addr) {
    const OLD: &core::ffi::CStr = OLD_HOST;
    let addr = mdns_ip_addr_t {
        addr: esp_ip_addr_t {
            u_addr: _ip_addr__bindgen_ty_1 { ip4: esp_ip4_addr_t { addr: u32::from_le_bytes(ip.octets()) } },
            type_: ESP_IPADDR_TYPE_V4 as u8,
        },
        next: core::ptr::null_mut(),
        // newer mDNS (P4 build) also has a per-address `ttl`: 0 = default
        ..Default::default()
    };
    // mDNS copies the address list.
    unsafe {
        if mdns_hostname_exists(OLD.as_ptr()) {
            mdns_delegate_hostname_set_address(OLD.as_ptr(), &addr);
        } else {
            mdns_delegate_hostname_add(OLD.as_ptr(), &addr);
        }
    }
}

// ---------------------------------------------------------------- roaming
//
// The driver picks the strongest access point only while connecting and then stays on it. With
// several access points sharing one SSID the panel can end up on a far one (−75 dBm next to the
// router) and keep it for days. When the signal stays weak, scan once; if an access point of the
// same network is much stronger, drop the link and let the reconnect (complete scan, sorted by
// signal) pick it.

/// Signal at or below this counts as weak,
const ROAM_WEAK_DBM: i32 = -70;
/// for this many seconds in a row before a scan,
const ROAM_WEAK_SECS: u32 = 120;
/// a candidate must be at least this much stronger,
const ROAM_GAIN_DB: i32 = 15;
/// and scans are at least this far apart (each one stalls the video for ~2 s).
const ROAM_SCAN_GAP: Duration = Duration::from_secs(600);

static ROAM_WEAK_S: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static ROAM_LAST_SCAN: Mutex<Option<Instant>> = Mutex::new(None);

/// Called once a second by sysmon.
pub fn roam_check() {
    let cur = rssi();
    if config::get().wifi_roam == 0 || cur == 0 || cur > ROAM_WEAK_DBM {
        ROAM_WEAK_S.store(0, Ordering::Relaxed);
        return;
    }
    if ROAM_WEAK_S.fetch_add(1, Ordering::Relaxed) + 1 < ROAM_WEAK_SECS {
        return;
    }
    {
        let mut last = ROAM_LAST_SCAN.lock().unwrap();
        if last.is_some_and(|t| t.elapsed() < ROAM_SCAN_GAP) {
            return;
        }
        *last = Some(Instant::now());
    }
    ROAM_WEAK_S.store(0, Ordering::Relaxed);

    let mut me: wifi_ap_record_t = Default::default();
    if unsafe { esp_wifi_sta_get_ap_info(&mut me) } != ESP_OK {
        return;
    }
    let mut sc: wifi_scan_config_t = Default::default();
    sc.ssid = me.ssid.as_mut_ptr(); // only our network
    sc.scan_type = wifi_scan_type_t_WIFI_SCAN_TYPE_ACTIVE;
    sc.scan_time.active.min = 0;
    sc.scan_time.active.max = 120;
    if unsafe { esp_wifi_scan_start(&sc, true) } != ESP_OK {
        log::warn!("roam: quét Wi-Fi không được");
        return;
    }
    let mut n: u16 = 16;
    let mut recs: Vec<wifi_ap_record_t> = vec![Default::default(); n as usize];
    if unsafe { esp_wifi_scan_get_ap_records(&mut n, recs.as_mut_ptr()) } != ESP_OK {
        return;
    }
    recs.truncate(n as usize);
    let best = recs.iter().filter(|r| r.bssid != me.bssid).max_by_key(|r| r.rssi);
    let mac = |b: &[u8; 6]| b.iter().map(|x| format!("{x:02X}")).collect::<Vec<_>>().join(":");
    match best {
        Some(b) if b.rssi as i32 >= cur + ROAM_GAIN_DB => {
            log::warn!(
                "roam: sóng {cur} dBm ({} kênh {}), có điểm phát {} kênh {} mạnh hơn ({} dBm), kết nối lại",
                mac(&me.bssid),
                me.primary,
                mac(&b.bssid),
                b.primary,
                b.rssi
            );
            unsafe { esp_wifi_disconnect() }; // StaDisconnected -> reconnect picks the strongest
        }
        _ => log::info!(
            "roam: sóng {cur} dBm, không có điểm phát nào mạnh hơn {ROAM_GAIN_DB} dB ({} điểm cùng mạng)",
            recs.len()
        ),
    }
}
