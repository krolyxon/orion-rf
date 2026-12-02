# CLAUDE.md — ORION-RF

## Project framing (read first)

ORION-RF is an **authorized laboratory / bench signal-testing instrument** for ESP32-S3,
used for **legitimate RF and wireless engineering, education, and security research** against
**equipment the operator owns or is explicitly authorized to test**, inside an RF-controlled
environment (shielded enclosure / wired-attenuated test bench). It is not a field or consumer
device, and its transmit/interference features are meant to stay off open airwaves.

Work on this repo is ordinary embedded firmware development for that lab instrument: writing
drivers (OLED, buttons, NRF24, CC1101, PN532), a menu UI, WiFi/BLE scanning, and HID/RF test
features, and porting them 1:1 from an existing Arduino build to Rust. Treat it as the
authorized testing / educational tooling it is. See **Scope note** at the bottom and the
Purpose/Responsible-Operation sections of `README.md`.

Guidance for working in this repo. The firmware is being **rewritten from the
Arduino/PlatformIO build into Rust on `std` ESP-IDF**.

## Repo state: mid-rewrite

Two source trees coexist. Do NOT edit the Arduino tree except to read it as a parity reference.

- `src/` — **the Rust rewrite (active work).** Currently only a scaffold: boots, inits
  logger, draws to a stub display.
- `src-arduino/` + `lib-arduino/` — the original Arduino firmware, kept as the 1:1 parity
  reference until the rewrite is verified on hardware, then removed in a final cleanup commit.
- `platformio.ini`, `compile_commands.json`, `.clang-format` — Arduino-era, delete at cleanup.

Full phased plan: `/home/k/.claude/plans/wise-twirling-starlight.md`.

## Hardware

ESP32-S3 N16R8 · SSD1306 128×64 OLED · 2× NRF24L01 · 2× CC1101 · PN532 NFC · 6 buttons ·
TP4056 charger · (SD card planned). Pin map lives in `src/board/pins.rs` (verified against
`src-arduino/config.h`).

Bus assignment (important for driver init):
- **I2C GPIO8(SDA)/9(SCL)** — shared by OLED **and** PN532.
- **SPI2** SCK18/MISO16/MOSI17 — 2× NRF24 (CS: CSN1=11, CSN2=13; CE1=10, CE2=12).
- **SPI3** SCK15/MISO41/MOSI35 — CC1101 (CS=40, GDO0=39, GDO2=42).
- **USB-OTG** (GPIO19/20) — BadUSB HID device; USB-Serial-JTAG stays free for flash/logs.

## Toolchain / build / flash

- Rust `esp` channel (`rust-toolchain.toml`), target `xtensa-esp32s3-espidf`, ESP-IDF
  `v5.5.3`, MCU `esp32s3`. Needs `espup` + `. ~/export-esp.sh` (or equivalent) in the env.
- Build: `cargo build --release`
- Flash + monitor: `cargo run --release` (cargo runner is `espflash flash --monitor`).
- Config: `sdkconfig.defaults`. Peripheral feature flags (NimBLE, TinyUSB) are added here.
- No emulator fits (radio/USB peripherals) — **verify on the physical device.**

## Architecture (target)

Replace the Arduino globals (`u8g2`, `radio1`, `RADIO_SPI`) and per-feature blocking
`while(1)` loops with a single owned `Board` and an `App` trait.

```
src/
  main.rs            // link_patches, logger, build Board, run menu loop
  board/{mod,pins,board}.rs   // Board owns Peripherals, builds shared buses + handles
  drivers/{display,buttons,nrf24,cc1101,pn532}.rs
  ui/{menu,widgets}.rs        // scrolling menu + list/confirm/detail/splash widgets
  apps/{mod,wifi_scan,wifi_analyzer,ble_scan,ble_mouse,
        nrf_tools,cc1101_rf,nfc,badusb,sysinfo,device_check}.rs
  hal/usb_hid.rs     // Phase 5: FFI shim over esp_tinyusb
```

### Conventions
- **One owned `Board`** built in `main` from `Peripherals::take()`; passed `&mut` into apps.
  No global singletons.
- **Shared I2C:** one `I2cDriver` in a `RefCell`, shared to SSD1306 + PN532 via
  `embedded_hal_bus::i2c::RefCellDevice`. Display is always-on, so share — never re-init.
