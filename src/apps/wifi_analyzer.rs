//! WiFi packet analyzer (parity: `src-arduino/wifi/wifi_analyzer.cpp`).
//!
//! Puts the shared WiFi driver into `WIFI_MODE_NULL`, enables promiscuous mode
//! with a minimal `#[no_mangle]`-free C callback that counts management/data/
//! control frames in an atomic, then hops channels 1..13 once a second while
//! scrolling a 128-point packet graph.
//!
//! Unlike the Arduino build this never deinits the WiFi driver: `Board` owns
//! the single `EspWifi`, so the app just reconfigures it to "none", starts it
//! and turns promiscuous mode on/off around the loop.

use core::ffi::c_void;
use core::sync::atomic::{AtomicU32, Ordering};

use esp_idf_hal::delay::FreeRtos;
use esp_idf_svc::sys::{
    esp_timer_get_time, esp_wifi_set_channel, esp_wifi_set_promiscuous,
    esp_wifi_set_promiscuous_rx_cb, wifi_promiscuous_pkt_type_t,
    wifi_promiscuous_pkt_type_t_WIFI_PKT_CTRL, wifi_promiscuous_pkt_type_t_WIFI_PKT_DATA,
    wifi_promiscuous_pkt_type_t_WIFI_PKT_MGMT, wifi_second_chan_t_WIFI_SECOND_CHAN_NONE, ESP_OK,
};
use esp_idf_svc::wifi::{Configuration, EspWifi};

use crate::apps::{App, AppCtx, AppResult};
use crate::drivers::buttons::debounce;
use crate::drivers::display::Display;

const GRAPH_WIDTH: usize = 128;
const GRAPH_HEIGHT: i32 = 44;
const GRAPH_TOP: i32 = 10;
/// Arduino `SPIKE_THRESHOLD`.
const SPIKE_THRESHOLD: u32 = 30;
/// Captured packets since the last 200 ms graph tick.
static PACKETS: AtomicU32 = AtomicU32::new(0);

/// Promiscuous-mode RX callback; runs in the WiFi task, so it only touches an
/// atomic (Arduino `snifferCallback`).
unsafe extern "C" fn sniffer_cb(_buf: *mut c_void, packet_type: wifi_promiscuous_pkt_type_t) {
    if packet_type == wifi_promiscuous_pkt_type_t_WIFI_PKT_MGMT
        || packet_type == wifi_promiscuous_pkt_type_t_WIFI_PKT_DATA
        || packet_type == wifi_promiscuous_pkt_type_t_WIFI_PKT_CTRL
    {
        PACKETS.fetch_add(1, Ordering::Relaxed);
    }
}

pub struct WifiAnalyzer;

impl App for WifiAnalyzer {
    fn run(&mut self, ctx: &mut AppCtx) -> AppResult {
        ctx.display.clear();
        ctx.display.text_small(0, 10, "Starting analyzer...");
        ctx.display.flush();

        let started = match ctx.board.wifi() {
            Some(wifi) => start_sniffer(wifi),
            None => {
                log::error!("WiFi driver unavailable");
                false
            }
        };

        if !started {
            stop_sniffer();
            // `start_sniffer` may have failed after `wifi.start()` succeeded;
            // make sure the radio is not left running behind the menu.
            if let Some(wifi) = ctx.board.wifi() {
                let _ = wifi.stop();
            }
            crate::apps::notice(ctx, "Analyzer failed", "BACK to return");
            return AppResult::Back;
        }

        let mut graph = [0u8; GRAPH_WIDTH];
        let mut channel = 1u8;
        let mut last_hop = now_ms();
        let mut last_update = now_ms();

        loop {
            let now = now_ms();

            // Channel hop 1 -> 13 -> 1 every second.
            if now.saturating_sub(last_hop) >= 1000 {
                last_hop = now;
                channel = if channel >= 13 { 1 } else { channel + 1 };
                unsafe {
                    esp_wifi_set_channel(channel, wifi_second_chan_t_WIFI_SECOND_CHAN_NONE);
                }
            }

            // Shift the graph and redraw every 200 ms.
            if now.saturating_sub(last_update) >= 200 {
                last_update = now;

                let packets = PACKETS.swap(0, Ordering::Relaxed);
                let value = (packets * 2).min(GRAPH_HEIGHT as u32) as u8;
                graph.copy_within(1.., 0);
                graph[GRAPH_WIDTH - 1] = value;

                draw_graph(ctx.display, &graph, channel, packets);
            }

            if ctx.buttons.back() {
                debounce();
                break;
            }

            FreeRtos::delay_ms(10);
        }

        stop_sniffer();
        if let Some(wifi) = ctx.board.wifi() {
            let _ = wifi.stop();
        }

        AppResult::Back
    }
}

/// Reconfigure the shared driver to no mode and turn promiscuous mode on
/// (Arduino `wifi_analyzer_start`, minus the deinit).
fn start_sniffer(wifi: &mut EspWifi<'static>) -> bool {
    let _ = wifi.stop();

    if let Err(err) = wifi.set_configuration(&Configuration::None) {
        log::error!("analyzer: set_configuration(None) failed: {err}");
        return false;
    }
    if let Err(err) = wifi.start() {
        log::error!("analyzer: wifi start failed: {err}");
        return false;
    }

    PACKETS.store(0, Ordering::Relaxed);

    unsafe {
        if esp_wifi_set_channel(1, wifi_second_chan_t_WIFI_SECOND_CHAN_NONE) != ESP_OK {
            log::error!("analyzer: set_channel failed");
            return false;
        }
        if esp_wifi_set_promiscuous_rx_cb(Some(sniffer_cb)) != ESP_OK {
            log::error!("analyzer: set_promiscuous_rx_cb failed");
            return false;
        }
        if esp_wifi_set_promiscuous(true) != ESP_OK {
            log::error!("analyzer: enable promiscuous failed");
            return false;
        }
    }

    true
}

/// Turn promiscuous mode off and detach the callback.
fn stop_sniffer() {
    PACKETS.store(0, Ordering::Relaxed);
    unsafe {
        esp_wifi_set_promiscuous(false);
        esp_wifi_set_promiscuous_rx_cb(None);
    }
}

/// Header + scrolling line graph + optional centre spike (Arduino `drawGraph`).
fn draw_graph(d: &mut Display, graph: &[u8; GRAPH_WIDTH], channel: u8, packets: u32) {
    d.clear();
    d.text_small(0, 8, &format!("Ch:{channel}"));
    d.text_small(60, 8, &format!("Pkts:{}", packets * 5));

    for x in 1..GRAPH_WIDTH {
        let y1 = GRAPH_TOP + GRAPH_HEIGHT - graph[x - 1] as i32;
        let y2 = GRAPH_TOP + GRAPH_HEIGHT - graph[x] as i32;
        d.line(x as i32 - 1, y1, x as i32, y2);
    }

    if packets >= SPIKE_THRESHOLD {
        d.vline(GRAPH_WIDTH as i32 / 2, GRAPH_TOP, GRAPH_HEIGHT as u32);
    }

    d.flush();
}

/// Milliseconds since boot (`esp_timer`), matching Arduino `millis()`.
fn now_ms() -> u64 {
    (unsafe { esp_timer_get_time() } / 1000) as u64
}
