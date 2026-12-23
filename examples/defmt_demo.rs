// SPDX-License-Identifier: Apache-2.0
#![no_std]
#![no_main]

// Isolated single-core, panel-off logging experiment. No refresh commands,
// no bias request, no APP startup and no logging during BSP containment.

use core::panic::PanicInfo;
use esp_hal::{
    clock::CpuClock,
    delay::Delay,
    main,
    psram::{Psram, PsramConfig, PsramVaddrMode},
    rtc_cntl::{Rtc, RwdtStage, RwdtStageAction},
    time::Duration,
};
use inkplate5v2::{
    BoardResources, BufferError, DisplayStatus, Inkplate5V2, PgoodInterruptResources,
    RefreshSummary,
};

esp_bootloader_esp_idf::esp_app_desc!();

#[panic_handler]
fn panic(_info: &PanicInfo<'_>) -> ! {
    // Never log, retry or touch panel power from the panic handler.
    loop {
        core::hint::spin_loop();
    }
}

#[main]
fn main() -> ! {
    let p = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let mut rtc = Rtc::new(p.RTC_TIMER);
    rtc.rwdt
        .set_timeout(RwdtStage::Stage0, Duration::from_secs(30));
    rtc.rwdt
        .set_stage_action(RwdtStage::Stage0, RwdtStageAction::ResetSystem);
    rtc.rwdt.enable();
    rtc.rwdt.feed();

    let resources = BoardResources {
        i2c: p.I2C0,
        sda: p.GPIO21,
        scl: p.GPIO22,
        i2s: p.I2S1,
        dma_channel: p.DMA_I2S1,
        cl: p.GPIO0,
        le: p.GPIO2,
        ckv: p.GPIO32,
        sph: p.GPIO33,
        d0: p.GPIO4,
        d1: p.GPIO5,
        d2: p.GPIO18,
        d3: p.GPIO19,
        d4: p.GPIO23,
        d5: p.GPIO25,
        d6: p.GPIO26,
        d7: p.GPIO27,
        pgood_interrupt: Some(PgoodInterruptResources {
            io_mux: p.IO_MUX,
            pin: p.GPIO34,
        }),
    };
    let mut board = Inkplate5V2::new(resources);
    let result = board.initialize();
    if result.is_err() {
        // Keep the board owned and do not install the logger after a failed
        // preflight. No automatic retry; reset is not proof of shutdown.
        loop {
            rtc.rwdt.feed();
            Delay::new().delay_millis(100);
        }
    }

    // Sole application UART0 transmitter; no competing text/command driver.
    // Early HAL messages before this point are discarded by esp-log.
    esp_log::init_uart!(p);
    defmt::info!(
        "Panel-off logging smoke; initialize={}; state={}",
        result,
        board.state()
    );
    defmt::info!(
        "Synthetic formatting samples: {}; {}; {}",
        BufferError { actual: 0 },
        DisplayStatus::Idle,
        RefreshSummary::default()
    );

    let psram = Psram::new(
        p.PSRAM,
        PsramConfig {
            psram_vaddr_mode: PsramVaddrMode::Normal,
            ..Default::default()
        },
    );
    let (_, capacity) = psram.raw_parts();
    defmt::info!(
        "PSRAM capacity: {=usize} bytes; no scan requested",
        capacity
    );

    // Stay idle; do not enable bias or scan even if serial input is received.
    loop {
        rtc.rwdt.feed();
        Delay::new().delay_millis(100);
    }
}