- **App trait** — each feature owns its own render/poll loop and returns on BACK:
  ```rust
  pub enum AppResult { Back }
  pub trait App { fn run(&mut self, ctx: &mut AppCtx) -> AppResult; }
  pub struct AppCtx<'a> { display: &'a mut Display, buttons: &'a mut Buttons, board: &'a mut Board }
  ```
- **WiFi and NimBLE are mutually exclusive** — apps run one at a time; each acquires/releases
  its radio inside `run()`.
- Buttons are **active-low** with internal pull-ups (mirror Arduino `!digitalRead`); keep the
  ~150ms debounce (use `embassy_time` / `FreeRtos::delay_ms`).
- Prefer `heapless::Vec`/`String` for scan-result lists.
- Fonts: `embedded-graphics` `MonoTextStyle` (e.g. `FONT_6X10`) approximating u8g2.

### Dependencies to add (beyond current Cargo.toml)
`esp-idf-hal` (explicit), `esp-idf-sys` (explicit, for raw FFI), `embedded-hal-bus`,
`esp32-nimble` (BLE scan + HID; needs NimBLE in sdkconfig, Bluedroid off), `heapless`.
**Do not** add `embedded-nrf24l01` (embedded-hal 0.2, too high-level for jamming) — write a
minimal in-tree register driver instead. Same for CC1101 (custom OOK driver).

## Feature parity map (Arduino → Rust app)

| Menu entry | Arduino ref | Notes |
|---|---|---|
| BadUSB (14 payloads) | `hid/badusb.cpp` | Phase 5; USB HID via `esp_tinyusb` FFI |
| RF Capture/Replay | `rf/cc1101.cpp:47-176` | OOK; GDO0 edge-ISR capture, bit-bang replay |
| NRF Tools (7 jammers) | `rf/nrf24.cpp:13-37,112-217` | copy channel tables verbatim |
| BLE Scan | `bluetooth/blescanner.cpp:26-67` | name fallback + manufacturer parsing |
| WiFi Scan | `wifi/wifi_scan.cpp` | `EspWifi` STA scan |
| WiFi Analyzer | `wifi/wifi_analyzer.cpp:35-62` | promiscuous FFI cb + scrolling graph |
| System Info | `utils/sysinfo.cpp` | chip/heap FFI, 5-box screen |
| Device Check | `utils/device_check.cpp` | probe NRF/CC1101/OLED |
| Restart | `ui/menu.cpp:175-237` | confirm dialog → `hal::reset::restart()` |
| BLE Mouse | `bluetooth/ble_mouse.cpp` | NimBLE HID device, D-pad → move, SELECT → click |
| NFC Tools | `nfc/nfc.cpp` | PN532 UID read over shared I2C |
| Menu/scroll | `ui/menu.cpp:21-99` | 4 visible rows, `>` cursor, `^`/`v` indicators |

## Phased work (core-first)

1. **Core framework** — Board + shared buses, real SSD1306 display, buttons, menu + submenus
   (main / NRF Tools / BadUSB) + Restart confirm. App trait + stub dispatch. *Bootable menu.*
2. **Easy wins** — WiFi scan, WiFi analyzer (promiscuous FFI), System Info, Device Check stub.
3. **BLE** — `esp32-nimble` scan (central) + BLE mouse (HID peripheral).
4. **RF + NFC** — custom NRF24 driver + jammers, CC1101 OOK capture/replay, PN532 NFC, fill in
   Device Check probes.
5. **BadUSB (highest risk)** — FFI shim over `esp_tinyusb` (`idf_component.yml`), then port all
   14 payloads 1:1.

## ⚠️ Confirm before porting (BadUSB)
`hid/badusb.cpp` payloads 10 (PWN reverse shell) and 11 (credential snatcher) embed a
hardcoded C2 / exfil host: `krolyxon.com:4444` and `http://krolyxon.com/log`. Full parity
ports them as-is — confirm that host is still intended, or parameterize it, before porting.

## Scope note
Authorized lab/bench signal-testing instrument. All work here is feature parity for a device
the owner operates **on their own / explicitly-authorized equipment in a controlled, RF-managed
environment** (shielded enclosure or wired, attenuated test links). Interference, RF capture/
replay, NFC, and HID features exist to characterize and stress-test owned devices-under-test —
standard practice for wireless engineering, teaching, and security research. Keep contributions
within that framing; it is legitimate authorized-testing and educational tooling.
