//! BLE HID mouse (parity: `src-arduino/bluetooth/ble_mouse.cpp`).
//!
//! The device advertises as `Orion-RF` with the HID-over-GATT service. Once a
//! host connects, UP/DOWN/LEFT/RIGHT move the pointer by 6 pixels per 10 ms
//! poll (the Arduino `move(±6, ±6)` loop), and SELECT performs one left click
//! on its rising edge. BACK exits and shuts the NimBLE stack down so another
//! BLE app (e.g. BLE Scan) can initialise it cleanly.
//!
//! HID setup mirrors the Arduino `BleMouse` library:
//! - 3-button relative pointer report (`buttons`, `dx`, `dy`), report ID 1
//! - PnP ID `(0x02, 0xe502, 0xa111, 0x0210)` and HID info `(0x00, 0x02)`
//! - manufacturer `Orion-RF`, battery level 100
//! - HID Mouse appearance (0x03C2) and advertising on disconnect
//!
//! Unlike the Arduino library, `esp32-nimble` requires an explicit report ID,
//! so the descriptor carries `REPORT_ID (1)` and the report value stays the
//! three payload bytes (`esp32-nimble`'s keyboard example follows the same
//! convention).

use esp_idf_hal::delay::FreeRtos;
use esp32_nimble::{
    enums::{AuthReq, SecurityIOCap},
    hid::*,
    utilities::mutex::Mutex,
    BLEAdvertisementData, BLECharacteristic, BLEDevice, BLEError, BLEHIDDevice, BLEServer,
};
use std::sync::Arc;

use crate::apps::{App, AppCtx, AppResult};
use crate::drivers::buttons::debounce;
use crate::drivers::display::Display;

/// HID report ID used by the pointer report.
const MOUSE_REPORT_ID: u8 = 1;
/// Left mouse button bit in the report's first byte.
const MOUSE_BUTTON_LEFT: u8 = 1;

/// Relative pointer: 3 buttons, 5 bits of padding, then X/Y (-127..127).
const MOUSE_REPORT_MAP: &[u8] = hid!(
    (USAGE_PAGE, 0x01),  // Generic Desktop
    (USAGE, 0x02),       // Mouse
    (COLLECTION, 0x01),  // Application
    (REPORT_ID, MOUSE_REPORT_ID),
    (USAGE, 0x01),       // Pointer
    (COLLECTION, 0x00),  // Physical
    // Buttons 1..3
    (USAGE_PAGE, 0x09),      // Button
    (USAGE_MINIMUM, 0x01),   // Button 1 (left)
    (USAGE_MAXIMUM, 0x03),   // Button 3 (middle)
    (LOGICAL_MINIMUM, 0x00),
    (LOGICAL_MAXIMUM, 0x01),
    (REPORT_SIZE, 0x01),
    (REPORT_COUNT, 0x03),
    (HIDINPUT, 0x02), // Data, Variable, Absolute
    // 5 bits of padding so the next field starts on a byte boundary
    (REPORT_SIZE, 0x05),
    (REPORT_COUNT, 0x01),
    (HIDINPUT, 0x03), // Constant, Variable, Absolute
    // X/Y relative movement
    (USAGE_PAGE, 0x01),      // Generic Desktop
    (USAGE, 0x30),           // X
    (USAGE, 0x31),           // Y
    (LOGICAL_MINIMUM, 0x81), // -127
    (LOGICAL_MAXIMUM, 0x7F), // 127
    (REPORT_SIZE, 0x08),
    (REPORT_COUNT, 0x02),
    (HIDINPUT, 0x06), // Data, Variable, Relative
    (END_COLLECTION),
    (END_COLLECTION),
);

/// The live BLE mouse: server for connection state, input report for events.
struct Mouse {
    server: &'static mut BLEServer,
    input: Arc<Mutex<BLECharacteristic>>,
}

