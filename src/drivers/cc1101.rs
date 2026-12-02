//! CC1101 presence probe (Phase 2 subset).
//!
//! Phase 4 replaces this module with the OOK capture/replay driver
//! (`set_mhz`, `set_modulation`, GDO0 edge capture, ...). Device Check only
//! needs the VERSION status register, matching `ELECHOUSE_cc1101.getCC1101()`
//! in `src-arduino/utils/device_check.cpp`.
//!
//! Parity reference: `lib-arduino/ELECHOUSE_CC1101/ELECHOUSE_CC1101_SRC_DRV.cpp`
//! `SpiReadStatus` / `getCC1101`.

use esp_idf_hal::delay::Ets;
use esp_idf_hal::gpio::{AnyIOPin, PinDriver};

use crate::board::pins;

use super::bitbang_spi::BitBangSpi;

/// SPI header bits and the VERSION status register.
const READ_BURST: u8 = 0xC0;
const VERSION: u8 = 0x31;

/// Probe the CC1101 on SPI3.
///
/// `VERSION` is a status register read with the burst bit (`0xC0 | 0x31`):
/// a chip answers with a non-zero revision byte, an empty bus reads 0x00
/// (MISO is pulled down by the probe).
pub fn probe() -> bool {
    // SAFETY: Device Check runs between apps; the CC1101 bus is idle and the
    // pins are released when the drivers are dropped. Note that `Board.cc1101`
    // still holds `AnyIOPin` wrappers for these same pads, so this only stays
    // sound because nothing builds a CC1101 driver from them yet. When Phase 4
    // wires up the real driver, move the probe onto that SPI3 driver (or have
    // it take the pins from `Board`) instead of stealing them here.
    let Some(mut spi) = (unsafe {
        BitBangSpi::new(pins::CC1101_SCK, pins::CC1101_MOSI, pins::CC1101_MISO)
    }) else {
        return false;
    };
    let Ok(mut cs) = PinDriver::output(unsafe { AnyIOPin::steal(pins::CC1101_CS as u8) }) else {
        return false;
    };

    let _ = cs.set_low();
    Ets::delay_us(2);
    spi.transfer(READ_BURST | VERSION);
    let version = spi.transfer(0xFF);
    let _ = cs.set_high();

    version > 0
}
