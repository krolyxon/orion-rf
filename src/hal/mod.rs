//! HAL shims that sit directly on ESP-IDF instead of `embedded-hal`.
//!
//! `usb_hid` is the TinyUSB HID keyboard used by the BadUSB payloads. The
//! FFI bindings themselves come from the managed `espressif/esp_tinyusb`
//! component, exposed as `esp_idf_svc::sys::tinyusb`
//! (see `src/hal/tinyusb_bindings.h`).

pub mod usb_hid;
