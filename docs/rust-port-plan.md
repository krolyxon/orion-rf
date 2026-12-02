# ORION-RF Rust Port — Implementation Plan

Status: planning complete. BadUSB (phase 1), the phase-2 feature apps (WiFi Scan, WiFi
Analyzer, System Info, Device Check probes), and the NRF24 tools are implemented. CC1101 RF,
BLE Scan/Mouse, and NFC still land in `StubApp`.
Source of truth for behavior: `src-arduino/` + `lib-arduino/` (kept until hardware verification).
Target: Rust firmware under `src/`, built with the existing `esp` toolchain / ESP-IDF v5.5.3.

This document records the decisions made while scoping the port of every Arduino feature that is
still a stub in the Rust tree. It is intentionally concrete: file layout, crate versions, driver
interfaces, and known pitfalls are all captured here so implementation can proceed without
re-litigating the design.

---

## 1. Scope

The Arduino build implements the following features. All of them must exist in Rust:

| Menu entry | Arduino reference | Rust target |
|---|---|---|
| BadUSB (14 payloads) | `src-arduino/hid/badusb.cpp` | `src/apps/badusb.rs` + `src/hal/usb_hid.rs` |
| RF Capture/Replay | `src-arduino/rf/cc1101.cpp` | `src/drivers/cc1101.rs` + `src/apps/cc1101_rf.rs` |
| NRF Tools (7 channel sets) | `src-arduino/rf/nrf24.cpp` | `src/drivers/nrf24.rs` + `src/apps/nrf_tools.rs` |
| BLE Scan | `src-arduino/bluetooth/blescanner.cpp` | `src/apps/ble_scan.rs` |
| WiFi Scan | `src-arduino/wifi/wifi_scan.cpp` | `src/apps/wifi_scan.rs` |
| WiFi Analyzer | `src-arduino/wifi/wifi_analyzer.cpp` | `src/apps/wifi_analyzer.rs` |
| System Info | `src-arduino/utils/sysinfo.cpp` | `src/apps/sysinfo.rs` |
| Device Check | `src-arduino/utils/device_check.cpp` | `src/apps/device_check.rs` |
| Restart | `src-arduino/ui/menu.cpp` | already implemented in `src/ui/menu.rs` |
| BLE Mouse | `src-arduino/bluetooth/ble_mouse.cpp` | `src/apps/ble_mouse.rs` |
| NFC Tools | `src-arduino/nfc/nfc.cpp` | `src/drivers/pn532.rs` + `src/apps/nfc.rs` |

The menu, display, buttons, shared I2C bus, splash screen, and Restart confirm dialog are already
ported and working. This plan covers the remaining feature apps plus the drivers/HAL they need.

Out of scope: removing the Arduino tree, deleting `platformio.ini` / `compile_commands.json`, and
final hardware verification. Those happen only after the Rust build is verified on the device.

---

## 2. Decisions

### 2.1 BadUSB payloads 10 and 11 (C2 host)

`CLAUDE.md` requires an explicit decision before porting the reverse-shell and credential-snatcher
payloads, because they contain a hardcoded C2/exfil host.

**Decision: parameterize the host in code, defaulting to the existing host so behavior matches the
Arduino build.**

- Add a single source of truth, e.g. `const BADUSB_C2_HOST: &str = "krolyxon.com";` and
  `const BADUSB_C2_PORT: u16 = 4444;` (plus the HTTP log URL built from the host).
- Payload 10 (reverse shell) is currently a pre-encoded PowerShell `-EncodedCommand` blob with the
  host embedded in UTF-16LE inside the base64. Rebuild that command at runtime from a script
  template that interpolates `BADUSB_C2_HOST`/`BADUSB_C2_PORT`, then base64-encode the UTF-16LE
  script in Rust (small in-tree base64 encoder, no new dependency).
- Payload 11 (credential snatcher) interpolates the same constants into the existing
  `Invoke-WebRequest` URL.
- The other 12 payloads are ported 1:1, including the ASCII-art demo, RickRoll, Matrix, fake
  terminal/update/BSOD, glitch, ASCII spam, hacker typer, desktop ghost, and fork bomb.

