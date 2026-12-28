// SPDX-License-Identifier: Apache-2.0
#![no_std]
#![no_main]

#[path = "demo/pattern.rs"]
mod pattern;

#[path = "demo/startup.rs"]
mod startup;

use core::{
    fmt::Write,
    panic::PanicInfo,
    sync::atomic::{AtomicU32, Ordering},
};
use embassy_executor::Spawner;
use embassy_time::{Duration as EmbassyDuration, Timer};
use esp_hal::{
    clock::CpuClock,
    main,
    psram::Psram,
    rtc_cntl::{Rtc, RwdtStage, RwdtStageAction},
    time::{Duration, Instant},
    timer::timg::TimerGroup,
    uart::{Config, Uart},
};
use inkplate5v2::{
    BoardResources, BoardState, FRAME_BYTES, Framebuffer, Inkplate5V2, PgoodInterruptResources,
};

esp_bootloader_esp_idf::esp_app_desc!();

const HEARTBEAT_PERIOD_MS: u64 = 100;
static HEARTBEAT_COUNT: AtomicU32 = AtomicU32::new(0);
static HEARTBEAT_LAST_INTERVAL_US: AtomicU32 = AtomicU32::new(0);
static HEARTBEAT_MAX_LATE_US: AtomicU32 = AtomicU32::new(0);

#[panic_handler]
fn panic(_info: &PanicInfo<'_>) -> ! {
    // Do not manipulate I2C, GPIO or power from a panic. The independent RTC
    // watchdog resets a stalled operation and boot performs containment. A
    // reset is not proof of safe panel power-down.
    loop {
        core::hint::spin_loop();
    }
}

fn heartbeat_stats() -> (u32, u32, u32) {
    (
        HEARTBEAT_COUNT.load(Ordering::Relaxed),
        HEARTBEAT_LAST_INTERVAL_US.load(Ordering::Relaxed),
        HEARTBEAT_MAX_LATE_US.load(Ordering::Relaxed),
    )
}

#[embassy_executor::task]
async fn heartbeat_task() {
    let mut last = embassy_time::Instant::now();
    loop {
        Timer::after(EmbassyDuration::from_millis(HEARTBEAT_PERIOD_MS)).await;
        let now = embassy_time::Instant::now();
        let interval_us = now.saturating_duration_since(last).as_micros();
        let clamped = u32::try_from(interval_us).unwrap_or(u32::MAX);
        let late_us = clamped.saturating_sub(HEARTBEAT_PERIOD_MS as u32 * 1_000);
        HEARTBEAT_LAST_INTERVAL_US.store(clamped, Ordering::Relaxed);
        HEARTBEAT_MAX_LATE_US.fetch_max(late_us, Ordering::Relaxed);
        HEARTBEAT_COUNT.fetch_add(1, Ordering::Relaxed);
        last = now;
    }
}

