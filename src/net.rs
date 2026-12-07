//! Wi-Fi: station with automatic reconnect; opens a setup access point when there is no
//! configured network or the station has not been connected for 45 s.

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
/// Open the setup AP if the station can't connect for this long.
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

fn ap_timer_task() {
    loop {
        std::thread::sleep(Duration::from_millis(500));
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
    log::warn!("setup AP '{ssid}' (pass {AP_PASS}) at http://192.168.4.1");
}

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

pub fn start(modem: Modem<'static>, sysloop: EspSystemEventLoop) -> anyhow::Result<Net> {
    let cfg = config::get();
    // No NVS for the driver: credentials come from our own config (WIFI_STORAGE_RAM).
    let wifi = EspWifi::new(modem, sysloop.clone(), None)?;
    let wifi = Arc::new(Mutex::new(wifi));

    let mut mac = [0u8; 6];
    unsafe { esp_read_mac(mac.as_mut_ptr(), esp_mac_type_t_ESP_MAC_WIFI_SOFTAP) };
    *AP_SSID.lock().unwrap() = format!("NVR-Panel-{:02X}{:02X}", mac[4], mac[5]);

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
            if sta_state() == StaState::Connected {
                arm_ap_timer(true);
            }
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
            arm_ap_timer(false);
            stop_ap();
            log::info!("got ip {ip}");
        }
    })?;

    {
        let mut w = wifi.lock().unwrap();
        match &client {
            Some(c) => {
                w.set_configuration(&Configuration::Client(c.clone()))?;
                arm_ap_timer(true);
            }
            None => start_ap(),
        }
        w.start()?;
    }

    let mdns = match EspMdns::take() {
        Ok(mut m) => {
            let _ = m.set_hostname("nvr-panel");
            let _ = m.add_service(None, "_http", "_tcp", 80, &[]);
            Some(m)
        }
        Err(e) => {
            log::warn!("mdns: {e}");
            None
        }
    };

    Ok(Net { _wifi: wifi, _subs: (wifi_sub, ip_sub), _mdns: mdns })
}
