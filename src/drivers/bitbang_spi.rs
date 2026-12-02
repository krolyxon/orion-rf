//! Minimal bit-banged SPI (mode 0) for one-shot chip-presence probes.
//!
//! The NRF24s now have a real hardware-SPI driver; this helper remains for the
//! CC1101 `VERSION` probe, which runs before the full CC1101 driver exists and
//! must be re-runnable. `SpiDriver` takes ownership of its pins, which does not
//! fit a one-shot probe, so this helper borrows the GPIO numbers instead: it
//! steals the pins (the same trick the CC1101 replay path will use), drives
//! them for the duration of one probe, then drops them back to inputs.
//!
//! This is deliberately probe-grade only: the hardware SPI3 driver replaces it
//! for the real CC1101 capture/replay feature in Phase 4.

use esp_idf_hal::delay::Ets;
use esp_idf_hal::gpio::{
    AnyIOPin, Input, Level, Output, PinDriver, Pull,
};

/// ~1 us per half period (~500 kHz), comfortably inside both radios' limits
/// and slow enough to ignore wiring.
const HALF_PERIOD_US: u32 = 1;

pub struct BitBangSpi {
    sck: PinDriver<'static, Output>,
    mosi: PinDriver<'static, Output>,
    miso: PinDriver<'static, Input>,
}

impl BitBangSpi {
    /// Take temporary control of SCK/MOSI/MISO by GPIO number.
    ///
    /// # Safety
    /// The caller must ensure nothing else drives these pins while the value is
    /// alive. Today that is only the Device Check probe, which runs between
    /// apps with both radio buses idle.
    pub unsafe fn new(sck: i32, mosi: i32, miso: i32) -> Option<Self> {
        let sck = PinDriver::output(AnyIOPin::steal(sck as u8)).ok()?;
        let mosi = PinDriver::output(AnyIOPin::steal(mosi as u8)).ok()?;
        // Pull MISO down so an unpopulated header reads 0x00 instead of noise.
        let miso = PinDriver::input(AnyIOPin::steal(miso as u8), Pull::Down).ok()?;

        Some(Self { sck, mosi, miso })
    }

    /// Full-duplex transfer of one byte (SPI mode 0: sample on the rising edge).
    pub fn transfer(&mut self, byte: u8) -> u8 {
        let mut received = 0u8;

        for bit in (0..8).rev() {
            let level = if byte & (1 << bit) != 0 {
                Level::High
            } else {
                Level::Low
            };
            let _ = self.mosi.set_level(level);
            Ets::delay_us(HALF_PERIOD_US);

            let _ = self.sck.set_high();
            Ets::delay_us(HALF_PERIOD_US);
            if self.miso.is_high() {
                received |= 1 << bit;
            }

            let _ = self.sck.set_low();
            Ets::delay_us(HALF_PERIOD_US);
        }

        received
    }
}
