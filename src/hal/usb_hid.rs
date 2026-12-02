//! USB HID keyboard over the managed `espressif/esp_tinyusb` component.
//!
//! Parity reference: `src-arduino/hid/badusb.cpp`, which uses the Arduino
//! `USBHIDKeyboard` class. Everything the payloads need is here: install the
//! TinyUSB device stack with a boot-keyboard interface, wait for the host to
//! mount it, then press/release keys and type ASCII text.
//!
//! While the driver is installed, USB-Serial-JTAG (the usual log/flash port) is
//! disconnected because TinyUSB owns the USB-OTG pads (GPIO19/20); the BadUSB
//! app uninstalls it again before returning to the menu.

use core::ffi::{c_char, c_void};
use core::sync::atomic::{AtomicBool, Ordering};

use esp_idf_hal::delay::FreeRtos;
use esp_idf_svc::sys::tinyusb::{
    hid_report_type_t, tinyusb_config_t, tinyusb_desc_config_t, tinyusb_driver_install,
    tinyusb_driver_uninstall, tinyusb_phy_config_t, tinyusb_port_t_TINYUSB_PORT_FULL_SPEED_0,
    tinyusb_task_config_t, tud_hid_n_ready, tud_hid_n_report, tud_mounted, tusb_desc_device_t,
};
use esp_idf_svc::sys::ESP_OK;

// ---------------------------------------------------------------------------
// HID key codes (USB HID Usage Tables, keyboard page 0x07)
// ---------------------------------------------------------------------------

pub const MOD_NONE: u8 = 0x00;
pub const MOD_LEFT_CTRL: u8 = 0x01;
pub const MOD_LEFT_SHIFT: u8 = 0x02;
pub const MOD_LEFT_ALT: u8 = 0x04;
pub const MOD_LEFT_GUI: u8 = 0x08;

pub const KEY_ENTER: u8 = 0x28;
pub const KEY_ESC: u8 = 0x29;
pub const KEY_BACKSPACE: u8 = 0x2A;
pub const KEY_TAB: u8 = 0x2B;
pub const KEY_SPACE: u8 = 0x2C;
pub const KEY_LEFT_ARROW: u8 = 0x50;

// ---------------------------------------------------------------------------
// Descriptors
// ---------------------------------------------------------------------------

/// VID/PID for the composite "Orion-RF HID" device. 0x303A is Espressif's
/// vendor ID; nothing here depends on the host knowing the product.
const USB_VID: u16 = 0x303A;
const USB_PID: u16 = 0x4004;

/// Boot-keyboard report descriptor: modifier byte, reserved byte, 6 key codes.
#[rustfmt::skip]
static REPORT_DESC: [u8; 45] = [
    0x05, 0x01, // Usage Page (Generic Desktop)
    0x09, 0x06, // Usage (Keyboard)
    0xA1, 0x01, // Collection (Application)
    0x05, 0x07, //   Usage Page (Key Codes)
    0x19, 0xE0, //   Usage Minimum (224)
    0x29, 0xE7, //   Usage Maximum (231)
    0x15, 0x00, //   Logical Minimum (0)
    0x25, 0x01, //   Logical Maximum (1)
    0x75, 0x01, //   Report Size (1)
    0x95, 0x08, //   Report Count (8)
    0x81, 0x02, //   Input (Data, Variable, Absolute) - modifier byte
    0x95, 0x01, //   Report Count (1)
    0x75, 0x08, //   Report Size (8)
    0x81, 0x01, //   Input (Constant) - reserved byte
    0x95, 0x06, //   Report Count (6)
    0x75, 0x08, //   Report Size (8)
    0x15, 0x00, //   Logical Minimum (0)
    0x25, 0x65, //   Logical Maximum (101)
    0x05, 0x07, //   Usage Page (Key Codes)
    0x19, 0x00, //   Usage Minimum (0)
    0x29, 0x65, //   Usage Maximum (101)
    0x81, 0x00, //   Input (Data, Array) - key array
    0xC0, // End Collection
];

