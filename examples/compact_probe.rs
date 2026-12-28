// SPDX-License-Identifier: Apache-2.0
#![no_std]
#![no_main]

#[path = "demo/pattern.rs"]
mod pattern;

use core::{fmt::Write, panic::PanicInfo};
use esp_hal::{
    clock::CpuClock,
    delay::Delay,
    main,
    psram::{Psram, PsramConfig, PsramVaddrMode},
    rtc_cntl::{Rtc, RwdtStage, RwdtStageAction},
    time::{Duration, Instant},
    uart::{Config, Uart},
};
use inkplate5v2::{
    BoardResources, BoardState, CompactBenchStat, FRAME_BYTES, Framebuffer, Inkplate5V2,
    NativeClock, NativeLogicStage, NativePadCounters, NativeRowCaseReport, NativeTimingStat,
    PgoodInterruptResources, ReducedFillerTarget, producer_benchmark, psram_attribution_benchmark,
};

esp_bootloader_esp_idf::esp_app_desc!();

#[panic_handler]
fn panic(_info: &PanicInfo<'_>) -> ! {
    loop {
        core::hint::spin_loop();
    }
}

fn probe(bytes: &mut [u8], mask: u8) -> bool {
    bytes.fill(mask);
    core::hint::black_box(&*bytes);
    bytes.iter().all(|&byte| byte == mask)
}

fn write_stat(serial: &mut impl Write, name: &str, stat: &NativeTimingStat) -> core::fmt::Result {
    write!(
        serial,
        " {name}={}/{}/{}/{}/{}",
        stat.samples,
        stat.minimum_cycles(),
        stat.mean_cycles(),
        stat.max_cycles,
        stat.sum_cycles
    )
}

fn write_case(serial: &mut impl Write, report: &NativeRowCaseReport) {
    let _ = write!(
        serial,
        "Bench Native16 mode={:?} phases={} rows={} elapsed_cycles={} elapsed_us={} validated={} cpu_hz={} row_bytes={} slot_storage={} budget_us={} max_producer_us={} missed={} row_samples={} p50_cycles={} p95_cycles={} p99_cycles={} clkm_conf={:#x} sample_rate_conf={:#x} fifo_conf={:#x} conf1={:#x}",
        report.mode,
        report.phases,
        report.rows,
        report.elapsed_cycles,
        report.elapsed_us,
        report.validated,
        report.cpu_hz,
        report.row_bytes,
        report.slot_storage_bytes,
        report.producer_budget_us,
        report.max_producer_us,
        report.missed_deadlines,
        report.row_period_samples,
        report.row_period_p50_cycles,
        report.row_period_p95_cycles,
        report.row_period_p99_cycles,
        report.clkm_conf,
        report.sample_rate_conf,
        report.fifo_conf,
        report.conf1
    );
    let _ = write!(serial, " stats(samples/min/mean/max/sum)");
    let _ = write_stat(serial, "precheck", &report.precheck);
    let _ = write_stat(serial, "reset", &report.reset);
    let _ = write_stat(serial, "descriptor", &report.descriptor);
    let _ = write_stat(serial, "start", &report.start);
    let _ = write_stat(serial, "eof", &report.eof_wait);
    let _ = write_stat(serial, "drain", &report.drain_wait);
    let _ = write_stat(serial, "eof_idle", &report.eof_to_idle);
    let _ = write_stat(serial, "stop", &report.stop);
    let _ = write_stat(serial, "latch", &report.latch);
    let _ = write_stat(serial, "producer", &report.producer);
    let _ = write_stat(serial, "handoff", &report.handoff);
    let _ = write_stat(serial, "period", &report.row_period);
    let _ = write_stat(serial, "lut_setup", &report.lut_setup);
    let _ = writeln!(serial);
}