Implementation note: the Arduino payload-10 blob is corrupt in-tree — its decoded bytes stop being
valid UTF-16 exactly where the inner gzip payload begins, so it cannot be replayed verbatim. The
Rust port therefore rebuilds an equivalent script (disable Defender realtime monitoring + TCP
reverse shell to the configured host) from a template instead of re-encoding the original blob.
Everything else about the command sequence (Win+R, elevation, UAC left-arrow, hidden
`-EncodedCommand`) matches the Arduino flow.

### 2.2 Build verification

The ESP toolchain and ESP-IDF are already installed and `cargo build --release` currently
succeeds. Verification for this work is therefore a real compile:

```sh
cargo build --release
```

No new toolchain install is needed. Hardware behavior (radio, NFC, BLE, USB) still has to be
verified on the physical device, as no emulator covers those peripherals.

### 2.3 NRF Tools channel mapping

The Arduino `NRFToolsMenu` has a fall-through bug: cases 5 and 6 (`Zigbee`, `RC`) do nothing
because of misplaced `break` statements. The Rust port wires them correctly to the existing
channel tables:

- 0 `BLE Jammer` → `bleChannels`
- 1 `Bluetooth Jammer` → `bluetoothChannels`
- 2 `Wifi Jammer` → `wifiChannels`
- 3 `USB Wireless` → `usbWireless_channels`
- 4 `Video TX` → `videoTransmitter_channels`
- 5 `Zigbee` → `zigbee_channels`
- 6 `RC` → `rc_channels`

Channel tables are copied verbatim from `src-arduino/rf/nrf24.cpp`.

---

## 3. Dependencies

### 3.1 Add to `Cargo.toml`

```toml
esp32-nimble = "0.12"
heapless = "0.8"
```

- **`esp32-nimble = 0.12`** is the version that depends on `esp-idf-svc 0.52`. Version 0.13
  requires `esp-idf-svc 0.53` and would force an unrelated IDF/HAL upgrade.
- **`heapless`** is used for scan-result lists and small owned strings, per repo conventions.
- `embedded-hal-bus` and `esp-idf-hal` are already present.
- Do **not** add `embedded-nrf24l01` or any high-level CC1101 crate. Both drivers are written
  in-tree so the exact register sequences from the Arduino build are preserved.

### 3.2 TinyUSB (BadUSB) via managed component

ESP-IDF v5.5.3 does not ship `esp_tinyusb`, so add it as a managed component through
`esp-idf-sys` metadata:

```toml
[[package.metadata.esp-idf-sys.extra_components]]
remote_component = { name = "espressif/esp_tinyusb", version = "3.0.1" }
bindings_header = "src/hal/tinyusb_bindings.h"
bindings_module = "tinyusb"

[[package.metadata.esp-idf-sys.extra_components]]
bindings_header = "src/hal/bindings.h"
```

- `esp_tinyusb 3.0.1` supports IDF >= 5.3 and ESP32-S3 full-speed USB-OTG.
- Bindings for TinyUSB live in `esp_idf_sys::tinyusb` to avoid duplicate root symbols from
  `esp_err.h` / `tusb.h`.
- The separate `bindings.h` entry extends the normal ESP-IDF bindings with headers that are not in
  `esp-idf-sys`'s default `bindings.h` (at minimum `esp_chip_info.h`; add `esp_app_format.h` /
  `esp_ota_ops.h` if needed).
- `tinyusb_bindings.h` includes `tinyusb.h` and `class/hid/hid_device.h`, guarded by
  `ESP_IDF_COMP_ESPRESSIF__ESP_TINYUSB_ENABLED`.

### 3.3 `sdkconfig.defaults`

Add:

```ini
# BLE (NimBLE only; Bluedroid must stay off)
CONFIG_BT_ENABLED=y
CONFIG_BT_NIMBLE_ENABLED=y
CONFIG_BT_BLUEDROID_ENABLED=n

# BadUSB / TinyUSB HID
CONFIG_TINYUSB_HID_COUNT=1
CONFIG_TINYUSB_DEBUG_LEVEL=0
```

NimBLE is required by `esp32-nimble` for both BLE Scan and BLE Mouse. USB HID requires the HID
class to be compiled into the bundled TinyUSB.

---

## 4. Architecture changes

### 4.1 `Board` becomes an owning, initialized board