const CONFIG_DESC_LEN: usize = 9 + 9 + 9 + 7;

/// Configuration + HID interface + endpoint descriptors (one keyboard).
#[rustfmt::skip]
static CONFIG_DESC: [u8; CONFIG_DESC_LEN] = [
    // Configuration descriptor
    0x09, 0x02, CONFIG_DESC_LEN as u8, 0x00, 0x01, 0x01, 0x00, 0x80, 0x32,
    // Interface descriptor (HID, boot keyboard, 1 endpoint)
    0x09, 0x04, 0x00, 0x00, 0x01, 0x03, 0x01, 0x01, 0x00,
    // HID descriptor
    0x09, 0x21, 0x11, 0x01, 0x00, 0x01, 0x22, REPORT_DESC.len() as u8, 0x00,
    // Endpoint descriptor (interrupt IN, 8-byte reports, 10 ms)
    0x07, 0x05, 0x81, 0x03, 0x08, 0x00, 0x0A,
];

static DEVICE_DESC: tusb_desc_device_t = tusb_desc_device_t {
    bLength: 18,
    bDescriptorType: 1, // DEVICE
    bcdUSB: 0x0200,
    bDeviceClass: 0,     // per-interface
    bDeviceSubClass: 0,  //
    bDeviceProtocol: 0,  //
    bMaxPacketSize0: 64, // full speed
    idVendor: USB_VID,
    idProduct: USB_PID,
    bcdDevice: 0x0100,
    iManufacturer: 1,
    iProduct: 2,
    iSerialNumber: 3,
    bNumConfigurations: 1,
};

const STR_MANUFACTURER: &[u8] = b"Orion-RF\0";
const STR_PRODUCT: &[u8] = b"Orion-RF HID\0";
const STR_SERIAL: &[u8] = b"ORION0001\0";
// String 0 is not UTF-16 like the other strings: esp_tinyusb copies its first
// two bytes verbatim into the LANGID field, so it must be the little-endian
// USB language ID 0x0409 (English, US).
const STR_LANG: &[u8] = &[0x09, 0x04];

/// TinyUSB wants `const char **`; raw pointers are not `Sync`, so wrap them.
struct StringTable([*const c_char; 4]);

// SAFETY: the pointers are `'static` and point at immutable `&'static [u8]`.
unsafe impl Sync for StringTable {}

static STRINGS: StringTable = StringTable([
    STR_LANG.as_ptr() as *const c_char,
    STR_MANUFACTURER.as_ptr() as *const c_char,
    STR_PRODUCT.as_ptr() as *const c_char,
    STR_SERIAL.as_ptr() as *const c_char,
]);

// ---------------------------------------------------------------------------
// TinyUSB device-class callbacks (required by the HID class driver)
// ---------------------------------------------------------------------------

#[no_mangle]
pub extern "C" fn tud_hid_descriptor_report_cb(_instance: u8) -> *const u8 {
    REPORT_DESC.as_ptr()
}

#[no_mangle]
pub extern "C" fn tud_hid_get_report_cb(
    _instance: u8,
    _report_id: u8,
    _report_type: hid_report_type_t,
    _buffer: *mut u8,
    _reqlen: u16,
) -> u16 {
    0
}

#[no_mangle]
pub extern "C" fn tud_hid_set_report_cb(
    _instance: u8,
    _report_id: u8,
    _report_type: hid_report_type_t,
    _buffer: *const u8,
    _bufsize: u16,
) {
    // Host LED state (caps lock etc.) - nothing to do.
}

// ---------------------------------------------------------------------------
// Driver wrapper
// ---------------------------------------------------------------------------

static INSTALLED: AtomicBool = AtomicBool::new(false);

pub struct UsbHid {
    mounted: bool,
}

