// SPDX-License-Identifier: Apache-2.0
#![no_std]
#![no_main]

use core::{fmt::Write, panic::PanicInfo};
use esp_hal::{
    clock::CpuClock,
    delay::Delay,
    main,
    rtc_cntl::{Rtc, RwdtStage, RwdtStageAction},
    time::Duration,
    uart::{Config, Uart},
};

esp_bootloader_esp_idf::esp_app_desc!();

#[panic_handler]
fn panic(_info: &PanicInfo<'_>) -> ! {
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
    let mut serial = Uart::new(p.UART0, Config::default().with_baudrate(115_200))
        .unwrap()
        .with_tx(p.GPIO1)
        .with_rx(p.GPIO3);
    let delay = Delay::new();
    let _ = writeln!(
        serial,
        "RWDT_PROBE boot: 30s stage0 ResetSystem; panel untouched/unpowered"
    );
    for second in 1..=35 {
        delay.delay_millis(1_000);
        rtc.rwdt.feed();
        if second % 5 == 0 {
            let _ = writeln!(serial, "RWDT_PROBE fed {second}s without reset");
        }
    }
    let _ = writeln!(
        serial,
        "RWDT_PROBE stop feeding and stall now; panel untouched/unpowered"
    );
    loop {
        core::hint::spin_loop();
    }
}