Current `Board` only holds raw peripherals/pins. Every app would otherwise have to consume
peripherals out of `&mut Board`, which Rust does not allow. Refactor to a `Board::new()` that
builds all shared handles once and stores them:

```rust
pub struct Board {
    pub i2c: SharedI2c,                  // OLED + PN532 (already)
    pub wifi: Option<EspWifi<'static>>,  // lazily built from `modem`
    pub modem: Option<Modem<'static>>,
    pub event_loop: EspSystemEventLoop,

    pub nrf1: Nrf24,                     // SPI2 device + CE1
    pub nrf2: Nrf24,                     // SPI2 device + CE2

    pub cc1101: Cc1101,                  // SPI3 device + CS + GDO0 GPIO

    pub temp: TempSensorDriver<'static>, // System Info
}
```

Key points:

- **SPI buses are leaked once**: build `SpiDriver` for SPI2/SPI3, `Box::leak` to `'static`, then
  create two `SpiDeviceDriver<'static, &'static SpiDriver<'static>>` (one per NRF CS pin) and one
  for CC1101. This lets the radios be long-lived menu resources instead of per-app reconstructions.
  `esp-idf-hal` explicitly supports 1–3 devices on one `SpiDeviceDriver` bus.
- **WiFi is built once and reused**: `EspWifi::new` calls `esp_wifi_init`, and `WifiDriver::drop`
  only clears state; calling `EspWifi::new` repeatedly without `esp_wifi_deinit` fails. So
  `Board::wifi()` lazily takes `modem` and stores the single `EspWifi<'static>`; both WiFi apps
  borrow it. `EspSystemEventLoop::take()` is also one-shot, so take it in `Board::new`.
- BLE does **not** use `Modem`: `esp32-nimble` initializes the controller itself via
  `BLEDevice::init()`. WiFi and BLE still run one app at a time per the existing design.
- Keep `TempSensorDriver` in `Board`; it is installed once and enabled on demand.

`main.rs` becomes: link patches → logger → peripherals → `Board::new(peripherals)` → display →
buttons → splash → `ui::menu::run`.

### 4.2 App layout

Create one module per feature, as planned in `CLAUDE.md`:

```
src/apps/
  mod.rs            App/AppCtx/AppResult, StubApp removal
  wifi_scan.rs
  wifi_analyzer.rs
  sysinfo.rs
  device_check.rs
  nrf_tools.rs
  cc1101_rf.rs
  nfc.rs
  badusb.rs
  ble_scan.rs
  ble_mouse.rs
```

Each app implements the existing `App` trait and returns `AppResult::Back` on BACK. The menu
dispatch in `src/ui/menu.rs` instantiates the real app instead of `StubApp`. Submenu entries
(NRF Tools / BadUSB) keep their current navigation behavior.

Shared UI helpers stay in `src/ui/widgets.rs`: add `list_3rows`, `detail`, `progress` style helpers
only if they remove duplication across the scan apps.

### 4.3 Display additions

`src/drivers/display.rs` needs a few primitives used by the ports:

- `line(x1, y1, x2, y2)` — WiFi Analyzer graph.
- `vline(x, y, h)` — analyzer spike marker.
- `frame(x, y, w, h)` — System Info boxes. *(done; used by the BadUSB progress bar)*
- `pixel(x, y)` — bitmap blitting and spikes. *(done)*
- `bitmap(x, y, w, h, data)` — u8g2 `drawXBMP` equivalent, LSB-first rows padded to a byte.
  *(done; BadUSB "Running:" screen)*
- `set_color` style reversed drawing is already covered by `text_rev` + `fill_rect`.
- Small font variant (`FONT_5X8`) for the list/detail screens that used
  `u8g2_font_5x8_tr`. Add `text_small` / `text_small_rev` wrappers; keep `FONT_6X10` for the
  existing menu.

---

## 5. Driver designs

### 5.1 NRF24 (`src/drivers/nrf24.rs`)

Minimal in-tree register driver over `embedded_hal::spi::SpiDevice` + CE `PinDriver<Output>`.
Implemented in `src/drivers/nrf24.rs`; `main` builds the SPI2 driver once, leaks it, and gives
each radio its own `SpiDeviceDriver` (hardware CS) at 10 MHz. `Board` owns the two `Nrf24`s and the
jammer app (`src/apps/nrf_tools.rs`) borrows them.

