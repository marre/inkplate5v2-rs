// SPDX-License-Identifier: Apache-2.0
#![no_std]
#![no_main]

#[path = "demo/pattern.rs"]
mod pattern;

#[path = "demo/startup.rs"]
mod startup;

#[cfg(feature = "hil")]
#[path = "demo/hil.rs"]
mod hil;

use core::{fmt::Write, panic::PanicInfo};
use esp_hal::{
    clock::CpuClock,
    delay::Delay,
    main,
    psram::Psram,
    rtc_cntl::{Rtc, RwdtStage, RwdtStageAction},
    time::Duration,
    uart::{Config, Uart},
};
use inkplate5v2::{
    BoardResources, BoardState, FRAME_BYTES, Framebuffer, Inkplate5V2, PgoodInterruptResources,
};

esp_bootloader_esp_idf::esp_app_desc!();

#[panic_handler]
fn panic(_info: &PanicInfo<'_>) -> ! {
    // Do not manipulate I2C, GPIO or power from a panic. The independent RTC
    // watchdog resets a stalled operation and boot performs containment. A
    // reset is not proof of safe panel power-down.
    loop {
        core::hint::spin_loop();
    }
}

#[main]
fn main() -> ! {
    let p = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    // TIMG0 owns the classic ESP32 LACT monotonic timer. TIMG1 is reserved by
    // the HAL cache-livelock workaround once PSRAM is mapped and the APP core
    // runs, so use the independent RTC watchdog for reset supervision. Its
    // stage-0 ResetSystem does not deassert external panel power.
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
    let _ = writeln!(serial, "Inkplate 5 Gen 2 demo: no automatic panel refresh");
    let _ = writeln!(
        serial,
        "Watchdog: RTC WDT 30 s stage0 ResetSystem; TIMG1 left to HAL cache-livelock workaround"
    );

    #[cfg(feature = "diagnostics")]
    let selection = {
        let _ = writeln!(
            serial,
            "Select supervision before initialize: INIT POLLED | INIT IRQ | INIT SHADOW (default IRQ after 2000 ms)"
        );
        let start = esp_hal::time::Instant::now();
        let mut selected = None;
        let mut boot_line = [0u8; 32];
        let mut boot_len = 0usize;
        let mut boot_overflow = false;
        while selected.is_none() && start.elapsed().as_millis() < 2000 {
            rtc.rwdt.feed();
            if serial.read_ready() {
                let mut byte = [0u8; 1];
                if serial.read(&mut byte) != Ok(1) {
                    boot_overflow = true;
                    continue;
                }
                match byte[0] {
                    b'\r' | b'\n' => {
                        if !boot_overflow && boot_len != 0 {
                            match &boot_line[..boot_len] {
                                b"INIT POLLED" => selected = Some(0u8),
                                b"INIT IRQ" | b"INIT SIMPLE" => selected = Some(1u8),
                                b"INIT SHADOW" => selected = Some(2u8),
                                _ => {
                                    let _ = writeln!(serial, "Invalid boot selection");
                                }
                            }
                        }
                        boot_len = 0;
                        boot_overflow = false;
                    }
                    value if boot_len < boot_line.len() => {
                        boot_line[boot_len] = value;
                        boot_len += 1;
                    }
                    _ => boot_overflow = true,
                }
            } else {
                delay.delay_millis(1);
            }
        }
        let selection = selected.unwrap_or(1);
        let _ = writeln!(
            serial,
            "Supervision selected: {}",
            match selection {
                0 => "POLLED",
                1 => "IRQ",
                _ => "SHADOW",
            }
        );
        selection
    };
    #[cfg(not(feature = "diagnostics"))]
    let selection = 1u8;
    let use_irq = selection != 0;

    // The application owns HAL PSRAM initialization; the BSP supplies the
    // typed startup config and verifies readback before the faster cadence
    // can be enabled. Select once before board initialization.
    let psram_profile = startup::profile();
    let _ = writeln!(
        serial,
        "PSRAM profile: {:?}; HAL request {}",
        psram_profile,
        startup::hal_request(psram_profile)
    );
    let psram = Psram::new(p.PSRAM, psram_profile.config());
    let (ptr, capacity) = psram.raw_parts();
    let _ = writeln!(serial, "PSRAM capacity: {capacity} bytes");
    let _ = writeln!(
        serial,
        "PSRAM mode: Normal (single core only); profile {:?}; HAL request {}",
        psram_profile,
        startup::hal_request(psram_profile)
    );
    const REQUIRED_PSRAM_BYTES: usize = 4 * 1024 * 1024;
    if ptr.is_null() || capacity != REQUIRED_PSRAM_BYTES {
        let _ = writeln!(serial, "ERROR: insufficient PSRAM");
        loop {
            rtc.rwdt.feed();
            delay.delay_millis(100);
        }
    }
    let verified = match psram_profile.verify() {
        Ok(verified) => verified,
        Err(error) => {
            let _ = writeln!(
                serial,
                "ERROR: PSRAM profile verification failed: {error:?}"
            );
            loop {
                rtc.rwdt.feed();
                delay.delay_millis(100);
            }
        }
    };
    let _ = writeln!(
        serial,
        "PSRAM profile verified: {:?} readback compatible; APP=false",
        psram_profile
    );
    {
        // SAFETY: full mapped capacity checked above. This program exclusively
        // owns PSRAM, installs no allocator, and the borrow ends before the
        // framebuffer borrow below.
        let full_region: &'static mut [u8] =
            unsafe { core::slice::from_raw_parts_mut(ptr, capacity) };
        rtc.rwdt.feed();
        let passed = startup::probe_full(full_region);
        rtc.rwdt.feed();
        if !passed {
            let _ = writeln!(serial, "PSRAM full-capacity probe failed");
            loop {
                rtc.rwdt.feed();
                delay.delay_millis(100);
            }
        }
        let _ = writeln!(
            serial,
            "PSRAM full-capacity probe passed: {capacity} bytes, masks 0x55/0xaa + 4 address-sensitive rounds, APP=false"
        );
    }

    let pgood_interrupt = if use_irq {
        Some(PgoodInterruptResources {
            io_mux: p.IO_MUX,
            pin: p.GPIO34,
        })
    } else {
        None
    };
    #[cfg(feature = "diagnostics")]
    let mut pad_counters = inkplate5v2::PadCounters::new(
        p.PCNT0_UNIT0,
        p.PCNT0_UNIT1,
        p.PCNT0_UNIT2,
        p.PCNT0_UNIT3,
        p.PCNT0_UNIT4,
    );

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
        pgood_interrupt,
    };
    let mut board = Inkplate5V2::new_with_profile(resources, verified);
    let result = if selection == 2 {
        #[cfg(feature = "diagnostics")]
        {
            board.initialize_shadow_irq()
        }
        #[cfg(not(feature = "diagnostics"))]
        {
            board.initialize()
        }
    } else {
        board.initialize()
    };
    let _ = writeln!(serial, "Initialize: {result:?}; state={:?}", board.state());
    if result.is_err() {
        let _ = writeln!(
            serial,
            "Preflight failed. Do not arm; inspect power and logs."
        );
        loop {
            rtc.rwdt.feed();
            delay.delay_millis(100);
        }
    }
    rtc.rwdt.feed();

    // SAFETY: full capacity checked above. This program exclusively owns PSRAM,
    // installs no allocator and uses only this checked region for the image.
    let region: &'static mut [u8] = unsafe { core::slice::from_raw_parts_mut(ptr, FRAME_BYTES) };
    let mut fb = Framebuffer::new(region).unwrap();

    while serial.read_ready() {
        let mut byte = [0];
        let _ = serial.read(&mut byte);
    }
    #[cfg(feature = "diagnostics")]
    let _ = writeln!(
        serial,
        "Commands: STATUS | RECOVER | ARM REFRESH NORMAL | ARM REFRESH INVERT | ARM PROFILED NORMAL | ARM PROFILED INVERT | ARM LOGIC NORMAL | ARM LOGIC INVERT | ARM PGOOD FIXTURE"
    );
    #[cfg(not(feature = "diagnostics"))]
    let _ = writeln!(
        serial,
        "Commands: STATUS | RECOVER | ARM REFRESH NORMAL | ARM REFRESH INVERT"
    );

    #[cfg(feature = "hil")]
    let hil_identity = hil::Identity::from_env();
    #[cfg(feature = "hil")]
    let mut hil_session = hil::Session::default();
    #[cfg(feature = "hil")]
    let hil_started = esp_hal::time::Instant::now();
    #[cfg(feature = "hil")]
    if hil_identity.is_some() {
        let _ = writeln!(serial, "HIL/1 AVAILABLE");
    }

    #[cfg(feature = "hil")]
    let mut line = [0u8; 64];
    #[cfg(not(feature = "hil"))]
    let mut line = [0u8; 32];
    let mut len = 0usize;
    let mut overflow = false;
    loop {
        // Only feed at command boundaries, never inside an active refresh.
        rtc.rwdt.feed();
        if !serial.read_ready() {
            delay.delay_millis(10);
            continue;
        }
        let mut byte = [0];
        if serial.read(&mut byte) != Ok(1) {
            overflow = true;
            continue;
        }
        match byte[0] {
            b'\r' | b'\n' => {
                if overflow {
                    #[cfg(feature = "hil")]
                    hil_session.invalidate();
                    let _ = writeln!(serial, "Invalid command");
                } else if len != 0 {
                    let command = &line[..len];
                    #[cfg(feature = "hil")]
                    let hil_operation = if command.starts_with(b"HIL ") {
                        match hil_session.accept(
                            command,
                            hil_identity.is_some() && board.state() == BoardState::Idle,
                            hil_started.elapsed().as_millis(),
                        ) {
                            hil::Outcome::Ready(challenge) => {
                                if let Some(identity) = hil_identity {
                                    let _ = writeln!(
                                        serial,
                                        "HIL/1 READY {} {} {} {} {} Idle",
                                        challenge.case.name(),
                                        challenge.nonce(),
                                        identity.source,
                                        identity.lock,
                                        identity.build
                                    );
                                }
                                len = 0;
                                continue;
                            }
                            hil::Outcome::Run(challenge) => Some(challenge),
                            hil::Outcome::Reject => {
                                let _ = writeln!(serial, "HIL/1 REJECT");
                                len = 0;
                                continue;
                            }
                        }
                    } else {
                        hil_session.invalidate();
                        None
                    };
                    #[cfg(feature = "hil")]
                    let command = hil_operation
                        .as_ref()
                        .map_or(command, |challenge| challenge.case.command());
                    match command {
                        b"STATUS" => {
                            let _ = writeln!(serial, "State: {:?}", board.state());
                        }
                        b"RECOVER" => {
                            let result = board.display().recover();
                            let _ = writeln!(serial, "Recovery: {result:?}");
                            let verified = result
                                .as_ref()
                                .is_some_and(|r| r.digital_shutdown_verified());
                            let _ = writeln!(serial, "Digital shutdown verified: {verified}");
                        }
                        b"ARM REFRESH NORMAL" | b"ARM REFRESH INVERT"
                            if board.state() == BoardState::Idle =>
                        {
                            rtc.rwdt.feed();
                            let inverted = command == b"ARM REFRESH INVERT";
                            pattern::draw(&mut fb, inverted);
                            let start = esp_hal::time::Instant::now();
                            let result = board.display().refresh(fb.as_frame());
                            let elapsed_us = start.elapsed().as_micros();
                            let _ = writeln!(
                                serial,
                                "Refresh: {result:?}; {elapsed_us} us; state={:?}",
                                board.state()
                            );
                            if result.is_ok() {
                                let _ = writeln!(serial, "Digital shutdown verified");
                                let _ = writeln!(
                                    serial,
                                    "Refresh complete; board Idle and ready for another refresh"
                                );
                            } else {
                                let _ = writeln!(serial, "Fault; no automatic retry");
                            }
                            while serial.read_ready() {
                                let _ = serial.read(&mut byte);
                            }
                        }
                        #[cfg(feature = "diagnostics")]
                        b"ARM PROFILED NORMAL" | b"ARM PROFILED INVERT"
                            if board.state() == BoardState::Idle =>
                        {
                            rtc.rwdt.feed();
                            let inverted = command == b"ARM PROFILED INVERT";
                            pattern::draw(&mut fb, inverted);
                            let start = esp_hal::time::Instant::now();
                            let result = board.display().refresh_profiled(fb.as_frame());
                            let elapsed_us = start.elapsed().as_micros();
                            match result {
                                Ok(report) => {
                                    let _ = writeln!(
                                        serial,
                                        "Refresh: Ok(()); {elapsed_us} us; state={:?}",
                                        board.state()
                                    );
                                    let _ = writeln!(serial, "Digital shutdown verified");
                                    let profile = report.profile;
                                    let cycle = report.cycle;
                                    let supervision = report.supervision;
                                    let transactions = report.transactions;
                                    let _ = writeln!(serial, "Supervision: {supervision:?}");
                                    let _ = writeln!(serial, "Transactions: {transactions:?}");
                                    let _ = writeln!(
                                        serial,
                                        "Profile (us): total={} power_up={} scan={} shutdown={} valid={}",
                                        profile.total_us,
                                        profile.power_up_us,
                                        profile.scan_us,
                                        profile.shutdown_us,
                                        profile.valid
                                    );
                                    let _ = writeln!(serial, "Uniform: {:?}", profile.uniform);
                                    let _ = writeln!(serial, "Image: {:?}", profile.image);
                                    let _ = writeln!(
                                        serial,
                                        "Explicit cycle: frames={} blocks={} elapsed_us={} max_refill_us={} max_late_us={} min_margin_us={} max_handoff_us={} uniform_range_us={:?} image_range_us={:?}",
                                        cycle.frames,
                                        cycle.blocks,
                                        cycle.elapsed_us,
                                        cycle.max_refill_us,
                                        cycle.max_late_us,
                                        cycle.min_margin_us,
                                        cycle.max_handoff_us,
                                        cycle.uniform_range_us,
                                        cycle.image_range_us
                                    );
                                    let _ = writeln!(
                                        serial,
                                        "Refresh complete; board Idle and ready for another refresh"
                                    );
                                }
                                Err(error) => {
                                    let _ = writeln!(
                                        serial,
                                        "Refresh: Err({error:?}); {elapsed_us} us; state={:?}",
                                        board.state()
                                    );
                                    let _ = writeln!(serial, "Fault; no automatic retry");
                                }
                            }
                            while serial.read_ready() {
                                let _ = serial.read(&mut byte);
                            }
                        }
                        #[cfg(feature = "diagnostics")]
                        b"ARM LOGIC NORMAL" | b"ARM LOGIC INVERT"
                            if board.state() == BoardState::Idle =>
                        {
                            rtc.rwdt.feed();
                            let inverted = command == b"ARM LOGIC INVERT";
                            #[cfg(feature = "hil")]
                            if let Some(challenge) = hil_operation {
                                let _ = writeln!(
                                    serial,
                                    "HIL/1 BEGIN {} {}",
                                    challenge.case.name(),
                                    challenge.nonce()
                                );
                            }
                            pattern::draw(&mut fb, inverted);
                            let start = esp_hal::time::Instant::now();
                            let result = board
                                .display()
                                .explicit_logic_check_counted(fb.as_frame(), &mut pad_counters);
                            let elapsed_us = start.elapsed().as_micros();
                            let _ = writeln!(
                                serial,
                                "Logic check: {result:?}; {elapsed_us} us; state={:?}",
                                board.state()
                            );
                            let _ = writeln!(serial, "Pad counts: {:?}", pad_counters.report());
                            pad_counters.disconnect();
                            let _ = writeln!(serial, "Logic check is terminal; reset required");
                            #[cfg(feature = "hil")]
                            if let Some(challenge) = hil_operation {
                                let status =
                                    if result.is_ok() && board.state() == BoardState::Faulted {
                                        "OK"
                                    } else {
                                        "ERROR"
                                    };
                                let _ = writeln!(
                                    serial,
                                    "HIL/1 END {} {} {status}",
                                    challenge.case.name(),
                                    challenge.nonce()
                                );
                            }
                            while serial.read_ready() {
                                let _ = serial.read(&mut byte);
                            }
                        }
                        #[cfg(feature = "diagnostics")]
                        b"ARM PGOOD FIXTURE" if board.state() == BoardState::Idle => {
                            rtc.rwdt.feed();
                            #[cfg(feature = "hil")]
                            if let Some(challenge) = hil_operation {
                                let _ = writeln!(
                                    serial,
                                    "HIL/1 BEGIN {} {}",
                                    challenge.case.name(),
                                    challenge.nonce()
                                );
                            }
                            pattern::draw(&mut fb, false);
                            let start = esp_hal::time::Instant::now();
                            let result = board.display().explicit_pgood_fixture(fb.as_frame());
                            let elapsed_us = start.elapsed().as_micros();
                            let _ = writeln!(
                                serial,
                                "Pgood fixture: {result:?}; {elapsed_us} us; state={:?}",
                                board.state()
                            );
                            let _ = writeln!(serial, "Pgood fixture is terminal; reset required");
                            #[cfg(feature = "hil")]
                            if let Some(challenge) = hil_operation {
                                let status =
                                    if result.is_ok() && board.state() == BoardState::Faulted {
                                        "OK"
                                    } else {
                                        "ERROR"
                                    };
                                let _ = writeln!(
                                    serial,
                                    "HIL/1 END {} {} {status}",
                                    challenge.case.name(),
                                    challenge.nonce()
                                );
                            }
                            while serial.read_ready() {
                                let _ = serial.read(&mut byte);
                            }
                        }
                        _ => {
                            let _ = writeln!(serial, "Rejected: unknown command or not Idle");
                        }
                    }
                }
                len = 0;
                overflow = false;
            }
            value if len < line.len() => {
                line[len] = value;
                len += 1;
            }
            _ => overflow = true,
        }
    }
}
