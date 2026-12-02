//! Reusable screens drawn with the [`Display`] primitives.
//!
//! Coordinates mirror the Arduino reference so the ported UI looks the same.

use crate::drivers::display::Display;

/// Boot splash (parity: `src-arduino/main.cpp` `showSplash`).
pub fn splash(d: &mut Display) {
    d.clear();
    d.title(10, 40, "Orion-RF");
    d.text(25, 58, "Initializing...");
    d.flush();
}

/// Placeholder screen for features not yet ported. Replaced by the real app in
/// its phase; until then every unimplemented menu entry lands here.
pub fn stub(d: &mut Display, name: &str) {
    d.clear();
    d.text(0, 14, name);
    d.text(0, 34, "Not implemented");
    d.text(0, 54, "BACK to return");
    d.flush();
}

/// One list row, optionally inverted (u8g2 `drawBox` + `setDrawColor(0)`).
/// The caller owns the buffer and `flush`.
pub fn row(d: &mut Display, y: i32, text: &str, selected: bool) {
    if selected {
        d.fill_rect(0, y - 10, 128, 12);
        d.text_rev(2, y, text);
    } else {
        d.text(2, y, text);
    }
}

/// A list row with a left label and a right-hand status column
/// (Device Check `NRF1 ... OK`).
pub fn row_pair(d: &mut Display, y: i32, label: &str, status: &str, selected: bool) {
    if selected {
        d.fill_rect(0, y - 9, 128, 10);
        d.text_rev(2, y, label);
        d.text_rev(80, y, status);
    } else {
        d.text(2, y, label);
        d.text(80, y, status);
    }
}
