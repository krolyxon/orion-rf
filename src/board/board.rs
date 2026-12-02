//! The one owned `Board`, built in `main` from `Peripherals::take()`.
//!
//! It owns the shared buses and the peripheral/pin handles that later phases
//! consume (radios, CC1101, WiFi/BLE modem). Display and Buttons are built as
//! siblings in `main` and reach apps via `AppCtx`, not through `Board`.
//!
//! The shared I2C lives behind a `'static` `RefCell` so SSD1306 (always-on) and
//! PN532 can both hold `RefCellDevice`s over it without re-initialising the bus.
//! The two NRF24s are built in `main` (shared, leaked SPI2 bus) and owned here
//! for the whole program.
//!
//! WiFi and temperature resources are created lazily on first use and then
//! kept alive for the rest of the program:
//! - `wifi` is the single `EspWifi` instance shared by the WiFi apps. Its
//!   driver init is expensive, so it is built once and merely stopped/started
//!   afterwards.
//! - `temp` holds the temperature sensor driver once System Info has opened it.

use core::cell::RefCell;

use esp_idf_hal::gpio::AnyIOPin;
use esp_idf_hal::i2c::I2cDriver;
use esp_idf_hal::modem::Modem;
use esp_idf_hal::spi::SPI3;
use esp_idf_hal::temp_sensor::{TempSensor, TempSensorConfig, TempSensorDriver};
use esp_idf_svc::eventloop::EspSystemEventLoop;
use esp_idf_svc::nvs::EspDefaultNvsPartition;
use esp_idf_svc::wifi::EspWifi;

use crate::drivers::nrf24::Nrf24;

/// Shared handle to the I2C0 bus (OLED + PN532). Leaked to `'static` in `main`
/// because the display is always on for the lifetime of the program.
pub type SharedI2c = &'static RefCell<I2cDriver<'static>>;

/// CC1101 bus + control pins (SPI3). Consumed in Phase 4.
pub struct Cc1101Pins {
    pub sck: AnyIOPin<'static>,
    pub miso: AnyIOPin<'static>,
    pub mosi: AnyIOPin<'static>,
    pub cs: AnyIOPin<'static>,
    pub gdo0: AnyIOPin<'static>,
    pub gdo2: AnyIOPin<'static>,
}

/// Owns the peripherals and bus handles not already consumed by the display and
/// buttons. Passed `&mut` into every app via `AppCtx`.
pub struct Board {
    /// Shared I2C0 bus (OLED is live; PN532 joins in Phase 4).
    pub i2c: SharedI2c,
    /// WiFi/BLE radio modem handle, moved into `EspWifi` on first use.
    pub modem: Option<Modem<'static>>,
    /// The single WiFi driver instance (built lazily by [`Board::wifi`]).
    pub wifi: Option<EspWifi<'static>>,
    /// Temperature sensor peripheral, moved into [`Board::temperature`]'s
    /// driver on first use.
    pub temp_sensor: Option<TempSensor<'static>>,
    /// Temperature sensor driver, installed on first use.
    pub temp: Option<TempSensorDriver<'static>>,
    /// The two NRF24L01+ radios on SPI2, each with its own CSN/CE pin.
    pub nrf1: Nrf24,
    pub nrf2: Nrf24,
    /// SPI3 host for the CC1101 (Phase 4).
    pub spi3: SPI3<'static>,
    pub cc1101: Cc1101Pins,
}

impl Board {
    /// The one WiFi driver, initialised on first call.
    ///
    /// Returns `None` if the modem was already consumed or driver init failed.
    /// Callers reconfigure and start/stop it as their app needs.
    pub fn wifi(&mut self) -> Option<&mut EspWifi<'static>> {
        if self.wifi.is_none() {
            let sys_loop = match EspSystemEventLoop::take() {
                Ok(sys_loop) => sys_loop,
                Err(err) => {
                    log::error!("system event loop: {err}");
                    return None;
                }
            };
            let nvs = match EspDefaultNvsPartition::take() {
                Ok(nvs) => Some(nvs),
                Err(err) => {
                    log::warn!("NVS unavailable for WiFi config: {err}");
                    None
                }
            };

            // Take the modem last: `EspWifi::new` consumes it and there is no
            // way to get it back, so the fallible setup above must not be able
            // to strand it. After a failed `new` the modem is gone and later
            // calls return `None`, but a transient event-loop/NVS error no
            // longer kills WiFi for the rest of the run.
            let modem = self.modem.take()?;

            match EspWifi::new(modem, sys_loop, nvs) {
                Ok(wifi) => self.wifi = Some(wifi),
                Err(err) => {
                    log::error!("WiFi driver init failed: {err}");
                    return None;
                }
            }
        }

        self.wifi.as_mut()
    }

    /// Chip temperature in degrees Celsius, installing the sensor on first use
    /// (parity: Arduino `temperatureRead()`).
    pub fn temperature(&mut self) -> Option<f32> {
        if self.temp.is_none() {
            let sensor = self.temp_sensor.take()?;
            let config = TempSensorConfig::new();
            match TempSensorDriver::new(&config, sensor) {
                Ok(mut driver) => {
                    if let Err(err) = driver.enable() {
                        log::warn!("temperature sensor enable failed: {err}");
                        return None;
                    }
                    self.temp = Some(driver);
                }
                Err(err) => {
                    log::error!("temperature sensor install failed: {err}");
                    return None;
                }
            }
        }

        self.temp.as_ref()?.get_celsius().ok()
    }
}