- Commands: `R_REGISTER=0x00`, `W_REGISTER=0x20`, `R_RX_PAYLOAD=0x61`, `W_TX_PAYLOAD=0xA0`,
  `FLUSH_TX=0xE1`, `FLUSH_RX=0xE2`, `NOP=0xFF`.
- Registers used: `CONFIG=0x00`, `EN_AA=0x01`, `SETUP_AW=0x03`, `SETUP_RETR=0x04`,
  `RF_CH=0x05`, `RF_SETUP=0x06`, `STATUS=0x07`, `RX_ADDR_P0=0x0A`, `TX_ADDR=0x10`,
  `FIFO_STATUS=0x17`.
- `begin()` mirrors RF24:
  - `EN_AA=0`, `SETUP_AW=0x03` (5-byte address), `SETUP_RETR=0` (`setRetries(0,0)`),
    `RF_CH=76`, flush FIFOs, clear status.
  - `CONFIG`: PWR_UP=1, PRIM_RX=0, CRC disabled (`EN_CRC=0`), IRQ masks as RF24 defaults.
  - `RF_SETUP=0x0F`: 2 Mbps (`RF_DR_HIGH`, bit3) + PA max (`RF_PWR`, bits2:1 = 3) + the
    LNA bit (`setPALevel(RF24_PA_MAX, true)`).
  - `TX_ADDR = RX_ADDR_P0 = E7:E7:E7:E7:E7`, 5 bytes.
  - CE high (TX mode) after configuration.
- `set_channel(ch)` writes `RF_CH`.
- `write_fast(payload)` pads to the static 32-byte width (as RF24 does with dynamic payloads
  off), issues `W_TX_PAYLOAD`, and raises CE. If `FIFO_STATUS.TX_FULL` is set, `FLUSH_TX` runs
  first so the loop never blocks.
- `power_down()` clears `PWR_UP` and drives CE low.
- `is_chip_connected()` reads `SETUP_AW` and accepts values 1–3 (RF24-compatible check).
- `check()` used by Device Check: `power_down()`, 5 ms, `begin()`, 5 ms, `is_chip_connected()`.

### 5.2 CC1101 (`src/drivers/cc1101.rs`)

Subset of `ELECHOUSE_CC1101` used by `rf/cc1101.cpp`, ported register-for-register.

- SPI3 at 1 MHz, mode 0, hardware CS.
- Register access helpers:
  - write: `0x40 | addr` burst for multi-byte, `0x00 | addr` for single.
  - read: `0x80 | addr` (single) / `0xC0 | addr` (burst, status).
  - strobe: command byte alone.
- `detect()` reads status register `VERSION (0x31)` via `0xC0 | 0x31`; non-zero = present.
- Ported configuration functions: `set_mhz`, `set_modulation(2 /* ASK/OOK */)`, `set_drate`,
  `set_rx_bw`, `set_deviation`, `set_sync_mode(0)`, `set_pa(10)`, `set_ccmode(false)`,
  `set_rx()`, `set_tx()`, plus the same PA tables and calibration constants.
- Frequency math and data-rate/RX-BW loops are copied verbatim so the 433.92 MHz OOK setup is
  bit-identical to the Arduino build.
- GDO0 (GPIO39) capture:
  - Use a `PinDriver<'static, Input>` with `PinDriver::subscribe` + `set_interrupt_type(AnyEdge)`
    + `enable_interrupt()`.
  - ISR state is lock-free statics: `AtomicBool capturing`, `AtomicUsize pulse_count`,
    `AtomicI64 last_edge`, and `[const { AtomicU32::new(0) }; 512]` pulses.
  - ISR reads `esp_idf_sys::esp_timer_get_time()`, ignores edges < 150 µs apart, appends pulse
    width, matching `pulseISR`.
  - `stop()` disables the interrupt and unsubscribes.
- Replay:
  - Unsubscribe/drop the input driver, recreate GPIO39 as an output with
    `AnyIOPin::steal(PinId::new(39))`, toggle high/low per pulse with `Ets::delay_us`, then return
    the pin to input.