impl UsbHid {
    pub fn new() -> Self {
        Self { mounted: false }
    }

    /// Install the TinyUSB device stack. Returns `false` if the component
    /// refused to start (e.g. already installed).
    pub fn install(&mut self) -> bool {
        if INSTALLED.load(Ordering::SeqCst) {
            return true;
        }

        let config = tinyusb_config_t {
            port: tinyusb_port_t_TINYUSB_PORT_FULL_SPEED_0,
            phy: tinyusb_phy_config_t {
                skip_setup: false,
                self_powered: false,
                vbus_monitor_io: -1,
            },
            task: tinyusb_task_config_t {
                size: 4096,
                priority: 5,
                xCoreID: 0,
            },
            descriptor: tinyusb_desc_config_t {
                device: &DEVICE_DESC,
                qualifier: core::ptr::null(),
                string: STRINGS.0.as_ptr() as *mut *const c_char,
                string_count: STRINGS.0.len() as i32,
                full_speed_config: CONFIG_DESC.as_ptr(),
                high_speed_config: core::ptr::null(),
            },
            pm_lock_enable: false,
            event_cb: None,
            event_arg: core::ptr::null_mut(),
        };

        let err = unsafe { tinyusb_driver_install(&config) };
        if err == ESP_OK {
            INSTALLED.store(true, Ordering::SeqCst);
            true
        } else {
            log::error!("tinyusb_driver_install failed: {err}");
            false
        }
    }

    /// Stop the device stack so USB-Serial-JTAG can take the pads back.
    pub fn uninstall(&mut self) {
        if !INSTALLED.swap(false, Ordering::SeqCst) {
            return;
        }
        self.mounted = false;
        let err = unsafe { tinyusb_driver_uninstall() };
        if err != ESP_OK {
            log::warn!("tinyusb_driver_uninstall failed: {err}");
        }
    }

    /// Wait for the host to enumerate the keyboard. The Arduino build has no
    /// equivalent because its keyboard object is always present; payloads rely
    /// on the host being ready, so we poll instead of sleeping blindly.
    pub fn wait_mounted(&mut self, timeout_ms: u32) -> bool {
        let mut waited = 0;
        while waited < timeout_ms {
            if unsafe { tud_mounted() } {
                self.mounted = true;
                return true;
            }
            FreeRtos::delay_ms(10);
            waited += 10;
        }
        log::warn!("USB HID not mounted after {timeout_ms} ms");
        false
    }

    /// Send one 8-byte boot-keyboard report, waiting briefly for the endpoint.
    pub fn send(&self, modifiers: u8, keys: &[u8]) -> bool {
        if !self.mounted {
            return false;
        }

        let mut report = [0u8; 8];
        report[0] = modifiers;
        for (slot, key) in report[2..].iter_mut().zip(keys.iter().take(6)) {
            *slot = *key;
        }

        // Wait for the endpoint and retry the report itself. TinyUSB drops the
        // report (returns `false`) if the endpoint still is not ready, and a
        // lost key or release could leave a modifier stuck; loop until it is
        // accepted or the ~100 ms budget runs out.
        for _ in 0..50 {
            if unsafe { tud_hid_n_ready(0) }
                && unsafe {
                    tud_hid_n_report(0, 0, report.as_ptr() as *const c_void, report.len() as u16)
                }
            {
                return true;
            }
            FreeRtos::delay_ms(2);
        }

        false
    }

    /// Release every key (Arduino `releaseAll`).
    pub fn release_all(&self) {
        let _ = self.send(MOD_NONE, &[]);
    }

    /// Press a key while holding modifiers, then release it (Arduino `press`).
    pub fn press(&self, modifiers: u8, key: u8) {
        self.send(modifiers, &[key]);
        FreeRtos::delay_ms(7);
        self.release_all();
    }

    /// Hold a key down without releasing (Arduino `press` without release).
    pub fn hold(&self, modifiers: u8, key: u8) {
        self.send(modifiers, &[key]);
    }

