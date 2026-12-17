// SPDX-License-Identifier: Apache-2.0
#![no_std]
#![no_main]

#[path = "demo/pattern.rs"]
mod pattern;

use core::{fmt::Write, panic::PanicInfo};
use esp_hal::{
    clock::CpuClock,
    delay::Delay,
    dma_tx_buffer, main,
    psram::Psram,
    time::{Duration, Instant},
    timer::timg::{MwdtStage, TimerGroup},
    uart::{Config, Uart},
};
use inkplate5v2::{
    BoardResources, BoardState, DMA_ROW_BYTES, FRAME_BYTES, Framebuffer, Inkplate5V2, PadCounters,
};

esp_bootloader_esp_idf::esp_app_desc!();

#[panic_handler]
fn panic(_info: &PanicInfo<'_>) -> ! {
    // Do not bypass ownership to manipulate I2C or GPIO from a panic.
    // The demo's independent watchdog will reset a stalled operation;
    // boot performs containment preflight and never automatically scans.
    loop {
        core::hint::spin_loop();
    }
}

fn required_psram() -> usize {
    #[cfg(feature = "encoded-demo")]
    {
        FRAME_BYTES + inkplate5v2::encoded::ENCODED_BYTES
    }
    #[cfg(not(feature = "encoded-demo"))]
    {
        FRAME_BYTES
    }
}