- `init()` mirrors `initCC1101()`: detect, configure, `setCCMode(0)`, `SetRx()`, GDO0 input.
- `handleMenu()` behavior is ported as the app: init → capture 5 s → scrollable buffer view
  (6 lines, SELECT replay, BACK exit).
- `captureAndDisplay()` behavior is ported as an additional mode if it remains reachable; the
  menu currently calls `handleMenu()`.

### 5.3 PN532 (`src/drivers/pn532.rs`)

Minimal I2C driver over the shared bus (`embedded_hal_bus::i2c::RefCellDevice`).

- 7-bit address **0x28** (this clone board; the Adafruit default of 0x24 is explicitly not used).
- Frame writer: `00 00 FF LEN LCS D4 <cmd...> DCS 00`, where `LEN = cmd_len + 1`,
  `LCS = !LEN + 1`, `DCS = !(0xD4 + sum(cmd)) + 1`.
- `wait_ready(timeout_ms)`: poll one byte until `0x01`, 10 ms steps (Adafruit `waitready`).
- `read_data(n)`: read `n + 1` bytes; discard leading RDY byte.
- `read_ack()`: read 6 bytes and compare with `00 00 FF 00 FF 00`.
- `send_command_check_ack(cmd, timeout)`: write frame, 1 ms, wait ready, read ack.
- `get_firmware_version()`: command `0x02`; read 13 bytes; verify `00 00 FF 06 FA D5` prefix;
  return the 4-byte version at offset 7.
- `sam_config()`: `14 01 14 01`; read 9 bytes; check response byte 6 == `0x15`.
- `read_passive_target_id()`: `4A 01 00` (ISO14443A); read 20 bytes; require tag count byte 7
  == 1; UID length at byte 12; UID bytes start at 13.
- App behavior: init screen, "PN532 NOT FOUND" on failure, waiting screen, 1 s UID display, BACK
  exits; identical to `nfc.cpp`.

### 5.4 USB HID keyboard (`src/hal/usb_hid.rs`)

Thin Rust layer over `esp_tinyusb` + TinyUSB's HID device class.

- Custom descriptors (all `static`, lifetime of the driver):
  - Device descriptor: USB 2.0, class per-interface, VID/PID matching a generic keyboard (reuse
    Espressif VID/PID or a sensible keyboard pair), `bNumConfigurations = 1`.
  - Configuration descriptor: 9-byte config + 9-byte HID interface + 9-byte HID descriptor +
    7-byte interrupt IN endpoint (`0x81`, 8-byte reports, 10 ms interval).
  - String descriptors: `["en", manufacturer, product, serial]`, indices 1–3.
  - HID report descriptor: standard boot keyboard (modifier byte, reserved byte, 6 keycodes).
- `install()` builds `tinyusb_config_t` with `TINYUSB_PORT_FULL_SPEED_0`, fills `.descriptor`
  pointers and task defaults, calls `tinyusb_driver_install`.
- `uninstall()` calls `tinyusb_driver_uninstall` so the USB-Serial-JTAG monitor can be reclaimed
  when the app exits.
- Callbacks required by TinyUSB (`#[no_mangle]`):
  - `tud_hid_descriptor_report_cb` → report descriptor pointer.
  - `tud_hid_get_report_cb` → 0.
  - `tud_hid_set_report_cb` → ignore (LED state).
- `send(modifiers, keys)` waits briefly for `tud_hid_n_ready(0)`, then calls
  `tud_hid_n_report(0, 0, report, 8)`. (`tud_hid_ready`/`tud_hid_report` are C `static inline`
  helpers and are not emitted as symbols, so the numbered variants are the stable entry points.)
- `press/release/print` mirror `USBHIDKeyboard`:
  - ASCII→HID keycode table (same layout as the esp32-nimble keyboard example).
  - `press(mod, key)` presses, waits 7 ms, releases (`release_all`); `print(&str)` types character
    by character via `type_char`.
  - `shortcut(key)` sends left-GUI + `key`; `run_command(cmd)` is Win+R, wait, type, Enter.
  - `enter()`, `left_arrow()`, `hold()`, `type_slow(&str, delay_ms)`.
