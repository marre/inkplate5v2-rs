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
use embedded_hal::delay::DelayNs;
use esp_hal::{
    clock::CpuClock,
    delay::Delay,
    main,
    psram::Psram,
    rtc_cntl::{Rtc, RwdtStage, RwdtStageAction},
    time::Duration,
    timer::timg::TimerGroup,
    uart::{Config, Uart},
};
use inkplate5v2::{
    BoardResources, DisplayClient, DisplayShared, DisplayStatus, DisplayWait, DisplayWorker,
    FRAME_BYTES, Framebuffer, Inkplate5V2, OperationOutcome, PgoodInterruptResources, SystemClock,
    WaitPhase, WaitRequest,
};

esp_bootloader_esp_idf::esp_app_desc!();

const HEARTBEAT_PERIOD_MS: u64 = 100;
const WAIT_PHASE_COUNT: usize = 8;
const WAIT_NAMES: [&str; WAIT_PHASE_COUNT] = [
    "ContainmentPanelGap",
    "ContainmentVcomGap",
    "RampPoll",
    "RampSettle",
    "BiasVerify",
    "DischargePoll",
    "DischargeSettle",
    "SleepGuard",
];

static DISPLAY_SHARED: DisplayShared = DisplayShared::new();
static HEARTBEAT_COUNT: AtomicU32 = AtomicU32::new(0);
static HEARTBEAT_LAST_INTERVAL_US: AtomicU32 = AtomicU32::new(0);
static HEARTBEAT_MAX_LATE_US: AtomicU32 = AtomicU32::new(0);
static WAIT_COUNTS: [AtomicU32; WAIT_PHASE_COUNT] = [const { AtomicU32::new(0) }; WAIT_PHASE_COUNT];
static WAIT_TOTAL_MS: [AtomicU32; WAIT_PHASE_COUNT] =
    [const { AtomicU32::new(0) }; WAIT_PHASE_COUNT];
static WAIT_MAX_LATE_US: [AtomicU32; WAIT_PHASE_COUNT] =
    [const { AtomicU32::new(0) }; WAIT_PHASE_COUNT];

#[panic_handler]
fn panic(_info: &PanicInfo<'_>) -> ! {
    loop {
        core::hint::spin_loop();
    }
}

fn phase_index(phase: WaitPhase) -> usize {
    match phase {
        WaitPhase::ContainmentPanelGap => 0,
        WaitPhase::ContainmentVcomGap => 1,
        WaitPhase::RampPoll => 2,
        WaitPhase::RampSettle => 3,
        WaitPhase::BiasVerify => 4,
        WaitPhase::DischargePoll => 5,
        WaitPhase::DischargeSettle => 6,
        WaitPhase::SleepGuard => 7,
    }
}

struct EmbassyWait {
    delay: Delay,
}

impl DelayNs for EmbassyWait {
    fn delay_ns(&mut self, ns: u32) {
        self.delay.delay_nanos(ns);
    }
}

impl DisplayWait for EmbassyWait {
    async fn wait(&mut self, request: WaitRequest) {
        let index = phase_index(request.phase);
        let requested_us = u64::from(request.milliseconds) * 1_000;
        let start = embassy_time::Instant::now();
        Timer::after(EmbassyDuration::from_millis(u64::from(
            request.milliseconds,
        )))
        .await;
        let elapsed_us = start.elapsed().as_micros();
        let late_us = u32::try_from(elapsed_us.saturating_sub(requested_us)).unwrap_or(u32::MAX);
        WAIT_COUNTS[index].fetch_add(1, Ordering::Relaxed);
        WAIT_TOTAL_MS[index].fetch_add(request.milliseconds, Ordering::Relaxed);
        WAIT_MAX_LATE_US[index].fetch_max(late_us, Ordering::Relaxed);
    }
}

