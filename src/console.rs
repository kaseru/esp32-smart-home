//! Tiny serial console on UART0 (the CH340 port; on the P4 7" board: the USB-Serial/JTAG port, ttyACM0):
//!   cfg                -> print config (secrets masked)
//!   cfg {"key":...}    -> merge + save, applied at once (Wi-Fi, NVR, Tuya, gateway reconnect)
//!   hw                 -> print the hardware setup (board, pins)
//!   hw {"board":...}   -> check + save, then reboot ("hw zc154" / "hw s3_35" = preset)
//!   heap               -> internal RAM by block size, largest blocks, task stacks
//!   tunnel             -> Cloudflare Tunnel state (build with --features tunnel)
//!   tunnel <token>     -> save + connect (or the whole `cloudflared ... --token xxx` line); `tunnel off` forgets it;
//!                         `tunnel pause` / `tunnel resume` stop / restart it, token kept (RAM only)
//!   users              -> web accounts (users.rs)
//!   users {"op":...}   -> add / edit / del, as POST /api/users; forgotten password:
//!                         users {"op":"edit","id":"<id>","pass":"<new>"}
//!   reboot

use std::io::Write;

use esp_idf_svc::sys::*;

use crate::{config, web};

const CMD_LINE_MAX: usize = 1024;

fn handle(line: &str) {
    let line = line.trim_start_matches(' ');
    if let Some(arg) = line.strip_prefix("users") {
        let arg = arg.trim();
        if arg.is_empty() {
            println!("USERS {}", crate::users::list_json(""));
            return;
        }
        let Ok(j) = serde_json::from_str::<serde_json::Value>(arg) else {
            println!("ERR bad json");
            return;
        };
        // NVS write on the main task: this thread's stack is in PSRAM
        match crate::on_main(move || crate::users::apply(&j)) {
            Some(Ok(())) => println!("OK {}", crate::users::list_json("")),
            Some(Err(e)) => println!("ERR {e}"),
            None => println!("ERR busy"),
        }
        return;
    }
    if let Some(arg) = line.strip_prefix("cfg") {
        let arg = arg.trim_start_matches(' ');
        if !arg.is_empty() {
            let Ok(j) = serde_json::from_str::<serde_json::Value>(arg) else {
                println!("ERR bad json");
                return;
            };
            // NVS write on the main task: this thread's stack is in PSRAM
            let before = config::get().to_json(false);
            let Some((n, ok)) = crate::on_main(move || config::apply_and_save(&j)) else {
                println!("ERR busy");
                return;
            };
            println!("{} {} keys", if ok { "OK" } else { "ERR save" }, n);
            if ok {
                // applied at once, like the web page (web::apply_live)
                let after = config::get().to_json(false);
                let changed: Vec<String> = after
                    .as_object()
                    .map(|a| a.iter().filter(|(k, v)| before.get(k.as_str()) != Some(*v)).map(|(k, _)| k.clone()).collect())
                    .unwrap_or_default();
                web::apply_live(&changed);
            }
        } else {
            println!("CFG {}", config::get().to_json(true));
        }
    } else if let Some(arg) = line.strip_prefix("hw") {
        let arg = arg.trim();
        if arg.is_empty() {
            println!("HW {}", crate::board::status_json());
        } else {
            let j = match crate::board::Hw::preset(arg) {
                Some(p) => p.to_json(),
                None => match serde_json::from_str::<serde_json::Value>(arg) {
                    Ok(j) => j,
                    Err(_) => {
                        println!("ERR bad json");
                        return;
                    }
                },
            };
            match crate::on_main(move || crate::board::save(&j).map(|_| ())).unwrap_or(Err("busy".into())) {
                Ok(()) => {
                    println!("OK");
                    web::request_reboot();
                }
                Err(e) => println!("ERR {e}"),
            }
        }
    } else if let Some(arg) = line.strip_prefix("tunnel") {
        let arg = arg.trim();
        if arg.is_empty() {
            println!("{}", crate::tunnel::status_line());
        } else if arg == "pause" || arg == "resume" {
            crate::tunnel::pause(arg == "pause");
            println!("OK");
        } else {
            // NVS write on the main task: this thread's stack is in PSRAM
            let arg = arg.to_string();
            match crate::on_main(move || crate::tunnel::save_token(&arg)).unwrap_or(Err("busy".into())) {
                Ok(()) => println!("OK"),
                Err(e) => println!("ERR {e}"),
            }
        }
    } else if line == "heap" {
        heap_report();
    } else if line == "reboot" {
        web::request_reboot();
    } else if !line.is_empty() {
        println!("ERR unknown command");
    }
    let _ = std::io::stdout().flush();
}