- `wait_mounted(ms)` polls `tud_mounted()` so payloads do not type into nowhere.
- `BadUsb` app owns install/uninstall around each payload, draws the Arduino
  "Running: <name>" screen with a progress bar, and ports all 14 payload sequences. The two
  parameterized payloads use `BADUSB_C2_HOST` / `BADUSB_C2_PORT` from §2.1.

### 5.5 WiFi (`src/apps/wifi_scan.rs`, `src/apps/wifi_analyzer.rs`)

Use the single `EspWifi` stored in `Board`.

**Scan**

- Draw "Scanning WiFi...".
- `wifi.set_configuration(&Configuration::Client(ClientConfiguration::default()))`,
  `wifi.start()`, `wifi.disconnect()` (parity with Arduino), `wifi.scan_n::<30>()` (blocking,
  no heap allocation).
- Copy up to 30 `AccessPointInfo` results into a `heapless::Vec`, preserving SSID, RSSI, channel,
  and auth (`auth_method != Some(AuthMethod::None)` for "secured").
- 3-row list with first row inverted, `n/total` counter, UP/DOWN move, SELECT shows details for
  3 s, BACK exits. Matches `wifi_scan.cpp`.
- Disable WiFi on exit (`wifi.stop()`), leave the driver installed for the analyzer.

**Analyzer**

- Display "Starting analyzer...".
- `wifi.stop()`, `set_configuration(&Configuration::None)`, `wifi.start()`.
- `esp_wifi_set_channel(1, WIFI_SECOND_CHAN_NONE)`.
- Install `#[no_mangle] unsafe extern "C" fn sniffer_cb(...)` that increments a static
  `AtomicU32` for MGMT/CTRL/DATA; register with `esp_wifi_set_promiscuous_rx_cb` and enable with
  `esp_wifi_set_promiscuous(true)`.
- Loop: hop channel 1→13 every 1 s; every 200 ms read/reset the counter, scale `count * 2`
  capped at 44, shift a 128-point graph, redraw (`Ch:n`, `Pkts:count*5`, line graph across
  x=1..127, vertical spike at x=64 when count >= 30).
- On BACK: `esp_wifi_set_promiscuous(false)`, stop WiFi, return.

### 5.6 BLE Scan (`src/apps/ble_scan.rs`)

Using `esp32-nimble 0.12`.

- `BLEDevice::init()` then `BLEDevice::take()`.
- `BLEScan::new().active_scan(true).interval(100).window(99)`, run via
  `esp_idf_svc::hal::task::block_on` for 5 s.
- Callback collects: advertised name, or service data as name fallback, or
  `BLE_<last 5 hex of address>`; address; RSSI; manufacturer id (`0x%04X`) or "unknown"; first
  service UUID or "unknown".
- Deduplicate by address after the scan.
- UI mirrors `blescanner.cpp`: 3-row list with inverted first row, `n/total` counter, UP/DOWN,
  SELECT details for 3 s, BACK exits.
- On exit call `BLEDevice::deinit_full()` so the next BLE app can reinitialize cleanly.

### 5.7 BLE Mouse (`src/apps/ble_mouse.rs`)

Using `esp32-nimble`'s `BLEHIDDevice`.

- `BLEDevice::init()`, `take()`, `get_server()`, `BLEHIDDevice::new(server)`.
- Security: `NoInputNoOutput`, bonding enabled as in the keyboard example.
- HID setup: 3-button relative mouse report descriptor; `input_report(1)`; manufacturer
  "Orion-RF"; `pnp`, `hid_info`; battery 100; advertise as "Orion-RF" with HID service UUID.
- Report: `[buttons, dx as i8, dy as i8]` via input characteristic `set_value(...).notify()`.
- App loop:
  - UP/DOWN/LEFT/RIGHT move by ±6 when connected.
  - SELECT rising edge clicks left button (press report then release report).
  - Draw "BLE Mouse", "Connected"/"Waiting", "BACK = Exit", 10 ms loop.
  - BACK calls `BLEDevice::deinit_full()`.
- Menu already starts the Arduino `bleMouse.begin()` before the app; in Rust setup happens inside
  the app.

### 5.8 System Info (`src/apps/sysinfo.rs`)

- Use `esp_idf_svc::sys::heap_caps_get_free_size` / `heap_caps_get_total_size` with
  `MALLOC_CAP_DEFAULT` for RAM %.