#[main]
async fn main(spawner: Spawner) -> ! {
    let p = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    // TIMG0 owns the classic ESP32 LACT monotonic timer (HAL Instant). TIMG1
    // timer0 is claimed by esp-rtos for scheduler/time-driver alarms; its
    // watchdog stage 0 and level-4 CPU interrupt 24 stay with the HAL
    // cache-livelock workaround. The independent RTC watchdog is the reset
    // supervisor, fed only at idle command boundaries. Its stage-0 ResetSystem
    // does not deassert external panel power.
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

    // Single-core ProCpu only: esp-rtos supplies the thread-mode executor and
    // the 1 MHz embassy-time driver. Do not use an embassy-executor arch
    // feature or an interrupt-mode executor (FROM_CPU_INTR0/1 are HAL IPC).
    let timg1 = TimerGroup::new(p.TIMG1);
    esp_rtos::start(timg1.timer0);

    let _ = writeln!(
        serial,
        "Inkplate 5 Gen 2 Embassy compatibility demo: no automatic panel refresh"
    );
    let _ = writeln!(
        serial,
        "Runtime: esp-rtos 0.5.0 single-core ProCpu thread-mode executor; TIMG1 timer0 alarm; TIMG0 LACT untouched"
    );
    let _ = writeln!(
        serial,
        "Watchdog: RTC WDT 30 s stage0 ResetSystem; TIMG1 WDT left to HAL cache-livelock workaround"
    );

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
            Timer::after(EmbassyDuration::from_millis(100)).await;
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
                Timer::after(EmbassyDuration::from_millis(100)).await;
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
                Timer::after(EmbassyDuration::from_millis(100)).await;
            }
        }
        let _ = writeln!(
            serial,
            "PSRAM full-capacity probe passed: {capacity} bytes, masks 0x55/0xaa + 4 address-sensitive rounds, APP=false"
        );
    }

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
        pgood_interrupt: Some(PgoodInterruptResources {
            io_mux: p.IO_MUX,
            pin: p.GPIO34,
        }),
    };
    let mut board = Inkplate5V2::new_with_profile(resources, verified);
    let result = board.initialize();
    let _ = writeln!(serial, "Initialize: {result:?}; state={:?}", board.state());
    rtc.rwdt.feed();
    if result.is_err() {
        let _ = writeln!(
            serial,
            "Preflight failed. Do not arm; inspect power and logs."
        );
        loop {
            rtc.rwdt.feed();
            Timer::after(EmbassyDuration::from_millis(100)).await;
        }
    }

    // SAFETY: full capacity checked above. This program exclusively owns PSRAM,
    // installs no allocator and uses only this checked region for the image.
    let region: &'static mut [u8] = unsafe { core::slice::from_raw_parts_mut(ptr, FRAME_BYTES) };
    let mut fb = Framebuffer::new(region).unwrap();

    spawner.spawn(heartbeat_task().unwrap());
    let _ = writeln!(
        serial,
        "Heartbeat task: independent Embassy task, {} ms period, max scheduling latency measured",
        HEARTBEAT_PERIOD_MS
    );
    while serial.read_ready() {
        let mut byte = [0];
        let _ = serial.read(&mut byte);
    }
    #[cfg(feature = "diagnostics")]
    let _ = writeln!(
        serial,
        "Commands: STATUS | STATS | RECOVER | ARM REFRESH NORMAL | ARM REFRESH INVERT | ARM PROFILED NORMAL | ARM PROFILED INVERT | ARM LOGIC NORMAL | ARM LOGIC INVERT | ARM PGOOD FIXTURE"
    );
    #[cfg(not(feature = "diagnostics"))]
    let _ = writeln!(
        serial,
        "Commands: STATUS | STATS | RECOVER | ARM REFRESH NORMAL | ARM REFRESH INVERT"
    );

    let mut line = [0u8; 32];
    let mut len = 0usize;
    let mut overflow = false;
    let mut last_heartbeat_log = embassy_time::Instant::now();
    loop {
        // Only feed at command boundaries, never inside an active refresh.
        rtc.rwdt.feed();
        while serial.read_ready() {
            let mut byte = [0];
            if serial.read(&mut byte) != Ok(1) {
                overflow = true;
                continue;
            }
            match byte[0] {
                b'\r' | b'\n' => {
                    if overflow {
                        let _ = writeln!(serial, "Invalid command");
                    } else if len != 0 {
                        match &line[..len] {
                            b"STATUS" => {
                                let (count, last, max_late) = heartbeat_stats();
                                let _ = writeln!(
                                    serial,
                                    "State: {:?}; heartbeat_count={} last_interval_us={} max_late_us={}",
                                    board.state(),
                                    count,
                                    last,
                                    max_late
                                );
                            }
                            b"STATS" => {
                                let (count, last, max_late) = heartbeat_stats();
                                let _ = writeln!(
                                    serial,
                                    "HEARTBEAT count={} last_interval_us={} max_late_us={}",
                                    count, last, max_late
                                );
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
                                let inverted = &line[..len] == b"ARM REFRESH INVERT";
                                pattern::draw(&mut fb, inverted);
                                // Let the heartbeat task observe the draw work and
                                // start a fresh 100 ms period before timing refresh.
                                Timer::after(EmbassyDuration::from_millis(120)).await;
                                let (before_count, _, before_max_late) = heartbeat_stats();
                                let start = Instant::now();
                                let result = board.display().refresh(fb.as_frame());
                                let elapsed_us = start.elapsed().as_micros();
                                rtc.rwdt.feed();
                                // Yield so the independent heartbeat task records
                                // the synchronous scan blocking interval.
                                Timer::after(EmbassyDuration::from_millis(50)).await;
                                let (after_count, last_interval, max_late) = heartbeat_stats();
                                let _ = writeln!(
                                    serial,
                                    "Refresh: {result:?}; {elapsed_us} us; state={:?}",
                                    board.state()
                                );
                                let _ = writeln!(
                                    serial,
                                    "Heartbeat after refresh: delta={} last_interval_us={} max_late_us={} (previous_max_late={})",
                                    after_count.saturating_sub(before_count),
                                    last_interval,
                                    max_late,
                                    before_max_late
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
                                let inverted = &line[..len] == b"ARM PROFILED INVERT";
                                pattern::draw(&mut fb, inverted);
                                Timer::after(EmbassyDuration::from_millis(120)).await;
                                let before_count = heartbeat_stats().0;
                                let before_max_late = heartbeat_stats().2;
                                let start = Instant::now();
                                let result = board.display().refresh_profiled(fb.as_frame());
                                let elapsed_us = start.elapsed().as_micros();
                                rtc.rwdt.feed();
                                Timer::after(EmbassyDuration::from_millis(50)).await;
                                let (after_count, last_interval, max_late) = heartbeat_stats();
                                match result {
                                    Ok(report) => {
                                        let _ = writeln!(
                                            serial,
                                            "Refresh: Ok(()); {elapsed_us} us; state={:?}",
                                            board.state()
                                        );
                                        let _ = writeln!(serial, "Digital shutdown verified");
                                        let _ = writeln!(
                                            serial,
                                            "Heartbeat after refresh: delta={} last_interval_us={} max_late_us={} (previous_max_late={})",
                                            after_count.saturating_sub(before_count),
                                            last_interval,
                                            max_late,
                                            before_max_late
                                        );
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
                                        let _ = writeln!(
                                            serial,
                                            "Heartbeat after refresh: delta={} last_interval_us={} max_late_us={} (previous_max_late={})",
                                            after_count.saturating_sub(before_count),
                                            last_interval,
                                            max_late,
                                            before_max_late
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
                                let inverted = &line[..len] == b"ARM LOGIC INVERT";
                                pattern::draw(&mut fb, inverted);
                                Timer::after(EmbassyDuration::from_millis(120)).await;
                                let before_count = heartbeat_stats().0;
                                let start = Instant::now();
                                let result = board
                                    .display()
                                    .explicit_logic_check_counted(fb.as_frame(), &mut pad_counters);
                                let elapsed_us = start.elapsed().as_micros();
                                rtc.rwdt.feed();
                                Timer::after(EmbassyDuration::from_millis(50)).await;
                                let (after_count, last_interval, max_late) = heartbeat_stats();
                                let _ = writeln!(
                                    serial,
                                    "Logic check: {result:?}; {elapsed_us} us; state={:?}",
                                    board.state()
                                );
                                let _ = writeln!(
                                    serial,
                                    "Heartbeat after logic check: delta={} last_interval_us={} max_late_us={}",
                                    after_count.saturating_sub(before_count),
                                    last_interval,
                                    max_late
                                );
                                let _ = writeln!(serial, "Pad counts: {:?}", pad_counters.report());
                                pad_counters.disconnect();
                                let _ = writeln!(serial, "Logic check is terminal; reset required");
                                while serial.read_ready() {
                                    let _ = serial.read(&mut byte);
                                }
                            }
                            #[cfg(feature = "diagnostics")]
                            b"ARM PGOOD FIXTURE" if board.state() == BoardState::Idle => {
                                rtc.rwdt.feed();
                                pattern::draw(&mut fb, false);
                                Timer::after(EmbassyDuration::from_millis(120)).await;
                                let before_count = heartbeat_stats().0;
                                let start = Instant::now();
                                let result = board.display().explicit_pgood_fixture(fb.as_frame());
                                let elapsed_us = start.elapsed().as_micros();
                                rtc.rwdt.feed();
                                Timer::after(EmbassyDuration::from_millis(50)).await;
                                let (after_count, last_interval, max_late) = heartbeat_stats();
                                let _ = writeln!(
                                    serial,
                                    "Pgood fixture: {result:?}; {elapsed_us} us; state={:?}",
                                    board.state()
                                );
                                let _ = writeln!(
                                    serial,
                                    "Heartbeat after pgood fixture: delta={} last_interval_us={} max_late_us={}",
                                    after_count.saturating_sub(before_count),
                                    last_interval,
                                    max_late
                                );
                                let _ =
                                    writeln!(serial, "Pgood fixture is terminal; reset required");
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
        if last_heartbeat_log.elapsed().as_millis() >= 1_000 {
            let (count, last, max_late) = heartbeat_stats();
            let _ = writeln!(
                serial,
                "HEARTBEAT count={} last_interval_us={} max_late_us={}",
                count, last, max_late
            );
            last_heartbeat_log = embassy_time::Instant::now();
        }
        Timer::after(EmbassyDuration::from_millis(10)).await;
    }
}