// ---------------------------------------------------------------- heap report (diagnostics)
//
// Walks the internal heap: used bytes by block size class and the largest used blocks (task
// stacks, DMA buffers, driver tables). The walk callback runs under the heap lock: it only fills
// a fixed static, no allocation. (CONFIG_HEAP_TASK_TRACKING would also give the owner task, but
// on IDF 5.5 it crashes this firmware: heap_caps_update_per_task_info_free from esp_timer.)

const BIG: usize = 40;
/// Size classes: <=64, <=256, <=1024, <=4096, bigger.
const CLASS: [usize; 4] = [64, 256, 1024, 4096];

struct Walk {
    class: [(usize, usize); 5], // (bytes, blocks)
    big: [usize; BIG],
    used: usize,
    free: usize,
    nfree: usize,
    largest_free: usize,
}

const WALK0: Walk = Walk { class: [(0, 0); 5], big: [0; BIG], used: 0, free: 0, nfree: 0, largest_free: 0 };
static mut WALK: Walk = WALK0;

unsafe extern "C" fn walker(_h: walker_heap_into_t, b: walker_block_info_t, _u: *mut core::ffi::c_void) -> bool {
    let w = unsafe { &mut *core::ptr::addr_of_mut!(WALK) };
    if !b.used {
        w.free += b.size;
        w.nfree += 1;
        w.largest_free = w.largest_free.max(b.size);
        return true;
    }
    w.used += b.size;
    let c = CLASS.iter().position(|&m| b.size <= m).unwrap_or(CLASS.len());
    w.class[c].0 += b.size;
    w.class[c].1 += 1;
    let (mi, m) = w.big.iter().enumerate().min_by_key(|(_, x)| **x).map(|(i, x)| (i, *x)).unwrap();
    if b.size > m {
        w.big[mi] = b.size;
    }
    true
}

fn heap_report() {
    let w = unsafe {
        let w = &mut *core::ptr::addr_of_mut!(WALK);
        *w = WALK0;
        heap_caps_walk(MALLOC_CAP_INTERNAL, Some(walker), core::ptr::null_mut());
        &*w
    };
    println!("HEAP internal used {} free {} in {} blocks, largest free {}", w.used, w.free, w.nfree, w.largest_free);
    let names = ["<=64", "<=256", "<=1024", "<=4096", ">4096"];
    for (i, c) in w.class.iter().enumerate() {
        println!("CLASS {:>7} {:>7} B {:>5} blocks", names[i], c.0, c.1);
    }
    let mut big: Vec<_> = w.big.iter().copied().filter(|b| *b > 0).collect();
    big.sort_unstable_by(|a, b| b.cmp(a));
    println!("BLOCKS {big:?}");
    let n = unsafe { uxTaskGetNumberOfTasks() } as usize + 4;
    let mut v: Vec<TaskStatus_t> = vec![Default::default(); n];
    let got = unsafe { uxTaskGetSystemState(v.as_mut_ptr(), n as _, core::ptr::null_mut()) } as usize;
    for t in &v[..got] {
        let nm = unsafe { core::ffi::CStr::from_ptr(t.pcTaskName) }.to_string_lossy();
        let base = t.pxStackBase as usize;
        println!("TASK {:<16} internal_stack {} free {}", nm, crate::sysmon::is_internal(base), t.usStackHighWaterMark);
    }
    println!("HEAP END");
}

fn task() {
    let mut line: Vec<u8> = Vec::with_capacity(CMD_LINE_MAX);
    let mut ch = 0u8;
    loop {
        #[cfg(not(esp32p4))]
        let n = unsafe {
            uart_read_bytes(uart_port_t_UART_NUM_0 as _, (&mut ch as *mut u8).cast(), 1, TickType_t::MAX)
        };
        #[cfg(esp32p4)]
        let n = unsafe { usb_serial_jtag_read_bytes((&mut ch as *mut u8).cast(), 1, TickType_t::MAX) };
        if n != 1 {
            continue;
        }
        if ch == b'\r' || ch == b'\n' {
            if !line.is_empty() {
                handle(&String::from_utf8_lossy(&line));
            }
            line.clear();
        } else if line.len() < CMD_LINE_MAX - 1 {
            line.push(ch);
        }
    }
}

pub fn start() {
    #[cfg(not(esp32p4))]
    unsafe { uart_driver_install(uart_port_t_UART_NUM_0 as _, 2048, 0, 0, core::ptr::null_mut(), 0) };
    // The driver is only used to read. Log output keeps the default (driver-less) path, which drops
    // bytes when no computer is attached instead of blocking (a wall panel runs on a power-only cable).
    #[cfg(esp32p4)]
    unsafe {
        let mut c = usb_serial_jtag_driver_config_t { tx_buffer_size: 256, rx_buffer_size: 256 };
        usb_serial_jtag_driver_install(&mut c);
    }
    // measured peak ~2 KB; NVS writes go through crate::on_main, so the stack can be in PSRAM (v0.7.37)
    crate::spawn_psram(c"console", 4096, 3, None, task);
}