- Flash total via `esp_flash_get_size(null_mut(), &mut size)`; used via
  `esp_image_get_metadata` on the running partition (`esp_ota_get_running_partition`), with a
  fallback that displays total size if metadata fails.
- Temperature via `Board::temp` (`TempSensorDriver::get_celsius`); enable on app entry.
- Cores/revision via `esp_chip_info` exposed through the extra bindings header.
- PSRAM free via `heap_caps_get_free_size(MALLOC_CAP_SPIRAM)`.
- Draw the same five framed boxes (RAM, Flash, Temp, Cores/Rev, PSRAM), refresh every 100 ms,
  BACK exits after a 200 ms debounce.

### 5.9 Device Check (`src/apps/device_check.rs`)

- Probe NRF1, NRF2 via `Nrf24::check()`; CC1101 via `Cc1101::detect()`; OLED is always OK.
- 4-row list `NRF1`, `NRF2`, `CC1101`, `OLED` with `OK`/`FAIL`, inverted selected row, scrolling
  logic matching `device_check.cpp` (5 visible rows constant despite 4 items).
- UP/DOWN move selection, BACK exits.
- Probing NRF leaves both radios configured for TX; jammers reconfigure them on entry.

### 5.10 NFC (`src/apps/nfc.rs`)

- Construct `Pn532` from the shared I2C bus on entry.
- `delay(100)`, `get_firmware_version`; on failure draw `PN532 NOT FOUND`, wait 2 s, return.
- `sam_config()`, draw waiting screen, poll `read_passive_target_id()` in a loop with 50 ms
  timeout; on success draw "Card Detected" + UID bytes as uppercase hex, wait 1 s, return to
  waiting screen.
- BACK exits with a 150 ms debounce.

---

## 6. Menu dispatch

`src/ui/menu.rs` changes:

- Main menu index map:
  - 0 → BadUSB submenu (existing)
  - 1 → `badusb::run` (RF Capture) — Arduino calls `handleMenu()` from `rf/cc1101.h`
  - 2 → NRF Tools submenu (existing)
  - 3 → `ble_scan`
  - 4 → `wifi_scan`
  - 5 → `wifi_analyzer`
  - 6 → `sysinfo`
  - 7 → `device_check`
  - 8 → Restart confirm (existing)
  - 9 → `ble_mouse`
  - 10 → `nfc`
- NRF submenu index 0–6 → `nrf_tools` with the corresponding channel table.
- BadUSB submenu index 0–13 → `badusb` payload.
- Delete `StubApp` once every entry has a real app (or keep temporarily behind an unreachable
  match arm if useful during bring-up).

---

## 7. Implementation order

1. **Board/driver plumbing** — `Board::new`, leaked SPI buses, `EspWifi`/event loop, temp sensor,
   `Display` primitives, `sdkconfig.defaults`, dependency additions.
2. **Low-risk apps** — WiFi Scan, System Info, Device Check, NRF Tools (driver + jammer loops).
3. **RF** — CC1101 init/OOK capture/replay, RF Capture app.
4. **NFC** — PN532 driver + app.
5. **BLE** — BLE Scan, BLE Mouse (`esp32-nimble` 0.12, NimBLE sdkconfig).
6. **BadUSB** — TinyUSB managed component, bindings, descriptors, HID shim, 14 payloads,
   parameterized C2 host.
7. **Cleanup** — remove `StubApp`, tighten `#![allow(dead_code)]`, run `cargo build --release`,
   document hardware test steps.

Build after each step; do not batch the whole port behind one compile.

### Feature phases (delivery order)

Each phase lands one complete menu feature, builds clean, and then stops for review.

1. **BadUSB** — `src/hal/usb_hid.rs` + `src/apps/badusb.rs`, TinyUSB managed component, all 14
   payloads, parameterized C2 host. *(done)*
2. **Phase-2 apps** — WiFi Scan, WiFi Analyzer, System Info, Device Check probes. *(done)*
3. **NRF tools** — `src/drivers/nrf24.rs` + `src/apps/nrf_tools.rs`, both radios on the leaked
   SPI2 bus, all seven channel sets wired (including the Zigbee/RC cases the Arduino switch
   accidentally skipped). *(done)*