    /// Tap a key without modifiers.
    pub fn tap(&self, key: u8) {
        self.press(MOD_NONE, key);
    }

    pub fn enter(&self) {
        self.tap(KEY_ENTER);
    }

    pub fn left_arrow(&self) {
        self.tap(KEY_LEFT_ARROW);
    }

    /// Left-GUI + key (Arduino `Keyboard.press(KEY_LEFT_GUI); press(key)`).
    pub fn shortcut(&self, key: u8) {
        self.send(MOD_LEFT_GUI, &[key]);
        FreeRtos::delay_ms(100);
        self.release_all();
    }

    /// Type one ASCII character (Arduino `Keyboard.print(char)`).
    pub fn type_char(&self, c: char) {
        if let Some((modifier, key)) = char_to_hid(c) {
            self.press(modifier, key);
        }
    }

    /// Type a string character by character.
    pub fn print(&self, text: &str) {
        for c in text.chars() {
            self.type_char(c);
        }
    }

    /// Character-by-character typing with a settle delay, matching `typeSlow`
    /// (25 ms per character).
    pub fn type_slow(&self, text: &str, delay_ms: u32) {
        for c in text.chars() {
            self.type_char(c);
            FreeRtos::delay_ms(delay_ms);
        }
    }

    /// Arduino `runCommand`: Win+R, type the command, press Enter.
    pub fn run_command(&self, command: &str) {
        self.send(MOD_LEFT_GUI, &[0x15]); // 'r'
        FreeRtos::delay_ms(100);
        self.release_all();
        FreeRtos::delay_ms(300);
        self.print(command);
        self.enter();
    }
}

impl Drop for UsbHid {
    fn drop(&mut self) {
        self.uninstall();
    }
}

// ---------------------------------------------------------------------------
// ASCII -> HID (US layout)
// ---------------------------------------------------------------------------

/// Map a printable ASCII character to a HID modifier + key code.
fn char_to_hid(c: char) -> Option<(u8, u8)> {
    let shift = MOD_LEFT_SHIFT;
    let plain = MOD_NONE;

    let mapping = match c {
        '\n' | '\r' => return Some((plain, KEY_ENTER)),
        '\t' => return Some((plain, KEY_TAB)),
        ' ' => (plain, KEY_SPACE),

        'a'..='z' => (plain, 0x04 + (c as u8 - b'a')),
        'A'..='Z' => (shift, 0x04 + (c as u8 - b'A')),
        '1'..='9' => (plain, 0x1E + (c as u8 - b'1')),
        '0' => (plain, 0x27),

        '!' => (shift, 0x1E),
        '@' => (shift, 0x1F),
        '#' => (shift, 0x20),
        '$' => (shift, 0x21),
        '%' => (shift, 0x22),
        '^' => (shift, 0x23),
        '&' => (shift, 0x24),
        '*' => (shift, 0x25),
        '(' => (shift, 0x26),
        ')' => (shift, 0x27),

        '-' => (plain, 0x2D),
        '_' => (shift, 0x2D),
        '=' => (plain, 0x2E),
        '+' => (shift, 0x2E),
        '[' => (plain, 0x2F),
        '{' => (shift, 0x2F),
        ']' => (plain, 0x30),
        '}' => (shift, 0x30),
        '\\' => (plain, 0x31),
        '|' => (shift, 0x31),
        ';' => (plain, 0x33),
        ':' => (shift, 0x33),
        '\'' => (plain, 0x34),
        '"' => (shift, 0x34),
        '`' => (plain, 0x35),
        '~' => (shift, 0x35),
        ',' => (plain, 0x36),
        '<' => (shift, 0x36),
        '.' => (plain, 0x37),
        '>' => (shift, 0x37),
        '/' => (plain, 0x38),
        '?' => (shift, 0x38),

        _ => return None,
    };

    Some(mapping)
}