#[embassy_executor::task]
async fn display_worker(mut worker: DisplayWorker<'static, 'static>) {
    let mut wait = EmbassyWait {
        delay: Delay::new(),
    };
    let clock = SystemClock;
    worker.run(&mut wait, &clock).await;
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

fn heartbeat_stats() -> (u32, u32, u32) {
    (
        HEARTBEAT_COUNT.load(Ordering::Relaxed),
        HEARTBEAT_LAST_INTERVAL_US.load(Ordering::Relaxed),
        HEARTBEAT_MAX_LATE_US.load(Ordering::Relaxed),
    )
}

fn wait_snapshot() -> ([u32; WAIT_PHASE_COUNT], [u32; WAIT_PHASE_COUNT]) {
    let mut counts = [0u32; WAIT_PHASE_COUNT];
    let mut total = [0u32; WAIT_PHASE_COUNT];
    for (index, count) in counts.iter_mut().enumerate() {
        *count = WAIT_COUNTS[index].load(Ordering::Relaxed);
        total[index] = WAIT_TOTAL_MS[index].load(Ordering::Relaxed);
    }
    (counts, total)
}

fn print_waits(serial: &mut Uart<'_, esp_hal::Blocking>) {
    for index in 0..WAIT_PHASE_COUNT {
        let count = WAIT_COUNTS[index].load(Ordering::Relaxed);
        if count != 0 {
            let _ = writeln!(
                serial,
                "WAIT {} count={} requested_ms={} max_late_us={}",
                WAIT_NAMES[index],
                count,
                WAIT_TOTAL_MS[index].load(Ordering::Relaxed),
                WAIT_MAX_LATE_US[index].load(Ordering::Relaxed)
            );
        }
    }
}

#[main]
async fn main(spawner: Spawner) {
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

    let timg1 = TimerGroup::new(p.TIMG1);
    esp_rtos::start(timg1.timer0);

    let _ = writeln!(
        serial,
        "Inkplate 5 Gen 2 Embassy async display demo: no automatic panel refresh"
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
    let framebuffer = Framebuffer::new(region).unwrap();

    let worker = match DisplayWorker::new(board, &DISPLAY_SHARED) {
        Ok(worker) => worker,
        Err(error) => {
            let state = error.state();
            let _board = error.into_board();
            let _ = writeln!(
                serial,
                "Worker init failed: {state:?}; board ownership retained for explicit recovery"
            );
            loop {
                rtc.rwdt.feed();
                Timer::after(EmbassyDuration::from_millis(100)).await;
            }
        }
    };
    spawner.spawn(display_worker(worker).unwrap());
    spawner.spawn(heartbeat_task().unwrap());
    let client = DisplayClient::new(&DISPLAY_SHARED);
    let mut frame = Some(framebuffer);

    while serial.read_ready() {
        let mut byte = [0];
        let _ = serial.read(&mut byte);
    }
    let _ = writeln!(
        serial,
        "Commands: STATUS | STATS | RECOVER | ARM REFRESH NORMAL | ARM REFRESH INVERT"
    );

    let mut line = [0u8; 32];
    let mut len = 0usize;
    let mut overflow = false;
    let mut last_heartbeat_log = embassy_time::Instant::now();
    loop {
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
                                    "Status: {:?}; heartbeat_count={} last_interval_us={} max_late_us={}",
                                    client.status(),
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
                                print_waits(&mut serial);
                            }
                            b"RECOVER" => {
                                match client.submit_recover() {
                                    Ok(id) => {
                                        rtc.rwdt.feed();
                                        let start = embassy_time::Instant::now();
                                        let completion = client.wait_completion(id).await;
                                        let elapsed_us = start.elapsed().as_micros();
                                        rtc.rwdt.feed();
                                        match completion {
                                            Ok(completion) => {
                                                let report = completion.diagnostic_report();
                                                let (_, outcome, _) = completion.into_parts();
                                                let _ = writeln!(
                                                    serial,
                                                    "Recovery: {outcome:?}; {elapsed_us} us; status={:?}",
                                                    client.status()
                                                );
                                                if let Some(report) = report {
                                                    let _ = writeln!(
                                                        serial,
                                                        "Recovery report: {report}; truncated={}",
                                                        report.is_truncated()
                                                    );
                                                }
                                                if let OperationOutcome::Recovered {
                                                    containment_verified,
                                                } = outcome
                                                {
                                                    let _ = writeln!(
                                                        serial,
                                                        "Digital shutdown verified: {containment_verified}"
                                                    );
                                                }
                                            }
                                            Err(error) => {
                                                let _ = writeln!(
                                                    serial,
                                                    "Recovery wait error: {error:?}"
                                                );
                                            }
                                        }
                                    }
                                    Err(error) => {
                                        let _ = writeln!(serial, "Recovery rejected: {error:?}");
                                    }
                                }
                                while serial.read_ready() {
                                    let _ = serial.read(&mut byte);
                                }
                            }
                            b"ARM REFRESH NORMAL" | b"ARM REFRESH INVERT"
                                if matches!(client.status(), DisplayStatus::Idle) =>
                            {
                                rtc.rwdt.feed();
                                let inverted = &line[..len] == b"ARM REFRESH INVERT";
                                if let Some(buffer) = frame.as_mut() {
                                    pattern::draw(buffer, inverted);
                                }
                                let _ = Timer::after(EmbassyDuration::from_millis(120)).await;
                                let Some(buffer) = frame.take() else {
                                    let _ = writeln!(serial, "ERROR: framebuffer not returned");
                                    continue;
                                };
                                let (before_hb, _, before_max_late) = heartbeat_stats();
                                let (before_counts, before_total) = wait_snapshot();
                                let before_wait_ms: u32 = before_total.iter().sum();
                                rtc.rwdt.feed();
                                let start = embassy_time::Instant::now();
                                match client.submit_refresh(buffer) {
                                    Ok(id) => {
                                        let completion = client.wait_completion(id).await;
                                        let elapsed_us = start.elapsed().as_micros();
                                        rtc.rwdt.feed();
                                        match completion {
                                            Ok(completion) => {
                                                let summary = completion.summary();
                                                let report = completion.diagnostic_report();
                                                let (_, outcome, returned) =
                                                    completion.into_parts();
                                                frame = returned;
                                                let (after_counts, after_total) = wait_snapshot();
                                                let (after_hb, last_interval, max_late) =
                                                    heartbeat_stats();
                                                let _ = writeln!(
                                                    serial,
                                                    "Refresh: {outcome:?}; {elapsed_us} us; status={:?}",
                                                    client.status()
                                                );
                                                let _ = writeln!(
                                                    serial,
                                                    "Heartbeat during refresh: delta={} last_interval_us={} max_late_us={} (previous_max_late={})",
                                                    after_hb.saturating_sub(before_hb),
                                                    last_interval,
                                                    max_late,
                                                    before_max_late
                                                );
                                                let after_wait_ms: u32 = after_total.iter().sum();
                                                let _ = writeln!(
                                                    serial,
                                                    "CPU wait available: {} ms",
                                                    after_wait_ms.saturating_sub(before_wait_ms)
                                                );
                                                for index in 0..WAIT_PHASE_COUNT {
                                                    let count = after_counts[index]
                                                        .saturating_sub(before_counts[index]);
                                                    if count != 0 {
                                                        let ms = after_total[index]
                                                            .saturating_sub(before_total[index]);
                                                        let _ = writeln!(
                                                            serial,
                                                            "WAIT {} count={} requested_ms={} max_late_us={}",
                                                            WAIT_NAMES[index],
                                                            count,
                                                            ms,
                                                            WAIT_MAX_LATE_US[index]
                                                                .load(Ordering::Relaxed)
                                                        );
                                                    }
                                                }
                                                match outcome {
                                                    OperationOutcome::Ready => {
                                                        let _ = writeln!(
                                                            serial,
                                                            "Digital shutdown verified"
                                                        );
                                                        if let Some(summary) = summary {
                                                            let _ = writeln!(
                                                                serial,
                                                                "SUMMARY total_us={} power_up_us={} scan_us={} shutdown_us={} cycle_elapsed_us={} frames={} blocks={} max_refill_us={} max_late_us={} min_margin_us={} max_handoff_us={} tx_total={} tx_power_up={} tx_arm={} arm_us={} tx_setup={} tx_spv={} tx_rows={} tx_settle={} tx_rail_after={} tx_disarm={} disarm_us={} tx_shutdown={}",
                                                                summary.total_us,
                                                                summary.power_up_us,
                                                                summary.scan_us,
                                                                summary.shutdown_us,
                                                                summary.cycle_elapsed_us,
                                                                summary.frames,
                                                                summary.blocks,
                                                                summary.max_refill_us,
                                                                summary.max_late_us,
                                                                summary.min_margin_us,
                                                                summary.max_handoff_us,
                                                                summary.transactions_total,
                                                                summary.transactions_power_up,
                                                                summary.transactions_arm,
                                                                summary.transactions_arm_us,
                                                                summary.transactions_setup,
                                                                summary.transactions_spv,
                                                                summary.transactions_rows,
                                                                summary.transactions_settle,
                                                                summary.transactions_rail_after,
                                                                summary.transactions_disarm,
                                                                summary.transactions_disarm_us,
                                                                summary.transactions_shutdown
                                                            );
                                                        }
                                                        let _ = writeln!(
                                                            serial,
                                                            "Refresh complete; board Idle and ready for another refresh"
                                                        );
                                                    }
                                                    OperationOutcome::Fault {
                                                        containment_verified,
                                                    } => {
                                                        if let Some(report) = report {
                                                            let _ = writeln!(
                                                                serial,
                                                                "Failure report: {report}; truncated={}",
                                                                report.is_truncated()
                                                            );
                                                        }
                                                        let _ = writeln!(
                                                            serial,
                                                            "Fault; containment_verified={containment_verified}; no automatic retry"
                                                        );
                                                    }
                                                    other => {
                                                        let _ = writeln!(
                                                            serial,
                                                            "Unexpected outcome: {other:?}"
                                                        );
                                                    }
                                                }
                                            }
                                            Err(error) => {
                                                let _ = writeln!(
                                                    serial,
                                                    "Refresh wait error: {error:?}"
                                                );
                                            }
                                        }
                                    }
                                    Err(error) => {
                                        let reason = error.reason();
                                        frame = Some(error.into_frame());
                                        let _ = writeln!(serial, "Refresh rejected: {reason:?}");
                                    }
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
