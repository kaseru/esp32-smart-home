//! Tiny serial console on UART0 (the CH340 port):
//!   cfg                -> print config (secrets masked)
//!   cfg {"key":...}    -> merge + save, then reboot
//!   hw                 -> print the hardware setup (board, pins)
//!   hw {"board":...}   -> check + save, then reboot ("hw zc154" / "hw s3_35" = preset)
//!   reboot

use std::io::Write;

use esp_idf_svc::sys::*;

use crate::{config, web};

const CMD_LINE_MAX: usize = 1024;

fn handle(line: &str) {
    let line = line.trim_start_matches(' ');
    if let Some(arg) = line.strip_prefix("cfg") {
        let arg = arg.trim_start_matches(' ');
        if !arg.is_empty() {
            let Ok(j) = serde_json::from_str::<serde_json::Value>(arg) else {
                println!("ERR bad json");
                return;
            };
            let (n, ok) = config::apply_and_save(&j);
            println!("{} {} keys", if ok { "OK" } else { "ERR save" }, n);
            if ok {
                web::request_reboot();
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
            match crate::board::save(&j) {
                Ok(_) => {
                    println!("OK");
                    web::request_reboot();
                }
                Err(e) => println!("ERR {e}"),
            }
        }
    } else if line == "reboot" {
        web::request_reboot();
    } else if !line.is_empty() {
        println!("ERR unknown command");
    }
    let _ = std::io::stdout().flush();
}

fn task() {
    let mut line: Vec<u8> = Vec::with_capacity(CMD_LINE_MAX);
    let mut ch = 0u8;
    loop {
        let n = unsafe {
            uart_read_bytes(uart_port_t_UART_NUM_0 as _, (&mut ch as *mut u8).cast(), 1, TickType_t::MAX)
        };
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
    unsafe { uart_driver_install(uart_port_t_UART_NUM_0 as _, 2048, 0, 0, core::ptr::null_mut(), 0) };
    crate::spawn(c"console", 4096, 3, None, task); // measured peak ~1.7 KB; writes NVS -> internal RAM
}