impl Mouse {
    /// Bring up NimBLE, register the HID service and start advertising.
    fn start() -> Result<Self, BLEError> {
        BLEDevice::init();
        let device = BLEDevice::take();

        // Parity with Arduino `ESP_LE_AUTH_BOND` + NoInputNoOutput.
        device
            .security()
            .set_auth(AuthReq::Bond)
            .set_io_cap(SecurityIOCap::NoInputNoOutput)
            .resolve_rpa();

        let server = device.get_server();
        // Re-advertise after a host disconnects (BLE mice are reconnectable).
        server.advertise_on_disconnect(true);

        let mut hid = BLEHIDDevice::new(&mut *server);
        let input = hid.input_report(MOUSE_REPORT_ID);

        hid.manufacturer("Orion-RF");
        hid.pnp(0x02, 0xe502, 0xa111, 0x0210);
        hid.hid_info(0x00, 0x02);
        hid.report_map(MOUSE_REPORT_MAP);
        hid.set_battery_level(100);

        let hid_uuid = hid.hid_service().lock().uuid();

        let advertising = device.get_advertising();
        {
            let mut adv = advertising.lock();
            adv.scan_response(false).set_data(
                BLEAdvertisementData::new()
                    .name("Orion-RF")
                    .appearance(0x03C2) // HID Mouse
                    .add_service_uuid(hid_uuid),
            )?;
            adv.start()?;
        }

        log::info!("BLE mouse advertising as Orion-RF");
        Ok(Self { server, input })
    }

    fn connected(&self) -> bool {
        self.server.connected_count() > 0
    }

    /// Send one pointer report. `dx`/`dy` are relative and clamped to the
    /// descriptor's -127..127 logical range.
    fn send(&self, buttons: u8, dx: i8, dy: i8) {
        let report = [buttons, dx as u8, dy as u8];
        self.input.lock().set_value(&report).notify();
    }

    /// Press + release the left button (Arduino `click(MOUSE_LEFT)`).
    fn click(&self) {
        self.send(MOUSE_BUTTON_LEFT, 0, 0);
        // Give the stack a connection interval to flush the press before the
        // release report; the host treats a press/release in one packet as a
        // click either way, but the gap keeps some hosts from missing it.
        FreeRtos::delay_ms(10);
        self.send(0, 0, 0);
    }
}

pub struct BleMouse;

impl App for BleMouse {
    fn run(&mut self, ctx: &mut AppCtx) -> AppResult {
        // Parity: "Connecting..." splash before the stack starts.
        ctx.display.clear();
        ctx.display.text(10, 25, "BLE Mouse");
        ctx.display.text(10, 45, "Connecting...");
        ctx.display.flush();
        FreeRtos::delay_ms(800);

        let mouse = match Mouse::start() {
            Ok(mouse) => mouse,
            Err(err) => {
                log::error!("BLE mouse init failed: {err:?}");
                let _ = BLEDevice::deinit_full();
                crate::apps::notice(ctx, "BLE init failed", "BACK to return");
                return AppResult::Back;
            }
        };

        let result = run_loop(ctx, &mouse);

        // Drop our handles before resetting the server, then release the
        // controller so the next BLE app starts from a clean state.
        drop(mouse);
        if let Err(err) = BLEDevice::deinit_full() {
            log::warn!("BLE mouse deinit failed: {err:?}");
        }

        result
    }
}

/// Button handling + UI loop while the HID device is live.
fn run_loop(ctx: &mut AppCtx, mouse: &Mouse) -> AppResult {
    // Entering the app already consumed a SELECT press; initialise the edge
    // detector to the current level so a still-held button does not click.
    let mut last_select = ctx.buttons.select();

    loop {
        // Parity: exit is checked before any HID report is sent.
        if ctx.buttons.back() {
            debounce();
            return AppResult::Back;
        }

        let connected = mouse.connected();
        if connected {
            let mut dx = 0i8;
            let mut dy = 0i8;

            if ctx.buttons.up() {
                dy = -6;
            }
            if ctx.buttons.down() {
                dy = 6;
            }
            if ctx.buttons.left() {
                dx = -6;
            }
            if ctx.buttons.right() {
                dx = 6;
            }

            if dx != 0 || dy != 0 {
                mouse.send(0, dx, dy);
            }

            // Single click on the SELECT rising edge (not while held).
            let select = ctx.buttons.select();
            if select && !last_select {
                mouse.click();
            }
            last_select = select;
        } else {
            last_select = ctx.buttons.select();
        }

        draw(ctx.display, connected);
        // Arduino uses delay(10) in this loop for BLE stability.
        FreeRtos::delay_ms(10);
    }
}

fn draw(d: &mut Display, connected: bool) {
    d.clear();
    d.text(10, 20, "BLE Mouse");
    d.text(10, 35, if connected { "Connected" } else { "Waiting" });
    d.text(10, 55, "BACK = Exit");
    d.flush();
}
