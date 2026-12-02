//! Minimal in-tree NRF24L01+ register driver.
//!
//! Parity reference: `src-arduino/rf/nrf24.cpp` (`initNRF`, `startJammer`) and
//! the RF24 library calls they make. Only the register subset the jammers and
//! Device Check need is implemented; this is deliberately lower level than
//! `embedded-nrf24l01` so the exact Arduino register sequence is preserved.
//!
//! Both radios share the SPI2 bus. The bus driver is created once (and leaked
//! to `'static`) in `main`; each radio owns a `SpiDeviceDriver` for its own CSN
//! pin plus a `PinDriver` for its CE line.

use esp_idf_hal::delay::Ets;
use esp_idf_hal::gpio::{AnyIOPin, Output, PinDriver};
use esp_idf_hal::spi::{config::Config as SpiConfig, SpiDeviceDriver, SpiDriver};
use esp_idf_hal::sys::EspError;
use esp_idf_hal::units::Hertz;

/// SPI commands (datasheet 8.3.1).
const R_REGISTER: u8 = 0x00;
const W_REGISTER: u8 = 0x20;
const W_TX_PAYLOAD: u8 = 0xA0;
const FLUSH_TX: u8 = 0xE1;
const FLUSH_RX: u8 = 0xE2;

/// Registers used by the Arduino build.
const CONFIG: u8 = 0x00;
const EN_AA: u8 = 0x01;
const SETUP_AW: u8 = 0x03;
const SETUP_RETR: u8 = 0x04;
const RF_CH: u8 = 0x05;
const RF_SETUP: u8 = 0x06;
const STATUS: u8 = 0x07;
const RX_ADDR_P0: u8 = 0x0A;
const TX_ADDR: u8 = 0x10;
const RX_PW_P0: u8 = 0x11;
const FIFO_STATUS: u8 = 0x17;

/// `CONFIG` with all three IRQ sources masked, CRC disabled and PRIM_RX=0.
/// RF24's `begin` sets the masks and `initNRF`'s
/// `setCRCLength(RF24_CRC_DISABLED)` clears EN_CRC/CRCO; the IRQ pin is not
/// wired, so the masks only keep it quiet. `PWR_UP` is OR-ed in when the radio
/// should transmit.
const CONFIG_MASKED: u8 = 0x70; // MASK_RX_DR | MASK_TX_DS | MASK_MAX_RT
const CONFIG_PWR_UP: u8 = 0x02;
/// `RF_SETUP`: 2 Mbps (`RF_DR_HIGH`) + PA max + LNA. RF24's
/// `setPALevel(RF24_PA_MAX, true)` writes `(3 << 1) | 1` and
/// `setDataRate(2MBPS)` adds `RF_DR_HIGH` (bit 3), so the byte is `0x0F`.
const RF_SETUP_2MBPS_PA_MAX: u8 = 0x0F;
/// `STATUS` write-1-to-clear bits: RX_DR | TX_DS | MAX_RT.
const STATUS_CLEAR: u8 = 0x70;
/// `FIFO_STATUS.TX_FULL`.
const FIFO_TX_FULL: u8 = 0x20;

/// RF24 default writing address (`0xE7E7E7E7E7`, 5 bytes).
const ADDRESS: [u8; 5] = [0xE7; 5];

/// Static payload width (`RF24::setPayloadSize` default is 32).
const MAX_PAYLOAD: usize = 32;

/// The leaked SPI2 bus both radios share.
pub type NrfBus = &'static SpiDriver<'static>;

pub struct Nrf24 {
    spi: SpiDeviceDriver<'static, NrfBus>,
    ce: PinDriver<'static, Output>,
}

impl Nrf24 {
    /// Attach one radio to the shared SPI2 bus.
    ///
    /// CE is left low until [`begin`](Self::begin) so the radio stays quiet
    /// during boot and after a jammer/Device Check run.
    pub fn new(
        bus: NrfBus,
        csn: AnyIOPin<'static>,
        ce: AnyIOPin<'static>,
    ) -> Result<Self, EspError> {
        // NRF24L01+ supports up to 10 MHz; mode 0 is the reset default.
        let config = SpiConfig::new().baudrate(Hertz(10_000_000));
        let spi = SpiDeviceDriver::new(bus, Some(csn), &config)?;
        let mut ce = PinDriver::output(ce)?;
        ce.set_low()?;

        Ok(Self { spi, ce })
    }