fn parse_filler_command(command: &[u8]) -> Option<(ReducedFillerTarget, bool)> {
    let rest = command.strip_prefix(b"ARM FILLER ")?;
    let (inverted, target) = if let Some(rest) = rest.strip_prefix(b"INVERT ") {
        (true, rest)
    } else if let Some(rest) = rest.strip_prefix(b"NORMAL ") {
        (false, rest)
    } else {
        (false, rest)
    };
    let target = match target {
        b"79" => ReducedFillerTarget::Baseline,
        b"77" => ReducedFillerTarget::Row77,
        b"75" => ReducedFillerTarget::Row75,
        b"72" => ReducedFillerTarget::Row72,
        b"68" => ReducedFillerTarget::Row68,
        b"65" => ReducedFillerTarget::Row65,
        b"62" => ReducedFillerTarget::Row62,
        b"60" => ReducedFillerTarget::Row60,
        b"58" => ReducedFillerTarget::Row58,
        b"55" => ReducedFillerTarget::Row55,
        b"52" => ReducedFillerTarget::Row52,
        b"50" => ReducedFillerTarget::Row50,
        _ => return None,
    };
    Some((target, inverted))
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
    let cpu_hz = esp_hal::clock::cpu_clock().as_hz();
    let _ = writeln!(serial, "Inkplate 5 Gen 2 compact native16 producer probe");
    let _ = writeln!(
        serial,
        "CPU clock: {cpu_hz} Hz; single core; Wi-Fi off; RTC WDT 30 s stage0 ResetSystem"
    );
    let _ = writeln!(serial, "No automatic panel power or scan");
    let _ = writeln!(
        serial,
        "Select clock before initialize: CLK 16 | CLK 13 | CLK 8 | CLK EXP (default 16 after 2000 ms)"
    );
    let native_clock = {
        let start = Instant::now();
        let mut selected: Option<Option<NativeClock>> = None;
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
                            selected = match &boot_line[..boot_len] {
                                b"CLK 16" => Some(Some(NativeClock::Mhz16)),
                                b"CLK 13" => Some(Some(NativeClock::Mhz13_33)),
                                b"CLK 8" => Some(Some(NativeClock::Mhz8)),
                                b"CLK EXP" => Some(None),
                                _ => {
                                    let _ = writeln!(serial, "Invalid boot selection");
                                    None
                                }
                            };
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
        let clock = selected.unwrap_or(Some(NativeClock::Mhz16));
        if let Some(clock) = clock {
            let _ = writeln!(serial, "Native CL selected: {clock:?}");
        } else {
            let _ = writeln!(serial, "Explicit 32 MHz clock selected");
        }
        clock
    };

    let mut pad_counters = NativePadCounters::new(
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
    let mut board = Inkplate5V2::new(resources);
    let result = match native_clock {
        Some(clock) => board.initialize_native_clock(clock),
        None => board.initialize(),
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

    #[cfg(feature = "compact-psram80")]
    let psram_config = PsramConfig {
        cache_speed: esp_hal::psram::PsramCacheSpeed::PsramCacheF80mS80m,
        psram_vaddr_mode: PsramVaddrMode::Normal,
        ..Default::default()
    };
    #[cfg(not(feature = "compact-psram80"))]
    let psram_config = PsramConfig {
        psram_vaddr_mode: PsramVaddrMode::Normal,
        ..Default::default()
    };
    let psram = Psram::new(p.PSRAM, psram_config);
    let (ptr, capacity) = psram.raw_parts();
    let profile = if cfg!(feature = "compact-psram80") {
        "F80mS80m"
    } else {
        "F80mS40m"
    };
    let _ = writeln!(
        serial,
        "PSRAM profile request: {profile}; Normal; size AutoDetect; full 4 MiB mapping required"
    );
    let spi0 = esp_hal::peripherals::SPI0::regs();
    let dport = esp_hal::peripherals::DPORT::regs();
    let date = spi0.date().read().bits();
    let clock = spi0.clock().read().bits();
    let cache_sctrl = spi0.cache_sctrl().read().bits();
    let pro_cache = dport.pro_cache_ctrl().read().bits();
    let app_cache = dport.app_cache_ctrl().read().bits();
    let _ = writeln!(
        serial,
        "PSRAM config readback: SPI0.date={date:#x} SPI0.clock={clock:#x} SPI0.cache_sctrl={cache_sctrl:#x} DPORT.pro_cache={pro_cache:#x} DPORT.app_cache={app_cache:#x}"
    );
    let _ = writeln!(serial, "PSRAM capacity detected: {capacity} bytes");
    const REQUIRED_PSRAM: usize = 4 * 1024 * 1024;
    if ptr.is_null() || capacity != REQUIRED_PSRAM {
        let _ = writeln!(
            serial,
            "ERROR: expected full 4 MiB PSRAM, detected {capacity} bytes; stop"
        );
        loop {
            rtc.rwdt.feed();
            delay.delay_millis(100);
        }
    }
    {
        // SAFETY: checked full 4 MiB capacity; this program exclusively owns
        // PSRAM, installs no allocator, and the borrow ends before the image
        // framebuffer borrow below.
        let full_region: &'static mut [u8] =
            unsafe { core::slice::from_raw_parts_mut(ptr, capacity) };
        for mask in [0x55, 0xaa] {
            rtc.rwdt.feed();
            if !probe(full_region, mask) {
                let _ = writeln!(serial, "PSRAM full-capacity probe failed: mask {mask}");
                loop {
                    rtc.rwdt.feed();
                    delay.delay_millis(100);
                }
            }
            rtc.rwdt.feed();
            let _ = writeln!(
                serial,
                "PSRAM full-capacity probe passed: {capacity} bytes, mask {mask}, APP=false"
            );
        }
    }
    // SAFETY: full capacity checked above. This program exclusively owns PSRAM,
    // installs no allocator and uses only this checked region for the image.
    let region: &'static mut [u8] = unsafe { core::slice::from_raw_parts_mut(ptr, FRAME_BYTES) };
    let mut fb = Framebuffer::new(region).unwrap();
    pattern::draw(&mut fb, false);
    let _ = writeln!(serial, "Chart drawn (normal); board Idle; no panel power");

    while serial.read_ready() {
        let mut byte = [0];
        let _ = serial.read(&mut byte);
    }
    let _ = writeln!(
        serial,
        "Commands: STATUS | BENCH COMPACT | BENCH NATIVE16 | BENCH PSRAM 0|1|2 | ARM NATIVE16 LOGIC NORMAL|INVERT 1|2|32|720|6480 | ARM FILLER [NORMAL|INVERT] 79|77|75|72|68|65|62|60|58|55|52|50"
    );

    let mut line = [0u8; 32];
    let mut len = 0usize;
    let mut overflow = false;
    loop {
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
                    let _ = writeln!(serial, "Invalid command");
                } else if len != 0 {
                    let command = &line[..len];
                    macro_rules! psram_bench {
                        ($rotation:expr) => {{
                            if board.state() != BoardState::Idle {
                                let _ = writeln!(
                                    serial,
                                    "Rejected: state={:?}; reset required",
                                    board.state()
                                );
                            } else {
                                rtc.rwdt.feed();
                                pattern::draw(&mut fb, false);
                                let start = Instant::now();
                                let result = psram_attribution_benchmark(
                                    fb.as_frame(),
                                    $rotation,
                                    &mut |stat| {
                                        let _ = writeln!(
                                            serial,
                                            "Psram control={:?} rotation={} rows={} row_sum_cycles={} row_elapsed_us={} wall_cycles={} wall_us={} mean_cycles={} p50_cycles={} p95_cycles={} p99_cycles={} max_cycles={} lut_setup_cycles={} staging_cycles={} source_bytes={} cold_after_draw={} validated={} cpu_hz={}",
                                            stat.control,
                                            stat.rotation,
                                            stat.rows,
                                            stat.row_cycles_sum,
                                            stat.row_elapsed_us,
                                            stat.wall_cycles,
                                            stat.wall_us,
                                            stat.mean_cycles,
                                            stat.p50_cycles,
                                            stat.p95_cycles,
                                            stat.p99_cycles,
                                            stat.max_cycles,
                                            stat.lut_setup_cycles,
                                            stat.staging_cycles,
                                            stat.source_bytes,
                                            stat.cold_after_draw,
                                            stat.validated,
                                            stat.cpu_hz
                                        );
                                    },
                                );
                                let elapsed_us = start.elapsed().as_micros();
                                let _ = writeln!(
                                    serial,
                                    "Psram result: {result:?}; {elapsed_us} us; state={:?}",
                                    board.state()
                                );
                                while serial.read_ready() {
                                    let _ = serial.read(&mut byte);
                                }
                            }
                        }};
                    }
                    macro_rules! filler_command {
                        ($target:expr, $inverted:expr) => {{
                            if board.state() != BoardState::Idle {
                                let _ = writeln!(
                                    serial,
                                    "Rejected: state={:?}; reset required",
                                    board.state()
                                );
                            } else {
                                rtc.rwdt.feed();
                                pattern::draw(&mut fb, $inverted);
                                let start = Instant::now();
                                let result = board
                                    .display()
                                    .explicit_reduced_filler(fb.as_frame(), $target);
                                let elapsed_us = start.elapsed().as_micros();
                                let _ = writeln!(
                                    serial,
                                    "Filler: {result:?}; {elapsed_us} us; state={:?}",
                                    board.state()
                                );
                                while serial.read_ready() {
                                    let _ = serial.read(&mut byte);
                                }
                            }
                        }};
                    }
                    macro_rules! logic_command {
                        ($stage:expr, $inverted:expr) => {{
                            if board.state() != BoardState::Idle {
                                let _ = writeln!(
                                    serial,
                                    "Rejected: state={:?}; reset required",
                                    board.state()
                                );
                            } else {
                                rtc.rwdt.feed();
                                pattern::draw(&mut fb, $inverted);
                                let start = Instant::now();
                                let result = board.display().native16_logic_check(
                                    fb.as_frame(),
                                    $stage,
                                    &mut pad_counters,
                                );
                                let elapsed_us = start.elapsed().as_micros();
                                let _ = writeln!(
                                    serial,
                                    "Logic Native16: {result:?}; {elapsed_us} us; state={:?}",
                                    board.state()
                                );
                                while serial.read_ready() {
                                    let _ = serial.read(&mut byte);
                                }
                            }
                        }};
                    }
                    match command {
                        b"BENCH PSRAM 0" => psram_bench!(0),
                        b"BENCH PSRAM 1" => psram_bench!(1),
                        b"BENCH PSRAM 2" => psram_bench!(2),
                        b"ARM NATIVE16 LOGIC NORMAL 1" => {
                            logic_command!(NativeLogicStage::One, false)
                        }
                        b"ARM NATIVE16 LOGIC INVERT 1" => {
                            logic_command!(NativeLogicStage::One, true)
                        }
                        b"ARM NATIVE16 LOGIC NORMAL 2" => {
                            logic_command!(NativeLogicStage::TwoAsymmetric, false)
                        }
                        b"ARM NATIVE16 LOGIC INVERT 2" => {
                            logic_command!(NativeLogicStage::TwoAsymmetric, true)
                        }
                        b"ARM NATIVE16 LOGIC NORMAL 32" => {
                            logic_command!(NativeLogicStage::ThirtyTwo, false)
                        }
                        b"ARM NATIVE16 LOGIC INVERT 32" => {
                            logic_command!(NativeLogicStage::ThirtyTwo, true)
                        }
                        b"ARM NATIVE16 LOGIC NORMAL 720" => {
                            logic_command!(NativeLogicStage::SevenTwenty, false)
                        }
                        b"ARM NATIVE16 LOGIC INVERT 720" => {
                            logic_command!(NativeLogicStage::SevenTwenty, true)
                        }
                        b"ARM NATIVE16 LOGIC NORMAL 6480" => {
                            logic_command!(NativeLogicStage::Image, false)
                        }
                        b"ARM NATIVE16 LOGIC INVERT 6480" => {
                            logic_command!(NativeLogicStage::Image, true)
                        }
                        b"STATUS" => {
                            let _ = writeln!(serial, "State: {:?}", board.state());
                        }
                        b"BENCH COMPACT" if board.state() == BoardState::Idle => {
                            rtc.rwdt.feed();
                            let start = Instant::now();
                            let result = producer_benchmark(fb.as_frame(), &mut |stat| {
                                if stat.phase == CompactBenchStat::ALL_PHASES {
                                    let _ = writeln!(
                                        serial,
                                        "Bench {:?} phase=ALL rows={} lut_setup_cycles={} tail_init_cycles={} row_cycles_sum={} wall_cycles={} elapsed_us={} row_elapsed_us={} mean_cycles={} p50_cycles={} p95_cycles={} p99_cycles={} max_cycles={} input_bytes={} output_bytes={} lut_bytes={} cpu_hz={} validated={}",
                                        stat.encoder,
                                        stat.rows,
                                        stat.lut_setup_cycles,
                                        stat.tail_init_cycles,
                                        stat.row_cycles_sum,
                                        stat.wall_cycles,
                                        stat.elapsed_us,
                                        stat.row_elapsed_us,
                                        stat.mean_cycles,
                                        stat.p50_cycles,
                                        stat.p95_cycles,
                                        stat.p99_cycles,
                                        stat.max_cycles,
                                        stat.input_bytes,
                                        stat.output_bytes,
                                        stat.lut_bytes,
                                        stat.cpu_hz,
                                        stat.validated
                                    );
                                } else {
                                    let _ = writeln!(
                                        serial,
                                        "Bench {:?} phase={} rows={} lut_setup_cycles={} tail_init_cycles={} row_cycles_sum={} wall_cycles={} elapsed_us={} row_elapsed_us={} mean_cycles={} p50_cycles={} p95_cycles={} p99_cycles={} max_cycles={} input_bytes={} output_bytes={} lut_bytes={} cpu_hz={} validated={}",
                                        stat.encoder,
                                        stat.phase,
                                        stat.rows,
                                        stat.lut_setup_cycles,
                                        stat.tail_init_cycles,
                                        stat.row_cycles_sum,
                                        stat.wall_cycles,
                                        stat.elapsed_us,
                                        stat.row_elapsed_us,
                                        stat.mean_cycles,
                                        stat.p50_cycles,
                                        stat.p95_cycles,
                                        stat.p99_cycles,
                                        stat.max_cycles,
                                        stat.input_bytes,
                                        stat.output_bytes,
                                        stat.lut_bytes,
                                        stat.cpu_hz,
                                        stat.validated
                                    );
                                }
                            });
                            let elapsed_us = start.elapsed().as_micros();
                            let _ = writeln!(
                                serial,
                                "Bench result: {result:?}; {elapsed_us} us; state={:?}",
                                board.state()
                            );
                            while serial.read_ready() {
                                let _ = serial.read(&mut byte);
                            }
                        }
                        b"BENCH NATIVE16" if board.state() == BoardState::Idle => {
                            rtc.rwdt.feed();
                            let start = Instant::now();
                            let result = board.display().native16_detached_benchmark(
                                fb.as_frame(),
                                &mut |report| {
                                    write_case(&mut serial, &report);
                                },
                            );
                            let elapsed_us = start.elapsed().as_micros();
                            let _ = writeln!(
                                serial,
                                "Bench Native16 result: {result:?}; {elapsed_us} us; state={:?}",
                                board.state()
                            );
                            while serial.read_ready() {
                                let _ = serial.read(&mut byte);
                            }
                        }
                        _ => {
                            if let Some((target, inverted)) = parse_filler_command(command) {
                                filler_command!(target, inverted);
                            } else {
                                let _ = writeln!(serial, "Rejected: unknown command or not Idle");
                            }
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
