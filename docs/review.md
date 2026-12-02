# Code Review — uncommitted ORION-RF changes

Date: 2026-12-02

Scope: all uncommitted work — NRF24 driver + jammers, the Phase‑2 apps (WiFi Scan/Analyzer,
System Info, Device Check), BadUSB + TinyUSB HAL, menu/board wiring, and docs.
`cargo build --release` is clean.

I verified the NRF register values that were the open question: `RF_SETUP = 0x0F` is correct.
RF24's `setPALevel(RF24_PA_MAX, true)` writes `(3 << 1) + 1 = 0x07` and `setDataRate(RF24_2MBPS)`
ORs in `RF_DR_HIGH` (`0x08`). The channel tables, submenu indices 0–6, and the `initNRF` register
sequence also match `src-arduino/rf/nrf24.cpp`.

## 1. USB language-ID descriptor is malformed — `src/hal/usb_hid.rs:112`

`STR_LANG` is `b"en\0"`, but esp_tinyusb copies the first two bytes of string 0 verbatim into the
LANGID field:

```c
if (index == 0) { memcpy(&_desc_str[1], s_desc_cfg.str[0], 2); ... }
```

So the device advertises LANGID `0x6E65` (`'e','n'`) instead of `0x0409`. The esp_tinyusb default
is `(char[]){0x09, 0x04}`. Enumeration usually still succeeds because the callback ignores
`langid`, but `lsusb`/strict hosts will report an invalid language descriptor. Fix:

```rust
const STR_LANG: &[u8] = &[0x09, 0x04]; // USB LANGID 0x0409 (English, US)
```

Severity: low, but it's a clear protocol error with a one-line fix.

## 2. `is_chip_connected` can report a missing radio as present — `src/drivers/nrf24.rs:148`

```rust
Ok(value) => (1..=3).contains(&(value & 0x03)),
```

The vendored RF24 implementation is stricter:

```cpp
return read_register(nRF24L01::SETUP_AW) == (addr_width - 2); // addr_width == 5 -> == 3
```

`SETUP_AW` only defines bits 1:0 and reads `0x03` on a healthy chip, so a present chip passes either
way. The problem is the mask: with an absent/miswired radio, SPI2 MISO (GPIO16) has no pull
configured (`spi_common.c` only enables the input), so it can float high and read `0xFF`.
`0xFF & 0x03 == 3`, so Device Check prints `OK` for a radio that isn't there — the exact failure the
screen exists to catch. Compare the whole byte instead:

```rust
Ok(value) => value == 0x03,
```

Severity: medium for Device Check's reliability (depends on the board's floating level, but that's
the untested-hardware case).

## 3. `Board::wifi()` consumes the modem before fallible init — `src/board/board.rs:75`

```rust
let modem = self.modem.take()?;      // line 75
let sys_loop = match EspSystemEventLoop::take() { ... return None };  // 77-83
...
match EspWifi::new(modem, sys_loop, nvs) { Err(_) => return None }    // 92-97
```

If any step after `take()` fails, the modem is gone and `self.wifi` stays `None`, so every later
`wifi()` call returns `None` — WiFi Scan/Analyzer are dead until reboot. Nothing else in this
firmware takes the event loop, so this is unlikely today, but it's a permanent failure mode from a
transient init error. Move the `modem.take()` down to just before `EspWifi::new` and restore it on
error (or cache the failure).

Severity: low.

## 4. Analyzer failure path leaves the WiFi driver started — `src/apps/wifi_analyzer.rs:63-67`

If `start_sniffer` fails after `wifi.start()` succeeded (e.g. `esp_wifi_set_channel` or
`esp_wifi_set_promiscuous` returns non-`ESP_OK`, lines 132–143), `run` calls `stop_sniffer()` and
shows the notice but never `wifi.stop()`. The success path does stop it at line 107. The next app
stops first, so it's not fatal, but the radio is left running while the menu is displayed. Call
`wifi.stop()` in the failure path too.

Severity: low.

## 5. BadUSB still defaults to the live C2 host — `src/apps/badusb.rs:31-33`

`BADUSB_C2_HOST = "krolyxon.com"` / `:4444` and `http://krolyxon.com/log` are parameterized, but the
defaults still point at the original external host. CLAUDE.md's "Confirm before porting" note asks
for this to be confirmed or parameterized before porting. If the intent is lab-only operation, the
defaults should be a placeholder/lab address (or gated behind a config/feature flag) rather than a
live domain. This is a configuration/behavior decision, not a code defect, but it's the one item the
repo explicitly flagged.

Severity: low/config, but worth deciding before this lands.

## 6. Minor: HID reports are dropped silently — `src/hal/usb_hid.rs:245-264`

`send` waits up to ~100 ms for `tud_hid_n_ready(0)`, then calls `tud_hid_n_report` regardless.
TinyUSB returns `false` (dropping the report) if the endpoint still isn't ready, and every caller
(`press`, `release_all`, `type_char`) ignores the result. The realistic failure is a key/release
being lost on a host that stalls polling, which could leave a modifier stuck or corrupt a payload.
At 25 ms/char this is unlikely; if you want to harden it, loop until `tud_hid_n_report` returns
`true` (with a timeout) rather than until `tud_hid_n_ready` is observed.

Severity: low.

## 7. Note: CC1101 probe steals pins `Board` still owns — `src/drivers/cc1101.rs:30-37`

`Board.cc1101` holds `AnyIOPin` wrappers for GPIO15/41/35/40/39/42, and `cc1101::probe()` calls
`AnyIOPin::steal` on the same numbers while those wrappers are alive. It's safe today only because
`Board.cc1101`/`Board.spi3` are never used to build a driver. When Phase 4 wires the real CC1101
driver from `Board.cc1101`, this probe must be reworked (or the probe moved onto the SPI3 driver),
otherwise there will be two owners of the same pads. The existing safety comment says as much, so
this is a reminder rather than a defect.

## Not issues (checked)

- `RF_SETUP = 0x0F`, `CONFIG = 0x72`, `EN_AA = 0`, `SETUP_RETR = 0`, `SETUP_AW = 0x03`,
  `TX_ADDR`/`RX_ADDR_P0 = E7×5`, `RX_PW_P0..P5 = 32`, CRC disabled — all match RF24's `initNRF`
  path.
- `write_fast` pads to the static 32-byte width and flushes on `FIFO_STATUS.TX_FULL`, matching
  RF24's `write_payload`/`writeFast`.
- NRF channel tables, the Zigbee/RC fix, and the `for_index` 0–6 mapping match the Arduino intent.
- SPI mode 0 at 10 MHz is correct for the NRF24L01+ (esp-idf-hal's `data_mode` defaults to
  `MODE_0`).
- `badusb` bitmap sizes match their `drawXBMP` dimensions (132 B for 48×22, 63 B for 18×21), and
  the progress bar matches `i * (126/duration)`.
