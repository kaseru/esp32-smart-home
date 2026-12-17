//! Three active-low push buttons, polled every 10 ms with debounce + long-press detection.

use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::time::{Duration, Instant};

use esp_idf_svc::sys::*;


#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Btn {
    Left = 0,
    Mid = 1,
    Right = 2,
}
pub const BTN_COUNT: usize = 3;
const ALL: [Btn; BTN_COUNT] = [Btn::Left, Btn::Mid, Btn::Right];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BtnEv {
    Down,
    Click,
    Long,
    Up,
}

#[derive(Clone, Copy, Debug)]
pub struct BtnEvent {
    pub id: Btn,
    pub ev: BtnEv,
}

const LONG: Duration = Duration::from_millis(1000);

/// Pins of the left / middle / right buttons (-1 = not fitted).
fn pins() -> [i32; BTN_COUNT] {
    crate::board::hw().btn
}

fn task(tx: SyncSender<BtnEvent>) {
    let pins = pins();
    let post = |id, ev| {
        let _ = tx.try_send(BtnEvent { id, ev });
    };
    let mut down = [false; BTN_COUNT];
    let mut long_sent = [false; BTN_COUNT];
    let mut stable = [0u8; BTN_COUNT];
    let mut since = [Instant::now(); BTN_COUNT];
    loop {
        std::thread::sleep(Duration::from_millis(10));
        let now = Instant::now();
        for i in 0..BTN_COUNT {
            let raw = pins[i] >= 0 && unsafe { gpio_get_level(pins[i]) } == 0; // active low
            if raw != down[i] {
                stable[i] += 1;
                if stable[i] < 3 {
                    continue; // 30 ms debounce
                }
                stable[i] = 0;
                down[i] = raw;
                if raw {
                    since[i] = now;
                    long_sent[i] = false;
                    post(ALL[i], BtnEv::Down);
                } else {
                    if !long_sent[i] {
                        post(ALL[i], BtnEv::Click);
                    }
                    post(ALL[i], BtnEv::Up);
                }
            } else {
                stable[i] = 0;
                if down[i] && !long_sent[i] && now - since[i] >= LONG {
                    long_sent[i] = true;
                    post(ALL[i], BtnEv::Long);
                }
            }
        }
    }
}

/// Starts the polling task; events are delivered on the returned channel.
pub fn start() -> Receiver<BtnEvent> {
    let io = gpio_config_t {
        pin_bit_mask: pins().iter().filter(|p| **p >= 0).fold(0u64, |m, p| m | (1u64 << p)),
        mode: gpio_mode_t_GPIO_MODE_INPUT,
        pull_up_en: gpio_pullup_t_GPIO_PULLUP_ENABLE,
        ..Default::default()
    };
    if io.pin_bit_mask != 0 {
        unsafe { gpio_config(&io) };
    }
    let (tx, rx) = sync_channel(16);
    crate::spawn_psram(c"buttons", 3072, 6, None, move || task(tx));
    rx
}
