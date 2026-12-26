// SPDX-License-Identifier: Apache-2.0
#![no_std]
#![no_main]

// This binary is deliberately read-only. No panel GPIO, I2C, Wi-Fi,
// PSRAM, APP core, or journal load (which could repair/modify flash).
use core::{fmt::Write, panic::PanicInfo};

use esp_bootloader_esp_idf::partitions::{PARTITION_TABLE_MAX_LEN, read_partition_table};
use esp_hal::{
    flash::{Config as FlashConfig, Flash, MultiCoreStrategy},
    rtc_cntl::{Rtc, RwdtStage, RwdtStageAction},
    time::Duration,
    uart::{Config as UartConfig, Uart},
};
use inkplate_config_storage::{
    Store,
    layout::{Entry, settings_index},
};

esp_bootloader_esp_idf::esp_app_desc!();

#[panic_handler]
fn panic(_: &PanicInfo<'_>) -> ! {
    loop {
        core::hint::spin_loop();
    }
}

#[esp_hal::main]
fn main() -> ! {
    let p = esp_hal::init(esp_hal::Config::default());
    let mut rtc = Rtc::new(p.RTC_TIMER);
    rtc.rwdt
        .set_timeout(RwdtStage::Stage0, Duration::from_secs(30));
    rtc.rwdt
        .set_stage_action(RwdtStage::Stage0, RwdtStageAction::ResetSystem);
    rtc.rwdt.enable();
    rtc.rwdt.feed();
    let mut uart = Uart::new(p.UART0, UartConfig::default().with_baudrate(115_200))
        .unwrap()
        .with_tx(p.GPIO1)
        .with_rx(p.GPIO3);
    let result = (|| {
        if esp_hal::efuse::flash_encryption() {
            return Err("encrypted flash unsupported");
        }
        let mut flash = Flash::new(
            p.FLASH,
            FlashConfig::default().with_multi_core_strategy(MultiCoreStrategy::Error),
        )
        .map_err(|_| "flash init")?;
        let capacity = u32::try_from(flash.capacity()).map_err(|_| "capacity")?;
        let mut table_buffer = [0; PARTITION_TABLE_MAX_LEN];
        let table =
            read_partition_table(&mut flash, &mut table_buffer).map_err(|_| "partition table")?;
        let mut raw = heapless::Vec::<_, 96>::new();
        for entry in table.iter() {
            raw.push(entry).map_err(|_| "too many partitions")?;
        }
        let mut entries = heapless::Vec::<Entry<'_>, 96>::new();
        for entry in &raw {
            entries
                .push(Entry {
                    kind: entry.raw_type(),
                    subtype: entry.raw_subtype(),
                    label: entry.label(),
                    offset: entry.offset(),
                    size: entry.len(),
                    flags: entry.flags(),
                })
                .map_err(|_| "too many partitions")?;
        }
        let index = settings_index(&entries, capacity).map_err(|_| "layout rejected")?;
        let entry = raw[index];
        let region = entry.as_flash_region(&mut flash).map_err(|_| "region")?;
        let _store = Store::new(region).map_err(|_| "NOR geometry")?;
        // Never call load/save/reset here: load can auto-repair.
        let _ = writeln!(
            uart,
            "CONFIG PROBE OK capacity={} offset={:#x} size={} (no journal access)",
            capacity,
            entry.offset(),
            entry.len()
        );
        Ok(())
    })();
    if let Err(message) = result {
        let _ = writeln!(uart, "CONFIG PROBE REFUSED: {message}");
    }
    loop {
        rtc.rwdt.feed();
        core::hint::spin_loop();
    }
}
