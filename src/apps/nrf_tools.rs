//! NRF24 channel jammers (parity: `src-arduino/rf/nrf24.cpp`).
//!
//! Each menu entry selects a fixed channel set and sweeps it forever, keeping
//! both radios transmitting on adjacent channels. BACK powers both radios down
//! and returns to the menu.
//!
//! The Arduino `NRFToolsMenu` has a fall-through bug that makes `Zigbee` and
//! `RC` no-ops; the Rust port wires both to their channel tables as intended
//! (see `docs/rust-port-plan.md` §2.3).

use esp_idf_hal::delay::FreeRtos;
use esp_idf_svc::sys::esp_timer_get_time;

use crate::apps::{App, AppCtx, AppResult};
use crate::drivers::buttons::debounce;

/// Channel tables copied verbatim from `rf/nrf24.cpp`.
const BLE_CHANNELS: &[u8] = &[2, 26, 80];
const BLUETOOTH_CHANNELS: &[u8] = &[
    32, 34, 46, 48, 50, 52, 0, 1, 2, 4, 6, 8, 22, 24, 26, 28, 30, 74, 76, 78, 80,
];
const WIFI_CHANNELS: &[u8] = &[12, 17, 22, 27, 32, 37, 42, 47, 52, 57, 62, 67, 72];
const USB_WIRELESS_CHANNELS: &[u8] = &[40, 50, 60];
const VIDEO_TX_CHANNELS: &[u8] = &[70, 75, 80];
const ZIGBEE_CHANNELS: &[u8] = &[11, 15, 20, 25];
const RC_CHANNELS: &[u8] = &[1, 3, 5, 7];

/// Arduino `const char payload[] = "xxxxxxxxxxxxxxxx";` — 16 bytes plus the
/// implicit NUL, which `sizeof(payload)` passes to `writeFast`.
const PAYLOAD: &[u8] = b"xxxxxxxxxxxxxxxx\0";

pub struct NrfTools {
    name: &'static str,
    channels: &'static [u8],
}

impl NrfTools {
    /// Map an NRF Tools submenu index to its channel set.
    pub fn for_index(index: usize) -> Option<Self> {
        let (name, channels) = match index {
            0 => ("BLE", BLE_CHANNELS),
            1 => ("Bluetooth", BLUETOOTH_CHANNELS),
            2 => ("WiFi", WIFI_CHANNELS),
            3 => ("USB Wireless", USB_WIRELESS_CHANNELS),
            4 => ("Video TX", VIDEO_TX_CHANNELS),
            5 => ("Zigbee", ZIGBEE_CHANNELS),
            6 => ("RC", RC_CHANNELS),
            _ => return None,
        };

        Some(Self { name, channels })
    }
}

impl App for NrfTools {
    fn run(&mut self, ctx: &mut AppCtx) -> AppResult {
        if let Err(err) = ctx.board.nrf1.begin() {
            log::error!("NRF1 init failed: {err}");
        }
        if let Err(err) = ctx.board.nrf2.begin() {
            log::error!("NRF2 init failed: {err}");
        }
        log::info!("NRF jammer started: {}", self.name);

        ctx.display.clear();
        ctx.display.text(0, 15, "NRF24 Jammer");
        ctx.display.text(0, 35, self.name);
        ctx.display.text(0, 55, "BACK = Exit");
        ctx.display.flush();

        let mut last_yield = unsafe { esp_timer_get_time() };

        loop {
            for (i, &channel1) in self.channels.iter().enumerate() {
                let channel2 = self.channels[(i + 1) % self.channels.len()];

                let _ = ctx.board.nrf1.set_channel(channel1);
                let _ = ctx.board.nrf2.set_channel(channel2);
                let _ = ctx.board.nrf1.write_fast(PAYLOAD);
                let _ = ctx.board.nrf2.write_fast(PAYLOAD);
            }

            if ctx.buttons.back() {
                log::info!("NRF jammer stopped: {}", self.name);
                let _ = ctx.board.nrf1.power_down();
                let _ = ctx.board.nrf2.power_down();
                debounce();
                return AppResult::Back;
            }

            // Arduino's loop never yields. Yield about once a second so the
            // ESP-IDF task watchdog sees the IDLE task, without paying a
            // 10 ms tick on every sweep (which would gut the duty cycle).
            let now = unsafe { esp_timer_get_time() };
            if now - last_yield >= 1_000_000 {
                last_yield = now;
                FreeRtos::delay_ms(1);
            }
        }
    }
}