4. Remaining features in the order below.

---

## 8. Known pitfalls / notes

- **ESP-IDF version**: pinned to v5.5.3; `esp32-nimble` must stay at 0.12 while `esp-idf-svc` is
  0.52.
- **Managed component build**: adding `esp_tinyusb` triggers a component-manager download on the
  next build; network access is available in this environment. If the registry is unavailable,
  the build fails before Rust compilation.
- **esp_tinyusb 3.0.1 + esp-idf-sys 0.37.2 bindgen**: two workarounds live in `.cargo/config.toml`
  (`BINDGEN_EXTRA_CLANG_ARGS`):
  - the component's PUBLIC `-DCFG_TUSB_MCU=OPT_MCU_ESP32S3` never reaches bindgen, so TinyUSB takes
    its "unknown MCU" branch and binding generation fails on `FreeRTOS.h`; supply the define to
    every bindgen run instead;
  - esp-idf-sys' own `bindings.h` includes TinyUSB headers as soon as the extra component is
    enabled, but that block still assumes the esp_tinyusb 2.x header layout. Undefine the component
    macro for bindgen only; the dedicated `bindings_module = "tinyusb"` header includes the 3.x
    headers itself.
- **Bindgen duplication**: keep TinyUSB bindings in a separate module; don't include `tinyusb.h`
  from the root bindings header.
- **USB pins**: TinyUSB uses GPIO19/20. While BadUSB is installed, USB-Serial-JTAG logging/flashing
  is unavailable; uninstall before returning to the menu and avoid `cargo run --monitor` during
  BadUSB bring-up (use UART or flash-then-run).
- **WiFi init lifetime**: only one `EspWifi` instance; never call `EspWifi::new` per app entry.
- **WiFi driver deinit**: if a reset path needs it, call `esp_wifi_deinit` only after dropping the
  `EspWifi`; the normal menu never needs this because the driver is reused.
- **Shared I2C**: OLED and PN532 both go through `RefCellDevice`; never reinitialize I2C or the
  OLED when NFC starts.
- **NRF CE pins**: keep CE low until a radio is configured, and low again in `power_down`, so the
  radios are quiet at boot and after jammers/Device Check.
- **CC1101 GDO0 direction**: capture requires input-only (do not use `InputOutput`, the ESP32
  output driver would fight the CC1101); recreate the pin for replay via `AnyIOPin::steal`.
- **CC1101 calibration**: the ELECHOUSE `setMHZ` calibration reads status registers; if a clone
  CC1101 returns 0 for `FSCAL2`, write the base values and continue rather than hanging.
- **BLE re-init**: always `BLEDevice::init()` before `take()` and
  `deinit_full()` on exit; otherwise the second BLE app in a session cannot start.
- **BadUSB typing**: wait for `tud_mounted()` before sending; hosts enumerate differently, and
  the Arduino `delay()`s are tuned for that. Keep the 25 ms per-character `typeSlow` delay.
- **NFC readiness**: the PN532 clone stretches I2C during SAM config; use the Adafruit 1 ms
  post-write delay and 10 ms poll interval, not a tight loop.
- **Jammer durations**: `JAM_DURATION` in the Arduino file is unused; the Rust loops run until
  BACK, matching the actual behavior.

---

## 9. Hardware verification checklist

After `cargo build --release` passes:

- Boot → splash → menu; all 11 entries open without panic.
- WiFi Scan lists nearby APs; details show RSSI/channel/security.
- WiFi Analyzer hops channels and draws a moving graph; BACK returns cleanly.
- System Info shows plausible RAM/Flash/temp/cores/PSRAM and refreshes.
- Device Check reports NRF1/NRF2/CC1101 correctly with radios attached; OLED OK.
- Each NRF tool saturates/transmits on its channel set **only inside the RF-controlled bench**.
- CC1101 capture records a known 433.92 MHz remote; replay reproduces it on the bench receiver.
- PN532 reads a known ISO14443A card UID.
- BLE Scan finds a known beacon; BLE Mouse pairs and moves/clicks a test host.
- BadUSB enumerates on a test host and runs each payload; payloads 10/11 target the configured
  C2 host.
- Back from every app redraws the menu and leaves the device responsive.