    /// Configure the radio for continuous TX, mirroring `initNRF`.
    pub fn begin(&mut self) -> Result<(), EspError> {
        self.ce.set_low()?;
        // Stay powered down while reconfiguring.
        self.write_reg(CONFIG, CONFIG_MASKED)?;
        self.write_reg(EN_AA, 0)?;
        self.write_reg(SETUP_AW, 0x03)?; // 5-byte address width
        self.write_reg(SETUP_RETR, 0)?; // setRetries(0, 0)
        self.write_reg(RF_CH, 76)?;
        self.flush_tx()?;
        self.flush_rx()?;
        self.write_reg(STATUS, STATUS_CLEAR)?;
        self.write_reg(RF_SETUP, RF_SETUP_2MBPS_PA_MAX)?;
        self.write_reg_multi(TX_ADDR, &ADDRESS)?;
        self.write_reg_multi(RX_ADDR_P0, &ADDRESS)?;
        // RF24::begin's setPayloadSize(32) for all six pipes.
        for pipe in 0..6 {
            self.write_reg(RX_PW_P0 + pipe, MAX_PAYLOAD as u8)?;
        }

        // Power up in TX mode, then give the crystal time to settle.
        self.write_reg(CONFIG, CONFIG_PWR_UP | CONFIG_MASKED)?;
        Ets::delay_ms(5);
        self.ce.set_high()?;

        Ok(())
    }

    pub fn set_channel(&mut self, channel: u8) -> Result<(), EspError> {
        self.write_reg(RF_CH, channel)
    }

    /// Queue one payload without blocking (`RF24::writeFast`).
    ///
    /// Dynamic payloads are off in `begin`, so RF24 pads every write to the
    /// static 32-byte width; a short `W_TX_PAYLOAD` would leave the FIFO entry
    /// incomplete. If the TX FIFO is full, flush it and retry once; the
    /// jammers do not care about losing packets, only about keeping the carrier
    /// busy.
    pub fn write_fast(&mut self, payload: &[u8]) -> Result<(), EspError> {
        if self.read_reg(FIFO_STATUS)? & FIFO_TX_FULL != 0 {
            self.flush_tx()?;
        }

        self.ce.set_high()?;

        let mut buf = [0u8; 1 + MAX_PAYLOAD];
        buf[0] = W_TX_PAYLOAD;
        let len = payload.len().min(MAX_PAYLOAD);
        buf[1..=len].copy_from_slice(&payload[..len]);
        self.spi.write(&buf)
    }

    /// Clear PWR_UP and drive CE low (`RF24::powerDown`).
    pub fn power_down(&mut self) -> Result<(), EspError> {
        self.ce.set_low()?;
        self.write_reg(CONFIG, CONFIG_MASKED)
    }

    /// RF24 `isChipConnected`: `SETUP_AW` only defines bits 1:0 and resets to
    /// 0x03, so a real chip always reads exactly 0x03 there. Compare the whole
    /// byte rather than masking: an absent radio leaves MISO floating, which
    /// can read 0xFF (masking it would falsely report a chip as present).
    pub fn is_chip_connected(&mut self) -> bool {
        match self.read_reg(SETUP_AW) {
            Ok(value) => value == 0x03,
            Err(_) => false,
        }
    }

    /// Device Check probe (parity: `checkNRF`): power down, re-init, then ask
    /// the chip whether it is there. Leaves the radio configured for TX.
    pub fn check(&mut self) -> bool {
        let _ = self.power_down();
        Ets::delay_ms(5);

        if self.begin().is_err() {
            return false;
        }

        Ets::delay_ms(5);
        self.is_chip_connected()
    }

    fn write_reg(&mut self, reg: u8, value: u8) -> Result<(), EspError> {
        self.spi.write(&[W_REGISTER | (reg & 0x1F), value])
    }

    fn write_reg_multi(&mut self, reg: u8, data: &[u8]) -> Result<(), EspError> {
        let mut buf = [0u8; 6];
        buf[0] = W_REGISTER | (reg & 0x1F);
        let len = data.len().min(buf.len() - 1);
        buf[1..=len].copy_from_slice(&data[..len]);
        self.spi.write(&buf[..=len])
    }

    fn read_reg(&mut self, reg: u8) -> Result<u8, EspError> {
        let mut buf = [R_REGISTER | (reg & 0x1F), 0xFF];
        self.spi.transfer_in_place(&mut buf)?;
        Ok(buf[1])
    }

    fn flush_tx(&mut self) -> Result<(), EspError> {
        self.spi.write(&[FLUSH_TX])
    }

    fn flush_rx(&mut self) -> Result<(), EspError> {
        self.spi.write(&[FLUSH_RX])
    }
}
