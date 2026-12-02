//! WiFi access-point scan (parity: `src-arduino/wifi/wifi_scan.cpp`).
//!
//! Scans once on entry, then shows a 3-row scrolling list with a `n/total`
//! counter, the selected SSID inverted, and RSSI in parentheses. SELECT shows
//! a details card for 3 s; BACK returns to the menu and stops the radio.

use esp_idf_hal::delay::FreeRtos;
use esp_idf_svc::sys::EspError;
use esp_idf_svc::wifi::{AuthMethod, ClientConfiguration, Configuration, EspWifi};

use crate::apps::{App, AppCtx, AppResult};
use crate::drivers::buttons::debounce;
use crate::drivers::display::Display;
use crate::ui::widgets;

/// Arduino `MAX_NETWORKS`.
const MAX_NETWORKS: usize = 30;

struct Net {
    ssid: heapless::String<32>,
    rssi: i8,
    channel: u8,
    encrypted: bool,
}

pub struct WifiScan;

impl App for WifiScan {
    fn run(&mut self, ctx: &mut AppCtx) -> AppResult {
        ctx.display.clear();
        ctx.display.text(10, 30, "Scanning WiFi...");
        ctx.display.flush();

        let mut nets: heapless::Vec<Net, MAX_NETWORKS> = heapless::Vec::new();

        let scan = match ctx.board.wifi() {
            Some(wifi) => scan_networks(wifi, &mut nets).map_err(|err| {
                log::error!("WiFi scan failed: {err}");
            }),
            None => {
                log::error!("WiFi driver unavailable");
                Err(())
            }
        };

        // Stop the radio on the way out; the next scan reconfigures it.
        if let Some(wifi) = ctx.board.wifi() {
            let _ = wifi.stop();
        }

        if scan.is_err() {
            crate::apps::notice(ctx, "WiFi scan failed", "BACK to return");
            return AppResult::Back;
        }

        if nets.is_empty() {
            ctx.display.clear();
            ctx.display.text(0, 30, "No networks");
            ctx.display.text(0, 45, "Press BACK");
            ctx.display.flush();
            crate::apps::wait_for_back(ctx);
            return AppResult::Back;
        }

        let mut selected = 0usize;
        draw_list(ctx.display, &nets, selected);

        loop {
            if ctx.buttons.back() {
                debounce();
                return AppResult::Back;
            } else if ctx.buttons.down() && selected + 1 < nets.len() {
                selected += 1;
                draw_list(ctx.display, &nets, selected);
                debounce();
            } else if ctx.buttons.up() && selected > 0 {
                selected -= 1;
                draw_list(ctx.display, &nets, selected);
                debounce();
            } else if ctx.buttons.select() {
                draw_details(ctx.display, &nets[selected]);
                FreeRtos::delay_ms(3000);
                draw_list(ctx.display, &nets, selected);
                debounce();
            } else {
                FreeRtos::delay_ms(20);
            }
        }
    }
}

/// Configure the shared driver for a client-mode scan, scan, and copy the
/// first `MAX_NETWORKS` results out (Arduino `wifi_scan_start`).
fn scan_networks(
    wifi: &mut EspWifi<'static>,
    nets: &mut heapless::Vec<Net, MAX_NETWORKS>,
) -> Result<(), EspError> {
    let _ = wifi.stop();
    wifi.set_configuration(&Configuration::Client(ClientConfiguration::default()))?;
    wifi.start()?;
    // Arduino `WiFi.disconnect()`: drop any association left over from an
    // earlier app before scanning. Harmless (and returns NOT_CONNECT) when the
    // station is already idle.
    let _ = wifi.disconnect();
    FreeRtos::delay_ms(100);

    // Fixed-capacity result set: no heap churn, and `scan_n` caps the fetch at
    // `MAX_NETWORKS` like Arduino's `min(n, MAX_NETWORKS)`.
    let (aps, _found) = wifi.scan_n::<MAX_NETWORKS>()?;
    log::info!("wifi scan: {} network(s)", aps.len());
    for ap in &aps {
        let _ = nets.push(Net {
            ssid: ap.ssid.clone(),
            rssi: ap.signal_strength,
            channel: ap.channel,
            // Arduino: `encryptionType(i) != WIFI_AUTH_OPEN`.
            encrypted: ap.auth_method != Some(AuthMethod::None),
        });
    }

    Ok(())
}

/// Three visible rows, first row inverted; `n/total` in the 5x8 font
/// (Arduino `wifi_scan_draw`).
fn draw_list(d: &mut Display, nets: &[Net], selected: usize) {
    d.clear();
    d.text_small(0, 8, &format!("{}/{}", selected + 1, nets.len()));

    for row in 0..3 {
        let idx = selected + row;
        if idx >= nets.len() {
            break;
        }

        let net = &nets[idx];
        let mut label: String = net.ssid.chars().take(10).collect();
        if net.ssid.chars().count() > 10 {
            label.push_str("..");
        }
        label.push_str(&format!(" ({})", net.rssi));

        widgets::row(d, 22 + row as i32 * 14, &label, row == 0);
    }

    d.flush();
}

/// Details card shown for 3 s on SELECT (Arduino `wifi_drawDetails`).
fn draw_details(d: &mut Display, net: &Net) {
    d.clear();
    d.text_small(0, 10, net.ssid.as_str());
    d.text_small(0, 20, &format!("RSSI: {}", net.rssi));
    d.text_small(0, 30, &format!("CH: {}", net.channel));
    d.text_small(0, 40, if net.encrypted { "Secured" } else { "Open" });
    d.flush();
}