#[main]
fn main() -> ! {
    let p = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    // TIMG0 owns the classic ESP32 LACT monotonic timer. Use TIMG1.
    let mut watchdog = TimerGroup::new(p.TIMG1).wdt;
    watchdog.set_timeout(MwdtStage::Stage0, Duration::from_secs(30));
    watchdog.enable();
    watchdog.feed();
    let mut serial = Uart::new(p.UART0, Config::default().with_baudrate(115_200))
        .unwrap()
        .with_tx(p.GPIO1)
        .with_rx(p.GPIO3);
    let delay = Delay::new();
    let _ = writeln!(serial, "Inkplate 5 Gen 2 demo: no automatic panel refresh");
    let resources = BoardResources {
        i2c: p.I2C0,
        sda: p.GPIO21,
        scl: p.GPIO22,
        i2s: p.I2S1,
        dma_channel: p.DMA_I2S1,
        dma_buffer: dma_tx_buffer!(DMA_ROW_BYTES).unwrap(),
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
    };
    // Dedicated diagnostic storage: never handed to a peripheral.
    let mut bench_dma = dma_tx_buffer!(DMA_ROW_BYTES).unwrap();
    #[cfg(all(feature = "dma-panel-timing", feature = "encoded-demo"))]
    let mut timing_buffers = Some([
        dma_tx_buffer!({ inkplate5v2::TIMING_BLOCK_BYTES }).unwrap(),
        dma_tx_buffer!({ inkplate5v2::TIMING_BLOCK_BYTES }).unwrap(),
    ]);
    #[cfg(feature = "pgood-experiment")]
    let mut pgood_pins = Some((p.IO_MUX, p.GPIO34));
    let mut board = Inkplate5V2::new(resources);
    let result = board.initialize();
    let _ = writeln!(serial, "Initialize: {result:?}; state={:?}", board.state());

    // Inspect and contain retained power before PSRAM setup. A reset is
    // not evidence that the external expander or PMIC is powered down.
    if result.is_err() {
        let _ = writeln!(
            serial,
            "Preflight failed. Do not arm; inspect power and logs."
        );
    }
    watchdog.feed();
    let mut counters = PadCounters::new(
        p.PCNT0_UNIT0,
        p.PCNT0_UNIT1,
        p.PCNT0_UNIT2,
        p.PCNT0_UNIT3,
        p.PCNT0_UNIT4,
    );
    #[cfg(feature = "encoded-demo")]
    let flash = include_bytes!(concat!(env!("OUT_DIR"), "/test-image.bin"));
    let psram = Psram::new(p.PSRAM, Default::default());
    let (ptr, capacity) = psram.raw_parts();
    let _ = writeln!(serial, "PSRAM capacity: {capacity} bytes");
    if ptr.is_null() || capacity < required_psram() {
        let _ = writeln!(serial, "ERROR: insufficient PSRAM");
        loop {
            watchdog.feed();
            delay.delay_millis(100);
        }
    }
    // SAFETY: this program exclusively owns PSRAM, installs no allocator
    // and uses only this checked region for the single image. No DMA
    // accesses it; the production BSP stages rows into internal SRAM.
    let bytes = unsafe { core::slice::from_raw_parts_mut(ptr, FRAME_BYTES) };
    let mut fb = Framebuffer::new(bytes).unwrap();
    #[cfg(feature = "encoded-demo")]
    // SAFETY: disjoint checked region of exclusively owned PSRAM.
    let encoded_storage = unsafe {
        core::slice::from_raw_parts_mut(ptr.add(FRAME_BYTES), inkplate5v2::encoded::ENCODED_BYTES)
    };

    // Discard input queued before preflight. Commands are complete lines,
    // with an exact match; malformed or overlong lines cannot arm a scan.
    while serial.read_ready() {
        let mut byte = [0];
        let _ = serial.read(&mut byte);
    }
    let _ = writeln!(
        serial,
        "Commands: ARM TIMING CHECK | ARM LOGIC CHECK | ARM BIAS CHECK | ARM DEMO NORMAL | ARM DEMO INVERT | BENCH ROWS | BENCH LUTS | BENCH DMA | BENCH ENCODED | BENCH LOCALITY | STATUS | RECOVER"
    );
    #[cfg(feature = "encoded-demo")]
    let _ = writeln!(
        serial,
        "Extra commands: ARM ENCODED FLASH | ARM ENCODED PSRAM"
    );
    #[cfg(all(feature = "dma-panel-timing", feature = "encoded-demo"))]
    let _ = writeln!(serial, "Extra commands: BENCH TIMING | BENCH TIMING DMA");
    #[cfg(feature = "pgood-experiment")]
    let _ = writeln!(serial, "Extra bias-only command: ARM PGOOD CHECK");
    #[cfg(feature = "native16-probe")]
    {
        let _ = writeln!(
            serial,
            "Logic-only commands: ARM NATIVE16 CHECK | ARM NATIVE16 TWO ROWS | ARM NATIVE16 32 ROWS | ARM NATIVE16 720 ROWS"
        );
        let _ = writeln!(
            serial,
            "Native16 experiments: ARM NATIVE16 32 REUSE | ARM NATIVE16 32 NORESET | ARM NATIVE16 32 BOTH"
        );
    }
    let mut line = [0u8; 32];
    let mut len = 0;
    let mut overflow = false;
    let mut logic_passed = false;
    let mut bias_passed = false;
    loop {
        // Only feed at command boundaries, never from an interrupt or
        // inside an active scan. Keep the watchdog independent of DMA.
        watchdog.feed();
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
                    match &line[..len] {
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
                        #[cfg(feature = "encoded-demo")]
                        b"BENCH LOCALITY" if board.state() == BoardState::Idle => {
                            use inkplate5v2::encoded::{Traversal, encode_rows, encode_traversal};
                            logic_passed = false;
                            bias_passed = false;
                            watchdog.feed();
                            pattern::draw(&mut fb, false);
                            let mut times = [[0u64; 4]; 3];
                            let mut equal = true;
                            let modes = [
                                Traversal::PhaseMajor,
                                Traversal::RowMajor,
                                Traversal::CachedRow,
                                Traversal::RepeatedRow,
                            ];
                            let repeated = fb
                                .as_bytes_mut()
                                .as_chunks::<{ inkplate5v2::ROW_BYTES }>()
                                .0
                                .windows(2)
                                .filter(|pair| pair[0] == pair[1])
                                .count();
                            for (trial, result) in times.iter_mut().enumerate() {
                                for offset in 0..4 {
                                    let index = (trial + offset) % 4;
                                    let start = Instant::now();
                                    let ok = encode_traversal(
                                        fb.as_frame(),
                                        encoded_storage,
                                        modes[index],
                                    );
                                    result[index] = start.elapsed().as_micros();
                                    equal &= ok && encoded_storage == flash.as_slice();
                                }
                            }
                            let start = Instant::now();
                            let ok = encode_rows(encoded_storage, |y, row| {
                                for (i, byte) in row.iter_mut().enumerate() {
                                    *byte = pattern::shade(i * 2, y) << 4
                                        | pattern::shade(i * 2 + 1, y);
                                }
                            });
                            let streaming_us = start.elapsed().as_micros();
                            let stream_equal = ok && encoded_storage == flash.as_slice();
                            let _ = writeln!(
                                serial,
                                "Locality chart (us): equal={equal} repeated_rows={repeated} trials={times:?}"
                            );
                            let _ = writeln!(
                                serial,
                                "Streaming row chart (us): equal={stream_equal} time={streaming_us}"
                            );
                            while serial.read_ready() {
                                let _ = serial.read(&mut byte);
                            }
                        }
                        #[cfg(all(feature = "dma-panel-timing", feature = "encoded-demo"))]
                        b"BENCH TIMING" if board.state() == BoardState::Idle => {
                            logic_passed = false;
                            bias_passed = false;
                            watchdog.feed();
                            pattern::draw(&mut fb, false);
                            let result = timing_buffers.as_mut().and_then(|[a, b]| {
                                inkplate5v2::benchmark_timing(
                                    fb.as_frame(),
                                    encoded_storage,
                                    a.as_mut_slice(),
                                    b.as_mut_slice(),
                                )
                            });
                            let _ = writeln!(
                                serial,
                                "CPU-only timing expansion: {result:?}; state={:?}",
                                board.state()
                            );
                            while serial.read_ready() {
                                let _ = serial.read(&mut byte);
                            }
                        }
                        #[cfg(all(feature = "dma-panel-timing", feature = "encoded-demo"))]
                        b"BENCH TIMING DMA" if board.state() == BoardState::Idle => {
                            logic_passed = false;
                            bias_passed = false;
                            watchdog.feed();
                            pattern::draw(&mut fb, false);
                            if let Some(buffers) = timing_buffers.take() {
                                let result = board.display().benchmark_timing_dma(
                                    fb.as_frame(),
                                    encoded_storage,
                                    buffers,
                                );
                                let _ = writeln!(
                                    serial,
                                    "Detached DMA overlap: {result:?}; state={:?}",
                                    board.state()
                                );
                                if result.is_ok() {
                                    let _ = writeln!(
                                        serial,
                                        "Finite DMA completed; controls inactive; no refresh authorized"
                                    );
                                }
                            }
                            while serial.read_ready() {
                                let _ = serial.read(&mut byte);
                            }
                        }
                        #[cfg(feature = "encoded-demo")]
                        b"BENCH ENCODED" if board.state() == BoardState::Idle => {
                            logic_passed = false;
                            bias_passed = false;
                            let start = Instant::now();
                            pattern::draw(&mut fb, false);
                            let draw_us = start.elapsed().as_micros();
                            let start = Instant::now();
                            assert!(inkplate5v2::encoded::encode(fb.as_frame(), encoded_storage));
                            let encode_us = start.elapsed().as_micros();
                            let equal = encoded_storage == flash.as_slice();
                            let mut row = [0; DMA_ROW_BYTES];
                            let mut times = [[0u64; 2]; 3];
                            for (trial, result) in times.iter_mut().enumerate() {
                                for offset in 0..2 {
                                    let index = (trial + offset) % 2;
                                    let source: &[u8] =
                                        if index == 0 { flash } else { &*encoded_storage };
                                    let start = Instant::now();
                                    for input in source.chunks_exact(DMA_ROW_BYTES) {
                                        row.copy_from_slice(core::hint::black_box(input));
                                        core::hint::black_box(&row);
                                    }
                                    result[index] = start.elapsed().as_micros();
                                }
                            }
                            let start = Instant::now();
                            {
                                use embedded_graphics_core::{
                                    draw_target::DrawTarget, pixelcolor::Gray4,
                                };
                                let mut direct =
                                    inkplate5v2::encoded::EncodedFramebuffer::new(encoded_storage)
                                        .unwrap();
                                direct.clear(Gray4::new(15)).unwrap();
                                for y in 0..inkplate5v2::HEIGHT {
                                    for x in 0..inkplate5v2::WIDTH {
                                        direct.set_pixel(x, y, Gray4::new(pattern::shade(x, y)));
                                    }
                                }
                            }
                            let direct_us = start.elapsed().as_micros();
                            let direct_equal = encoded_storage == flash.as_slice();
                            let _ = writeln!(
                                serial,
                                "Direct encoded drawing: equal={direct_equal} draw_us={direct_us}"
                            );
                            let _ = writeln!(
                                serial,
                                "Encoded CPU-only: equal={equal} gray_draw_us={draw_us} encode_us={encode_us} flash/psram copy us={times:?}"
                            );
                            while serial.read_ready() {
                                let _ = serial.read(&mut byte);
                            }
                        }
                        b"BENCH DMA" if board.state() == BoardState::Idle => {
                            logic_passed = false;
                            bias_passed = false;
                            watchdog.feed();
                            for (i, pair) in fb
                                .as_bytes_mut()
                                .as_chunks_mut::<2>()
                                .0
                                .iter_mut()
                                .enumerate()
                            {
                                pair.copy_from_slice(&(i as u16).to_be_bytes());
                            }
                            let result = inkplate5v2::benchmark_dma(fb.as_frame(), &mut bench_dma);
                            let _ = writeln!(
                                serial,
                                "CPU-only DMA buffer benchmark (us): {result:?}; state={:?}",
                                board.state()
                            );
                            while serial.read_ready() {
                                let _ = serial.read(&mut byte);
                            }
                        }
                        b"BENCH LUTS" if board.state() == BoardState::Idle => {
                            logic_passed = false;
                            bias_passed = false;
                            watchdog.feed();
                            for (i, pair) in fb
                                .as_bytes_mut()
                                .as_chunks_mut::<2>()
                                .0
                                .iter_mut()
                                .enumerate()
                            {
                                pair.copy_from_slice(&(i as u16).to_be_bytes());
                            }
                            let result = inkplate5v2::benchmark_luts(fb.as_frame());
                            let _ = writeln!(
                                serial,
                                "CPU-only LUT benchmark: {result:?}; state={:?}",
                                board.state()
                            );
                            while serial.read_ready() {
                                let _ = serial.read(&mut byte);
                            }
                        }
                        b"BENCH ROWS" if board.state() == BoardState::Idle => {
                            // CPU-only workload. No hardware method is called,
                            // and this command cannot authorize a powered test.
                            logic_passed = false;
                            bias_passed = false;
                            watchdog.feed();
                            for (i, pair) in fb
                                .as_bytes_mut()
                                .as_chunks_mut::<2>()
                                .0
                                .iter_mut()
                                .enumerate()
                            {
                                pair.copy_from_slice(&(i as u16).to_be_bytes());
                            }
                            let result = inkplate5v2::benchmark_rows(fb.as_frame());
                            let _ = writeln!(
                                serial,
                                "CPU-only row benchmark (us): {result:?}; state={:?}",
                                board.state()
                            );
                            while serial.read_ready() {
                                let _ = serial.read(&mut byte);
                            }
                        }
                        b"ARM TIMING CHECK" if board.state() == BoardState::Idle => {
                            watchdog.feed();
                            logic_passed = false;
                            bias_passed = false;
                            let start = Instant::now();
                            let result = board.display().timing_check(&mut counters);
                            match result {
                                Ok(report) => {
                                    for sample in report.samples {
                                        let _ = writeln!(
                                            serial,
                                            "guard={} pattern={:02x} CL={} SPH-low={} LE={} D0-high={} D1-high={}",
                                            sample.guard_periods,
                                            sample.pattern,
                                            sample.counts.cl,
                                            sample.counts.sph_low,
                                            sample.counts.le,
                                            sample.d0_high,
                                            sample.d1_high
                                        );
                                    }
                                    let _ = writeln!(
                                        serial,
                                        "Timing characterization complete; digital shutdown verified; no refresh authorized"
                                    );
                                }
                                Err(error) => {
                                    let _ = writeln!(serial, "Timing check failed: {error:?}");
                                }
                            }
                            let _ = writeln!(
                                serial,
                                "Timing check: {} us; state={:?}",
                                start.elapsed().as_micros(),
                                board.state()
                            );
                            while serial.read_ready() {
                                let _ = serial.read(&mut byte);
                            }
                        }
                        b"ARM LOGIC CHECK" if board.state() == BoardState::Idle => {
                            watchdog.feed();
                            bias_passed = false;
                            let start = Instant::now();
                            let result = board.display().logic_check(&mut counters);
                            logic_passed = result.is_ok();
                            let _ = writeln!(
                                serial,
                                "Logic check: {result:?}; {} us; state={:?}",
                                start.elapsed().as_micros(),
                                board.state()
                            );
                            if logic_passed {
                                let _ = writeln!(
                                    serial,
                                    "Logic-only DMA row timing (us): {:?}",
                                    counters.transport_profile()
                                );
                                #[cfg(feature = "transport-profile")]
                                let _ = writeln!(
                                    serial,
                                    "Transport breakdown (us): {:?}",
                                    board.display().transport_breakdown()
                                );
                                let _ = writeln!(
                                    serial,
                                    "32 rows; counts match; bias never requested; digital shutdown verified"
                                );
                                let _ = writeln!(
                                    serial,
                                    "Check physical timing before authorizing bias check"
                                );
                            }
                            while serial.read_ready() {
                                let _ = serial.read(&mut byte);
                            }
                        }
                        #[cfg(feature = "pgood-experiment")]
                        b"ARM PGOOD CHECK"
                            if logic_passed
                                && !bias_passed
                                && board.state() == BoardState::Idle =>
                        {
                            logic_passed = false;
                            bias_passed = false;
                            watchdog.feed();
                            if let Some((io, pin)) = pgood_pins.take() {
                                let result = board.display().pgood_check(io, pin);
                                let _ = writeln!(
                                    serial,
                                    "PGOOD shadow: {result:?}; state={:?}",
                                    board.state()
                                );
                                let _ = writeln!(
                                    serial,
                                    "Terminal bias-only test; no refresh authorized"
                                );
                            }
                            while serial.read_ready() {
                                let _ = serial.read(&mut byte);
                            }
                        }
                        #[cfg(feature = "native16-probe")]
                        b"ARM NATIVE16 CHECK"
                            if logic_passed
                                && !bias_passed
                                && board.state() == BoardState::Idle =>
                        {
                            logic_passed = false;
                            bias_passed = false;
                            watchdog.feed();
                            if let Some(buffers) = timing_buffers.take() {
                                let result = board.display().native_check(&mut counters, buffers);
                                let _ = writeln!(
                                    serial,
                                    "Native16: {result:?}; state={:?}",
                                    board.state()
                                );
                                if result.is_ok() {
                                    let _ = writeln!(
                                        serial,
                                        "One row; digital shutdown verified; no refresh authorized"
                                    );
                                }
                            }
                            while serial.read_ready() {
                                let _ = serial.read(&mut byte);
                            }
                        }
                        #[cfg(feature = "native16-probe")]
                        b"ARM NATIVE16 TWO ROWS"
                        | b"ARM NATIVE16 32 ROWS"
                        | b"ARM NATIVE16 720 ROWS"
                            if logic_passed
                                && !bias_passed
                                && board.state() == BoardState::Idle =>
                        {
                            logic_passed = false;
                            bias_passed = false;
                            watchdog.feed();
                            let plan = match &line[..len] {
                                b"ARM NATIVE16 TWO ROWS" => {
                                    inkplate5v2::NativeRowsPlan::TwoAsymmetric
                                }
                                b"ARM NATIVE16 32 ROWS" => inkplate5v2::NativeRowsPlan::ThirtyTwo,
                                _ => inkplate5v2::NativeRowsPlan::UniformFrame,
                            };
                            let start = Instant::now();
                            if let Some(buffers) = timing_buffers.take() {
                                let result =
                                    board
                                        .display()
                                        .native_rows_check(&mut counters, buffers, plan);
                                let _ = writeln!(
                                    serial,
                                    "Native16 rows: {result:?}; {} us; state={:?}",
                                    start.elapsed().as_micros(),
                                    board.state()
                                );
                                if let Ok(report) = &result {
                                    #[cfg(feature = "transport-profile")]
                                    {
                                        let p = report.profile;
                                        let _ = writeln!(
                                            serial,
                                            "Native16 profile (us, summed): precheck={} reset={} prepare={} startup={} transmit={} stop={} latch={} i2c_checks={} i2c={} valid={}",
                                            p.phase_us[0],
                                            p.phase_us[1],
                                            p.phase_us[2],
                                            p.phase_us[3],
                                            p.phase_us[4],
                                            p.phase_us[5],
                                            p.phase_us[6],
                                            p.i2c_checks,
                                            p.i2c_us,
                                            p.valid
                                        );
                                    }
                                    let _ = writeln!(
                                        serial,
                                        "{} rows; digital shutdown verified; no refresh authorized",
                                        report.rows
                                    );
                                }
                            }
                            while serial.read_ready() {
                                let _ = serial.read(&mut byte);
                            }
                        }
                        #[cfg(feature = "native16-probe")]
                        b"ARM NATIVE16 32 REUSE"
                        | b"ARM NATIVE16 32 NORESET"
                        | b"ARM NATIVE16 32 BOTH"
                            if logic_passed
                                && !bias_passed
                                && board.state() == BoardState::Idle =>
                        {
                            logic_passed = false;
                            bias_passed = false;
                            watchdog.feed();
                            let strategy = match &line[..len] {
                                b"ARM NATIVE16 32 REUSE" => {
                                    inkplate5v2::NativeRowsStrategy::ReuseDescriptor
                                }
                                b"ARM NATIVE16 32 NORESET" => {
                                    inkplate5v2::NativeRowsStrategy::SkipReset
                                }
                                _ => inkplate5v2::NativeRowsStrategy::ReuseAndSkipReset,
                            };
                            let start = Instant::now();
                            if let Some(buffers) = timing_buffers.take() {
                                let result = board.display().native_rows_check_strategy(
                                    &mut counters,
                                    buffers,
                                    inkplate5v2::NativeRowsPlan::ThirtyTwo,
                                    strategy,
                                );
                                let _ = writeln!(
                                    serial,
                                    "Native16 strategy: {result:?}; {} us; state={:?}",
                                    start.elapsed().as_micros(),
                                    board.state()
                                );
                                if let Ok(report) = &result {
                                    #[cfg(feature = "transport-profile")]
                                    {
                                        let p = report.profile;
                                        let _ = writeln!(
                                            serial,
                                            "Native16 profile (us, summed): precheck={} reset={} prepare={} startup={} transmit={} stop={} latch={} i2c_checks={} i2c={} valid={}",
                                            p.phase_us[0],
                                            p.phase_us[1],
                                            p.phase_us[2],
                                            p.phase_us[3],
                                            p.phase_us[4],
                                            p.phase_us[5],
                                            p.phase_us[6],
                                            p.i2c_checks,
                                            p.i2c_us,
                                            p.valid
                                        );
                                    }
                                    let _ = writeln!(
                                        serial,
                                        "{} rows; strategy={:?}; digital shutdown verified; no refresh authorized",
                                        report.rows, report.strategy
                                    );
                                }
                            }
                            while serial.read_ready() {
                                let _ = serial.read(&mut byte);
                            }
                        }
                        b"ARM BIAS CHECK"
                            if logic_passed
                                && !bias_passed
                                && board.state() == BoardState::Idle =>
                        {
                            watchdog.feed();
                            let start = Instant::now();
                            let result = board.display().bias_check();
                            bias_passed = result.is_ok();
                            let _ = writeln!(
                                serial,
                                "Bias check: {result:?}; {} us; state={:?}",
                                start.elapsed().as_micros(),
                                board.state()
                            );
                            if bias_passed {
                                let _ = writeln!(
                                    serial,
                                    "Bias indicators and digital shutdown verified; OE never requested; no scan"
                                );
                                let _ = writeln!(
                                    serial,
                                    "Verify physical rails before separately authorizing refresh"
                                );
                            }
                            while serial.read_ready() {
                                let _ = serial.read(&mut byte);
                            }
                        }
                        #[cfg(feature = "encoded-demo")]
                        b"ARM ENCODED FLASH" | b"ARM ENCODED PSRAM"
                            if logic_passed && bias_passed && board.state() == BoardState::Idle =>
                        {
                            logic_passed = false;
                            bias_passed = false;
                            pattern::draw(&mut fb, false);
                            let source: &[u8] = if &line[..len] == b"ARM ENCODED FLASH" {
                                flash
                            } else {
                                encoded_storage.copy_from_slice(flash);
                                &*encoded_storage
                            };
                            // Validate every byte before any panel power request.
                            if let Some(frame) = inkplate5v2::encoded::EncodedFrame::checked_against(
                                source,
                                fb.as_frame(),
                            ) {
                                let result = board.display().refresh_encoded_profiled(frame);
                                let _ = writeln!(
                                    serial,
                                    "Encoded refresh: {result:?}; state={:?}",
                                    board.state()
                                );
                                #[cfg(feature = "transport-profile")]
                                if result.is_ok() {
                                    let _ = writeln!(
                                        serial,
                                        "Transport breakdown (us): {:?}",
                                        board.display().transport_breakdown()
                                    );
                                }
                            } else {
                                let _ = writeln!(
                                    serial,
                                    "Rejected: encoded image differs from reference"
                                );
                            }
                            while serial.read_ready() {
                                let _ = serial.read(&mut byte);
                            }
                        }
                        b"ARM DEMO NORMAL" | b"ARM DEMO INVERT"
                            if logic_passed && bias_passed && board.state() == BoardState::Idle =>
                        {
                            pattern::draw(&mut fb, &line[..len] == b"ARM DEMO INVERT");
                            let start = Instant::now();
                            let result = board.display().refresh_profiled(fb.as_frame());
                            let elapsed = start.elapsed().as_micros();
                            let _ = writeln!(
                                serial,
                                "Refresh: {:?}; {} us; state={:?}",
                                result.as_ref().map(|_| ()),
                                elapsed,
                                board.state()
                            );
                            if let Ok(profile) = result {
                                let _ = writeln!(serial, "Digital shutdown verified");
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
                                #[cfg(feature = "transport-profile")]
                                let _ = writeln!(
                                    serial,
                                    "Transport breakdown (us): {:?}",
                                    board.display().transport_breakdown()
                                );
                            } else {
                                let _ = writeln!(serial, "Fault; no automatic retry");
                            }
                            // Do not accept a second refresh queued while busy.
                            while serial.read_ready() {
                                let _ = serial.read(&mut byte);
                            }
                        }
                        _ => {
                            let _ = writeln!(
                                serial,
                                "Rejected: check command, idle state and staged logic/bias prerequisites"
                            );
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
