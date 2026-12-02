// Bindings for the managed `espressif/esp_tinyusb` component (BadUSB / USB HID).
//
// Kept in its own `bindings_module = "tinyusb"` so the TinyUSB headers do not
// duplicate root `esp-idf-sys` symbols.
//
// Two workarounds are needed for the esp-idf-sys 0.37.2 + esp_tinyusb 3.0.1
// combination, both driven from `.cargo/config.toml`:
//
//  * esp-idf-sys' own `bindings.h` includes TinyUSB headers whenever the extra
//    component is enabled, but that block still expects the esp_tinyusb 2.x
//    header layout (`tinyusb_types.h`, `tusb_tasks.h`, ...). It is therefore
//    compiled with `ESP_IDF_COMP_ESPRESSIF__ESP_TINYUSB_ENABLED` undefined, so
//    this header must not depend on that macro.
//  * `CFG_TUSB_MCU` is a PUBLIC compile option of the component and does not
//    reach bindgen, so it is provided via `BINDGEN_EXTRA_CLANG_ARGS`.
//
// Reference: `src-arduino/hid/badusb.cpp` (Arduino `USBHIDKeyboard`).
#pragma once

#ifndef CFG_TUSB_MCU
#define CFG_TUSB_MCU OPT_MCU_ESP32S3
#endif

#include "tinyusb.h"
#include "class/hid/hid_device.h"
