//! Device Check (parity: `src-arduino/utils/device_check.cpp`).
//!
//! Probes both NRF24s and the CC1101 once on entry, then lists the four
//! devices with `OK`/`FAIL`. The OLED is always OK because this screen is
//! drawn on it. The NRF probe mirrors Arduino `checkNRF`, which reinitialises
//! the radio, so a following jammer simply configures it again.

use esp_idf_hal::delay::FreeRtos;

use crate::apps::{App, AppCtx, AppResult};
use crate::board::board::Board;
use crate::drivers::buttons::debounce;
use crate::drivers::cc1101;
use crate::drivers::display::Display;
use crate::ui::widgets;

const ITEMS: usize = 4;
/// Arduino keeps `VISIBLE_ROWS` at 5 even though only 4 items exist.
const VISIBLE_ROWS: usize = 5;

const LABELS: [&str; ITEMS] = ["NRF1", "NRF2", "CC1101", "OLED"];

struct Status {
    nrf1: bool,
    nrf2: bool,
    cc1101: bool,
    oled: bool,
}

impl Status {
    fn probe(board: &mut Board) -> Self {
        // Both radios are long-lived Board resources now; `check` reproduces
        // Arduino `checkNRF` (power down, begin, isChipConnected).
        let nrf1 = board.nrf1.check();
        let nrf2 = board.nrf2.check();
        let cc1101 = cc1101::probe();
        log::info!("device check: NRF1={nrf1} NRF2={nrf2} CC1101={cc1101}");

        Self {
            nrf1,
            nrf2,
            cc1101,
            // Parity: the Arduino build hard-codes `oled = true`; this screen
            // is only visible if the panel works.
            oled: true,
        }
    }

    fn value(&self, item: usize) -> bool {
        match item {
            0 => self.nrf1,
            1 => self.nrf2,
            2 => self.cc1101,
            _ => self.oled,
        }
    }
}

pub struct DeviceCheck;

impl App for DeviceCheck {
    fn run(&mut self, ctx: &mut AppCtx) -> AppResult {
        let status = Status::probe(ctx.board);
        let mut selected = 0usize;
        let mut offset = 0usize;

        loop {
            draw(ctx.display, &status, selected, &mut offset);

            if ctx.buttons.up() {
                selected = if selected == 0 { ITEMS - 1 } else { selected - 1 };
                debounce();
            } else if ctx.buttons.down() {
                selected = (selected + 1) % ITEMS;
                debounce();
            } else if ctx.buttons.back() {
                debounce();
                return AppResult::Back;
            } else {
                FreeRtos::delay_ms(20);
            }
        }
    }
}

/// Scrolling list with the selected row inverted (Arduino `drawStatus`).
fn draw(d: &mut Display, status: &Status, selected: usize, offset: &mut usize) {
    if selected < *offset {
        *offset = selected;
    }
    if selected >= *offset + VISIBLE_ROWS {
        *offset = selected - VISIBLE_ROWS + 1;
    }

    d.clear();

    for row in 0..VISIBLE_ROWS {
        let item = *offset + row;
        if item >= ITEMS {
            break;
        }

        let value = status.value(item);
        widgets::row_pair(
            d,
            12 + row as i32 * 10,
            LABELS[item],
            if value { "OK" } else { "FAIL" },
            item == selected,
        );
    }

    d.flush();
}
