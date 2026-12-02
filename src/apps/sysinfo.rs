//! System Info (parity: `src-arduino/utils/sysinfo.cpp`).
//!
//! Five framed boxes - RAM, Flash, temperature, cores/revision, PSRAM free -
//! refreshed every 100 ms with BACK to exit.

use core::ptr;

use esp_idf_hal::delay::FreeRtos;
use esp_idf_svc::sys::{
    esp_chip_info, esp_chip_info_t, esp_flash_get_size, esp_image_get_metadata,
    esp_image_metadata_t, esp_ota_get_running_partition, esp_partition_pos_t,
    heap_caps_get_free_size, heap_caps_get_total_size, MALLOC_CAP_DEFAULT, MALLOC_CAP_SPIRAM,
    ESP_OK,
};

use crate::apps::{App, AppCtx, AppResult};
use crate::drivers::buttons::debounce;
use crate::drivers::display::Display;

pub struct SysInfo;

impl App for SysInfo {
    fn run(&mut self, ctx: &mut AppCtx) -> AppResult {
        let chip = chip_info();
        let flash_total = flash_total_bytes() as usize;
        let image_len = image_len_bytes() as usize;

        loop {
            let free_heap = unsafe { heap_caps_get_free_size(MALLOC_CAP_DEFAULT) };
            let total_heap = unsafe { heap_caps_get_total_size(MALLOC_CAP_DEFAULT) };
            let ram_usage = percent_used(total_heap.saturating_sub(free_heap), total_heap);
            let flash_usage = percent_used(image_len, flash_total);
            // Arduino `temperatureRead()` returns a float assigned to uint8_t.
            let temperature = ctx.board.temperature().unwrap_or(0.0) as u8;
            let psram_free = unsafe { heap_caps_get_free_size(MALLOC_CAP_SPIRAM) } / 1024;

            draw(
                ctx.display,
                ram_usage,
                flash_usage,
                temperature,
                chip.cores,
                chip.revision,
                psram_free,
            );

            if ctx.buttons.back() {
                FreeRtos::delay_ms(200);
                debounce();
                return AppResult::Back;
            }

            FreeRtos::delay_ms(100);
        }
    }
}

fn draw(
    d: &mut Display,
    ram_usage: u32,
    flash_usage: u32,
    temperature: u8,
    cores: u8,
    revision: u16,
    psram_kb: usize,
) {
    d.clear();

    d.frame(0, 0, 128, 12);
    d.text(4, 9, &format!("RAM: {ram_usage}% used"));

    d.frame(0, 12, 128, 12);
    d.text(4, 21, &format!("Flash: {flash_usage}% used"));

    d.frame(0, 24, 128, 12);
    d.text(4, 33, &format!("Temp: {temperature} C"));

    d.frame(0, 36, 128, 12);
    d.text(4, 45, &format!("Cores: {cores} Rev: {revision}"));

    d.frame(0, 48, 128, 12);
    d.text(4, 57, &format!("PSRAM: {psram_kb} KB"));

    d.flush();
}

fn chip_info() -> esp_chip_info_t {
    let mut info = esp_chip_info_t::default();
    unsafe { esp_chip_info(&mut info) };
    info
}

/// Total SPI flash size in bytes (Arduino `ESP.getFlashChipSize()`).
fn flash_total_bytes() -> u32 {
    let mut size = 0u32;
    let err = unsafe { esp_flash_get_size(ptr::null_mut(), &mut size) };
    if err == ESP_OK {
        size
    } else {
        log::warn!("esp_flash_get_size failed: {err}");
        0
    }
}

/// Size of the running app image in bytes (Arduino `ESP.getSketchSize()`).
fn image_len_bytes() -> u32 {
    let part = unsafe { esp_ota_get_running_partition() };
    if part.is_null() {
        return 0;
    }

    let (address, size) = unsafe { ((*part).address, (*part).size) };
    let pos = esp_partition_pos_t {
        offset: address,
        size,
    };

    let mut metadata = esp_image_metadata_t::default();
    let err = unsafe { esp_image_get_metadata(&pos, &mut metadata) };
    if err == ESP_OK {
        metadata.image_len
    } else {
        log::warn!("esp_image_get_metadata failed: {err}");
        0
    }
}

/// `used * 100 / total`, clamped to 0..=100 and safe for `total == 0`.
fn percent_used(used: usize, total: usize) -> u32 {
    if total == 0 {
        return 0;
    }
    ((used as u64 * 100 / total as u64).min(100)) as u32
}
