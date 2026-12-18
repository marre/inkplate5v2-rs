// SPDX-License-Identifier: Apache-2.0
#![no_std]
#![no_main]

#[path = "demo/pattern.rs"]
mod pattern;

#[cfg(feature = "explicit-frame-demo")]
#[path = "demo/memory.rs"]
mod memory;
#[cfg(all(
    feature = "explicit-frame-demo",
    not(feature = "explicit-normal-control")
))]
#[path = "demo/shared.rs"]
mod shared;
#[cfg(all(
    feature = "explicit-input-controls",
    feature = "explicit-normal-control"
))]
#[path = "demo/stack.rs"]
mod stack;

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
    let base = FRAME_BYTES;
    #[cfg(feature = "encoded-demo")]
    let base = base + inkplate5v2::encoded::ENCODED_BYTES;
    #[cfg(feature = "explicit-frame-demo")]
    let base = base + FRAME_BYTES + inkplate5v2::COPY_STORAGE_BYTES;
    #[cfg(feature = "explicit-input-controls")]
    let base = base + inkplate5v2::COMPACT_STORAGE_BYTES;
    base
}

#[cfg(feature = "explicit-frame-demo")]
fn detached_command(command: &[u8]) -> bool {
    match command {
        b"BENCH EXPLICIT FRAME" | b"BENCH STREAM SINGLE" => true,
        b"BENCH STREAM ALL" => !cfg!(feature = "explicit-normal-control"),
        #[cfg(feature = "explicit-input-controls")]
        b"DETACHED CYCLE"
        | b"DETACHED CYCLE INVERT"
        | b"DETACHED PREFILL"
        | b"DETACHED PREFILL INVERT" => cfg!(feature = "explicit-normal-control"),
        #[cfg(feature = "explicit-input-controls")]
        b"BENCH PSRAM WINDOW"
        | b"BENCH SRAM WINDOW"
        | b"BENCH SRAM REPEAT"
        | b"BENCH COMPACT FULL"
        | b"BENCH COMPACT PSRAM"
        | b"BENCH COMPACT SRAM"
        | b"BENCH COMPACT LUT4"
        | b"BENCH WORD DIRECT"
        | b"BENCH WORD LUT"
        | b"BENCH WORD DIRECT4"
        | b"BENCH WORD LUT4"
        | b"BENCH WORD LUT4 IMAGE"
        | b"BENCH WORD LUT4 IMAGE PACED"
        | b"BENCH WORD LUT4 PSRAM WINDOW"
        | b"BENCH WORD LUT4 SRAM WINDOW"
        | b"BENCH WORD LUT4 SRAM REPEAT" => true,
        _ => false,
    }
}

#[main]
fn main() -> ! {
    #[cfg(all(
        feature = "explicit-input-controls",
        feature = "explicit-normal-control"
    ))]
    stack::paint();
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
    #[cfg(feature = "explicit-normal-control")]
    let mut worker: Option<esp_hal::system::AppCoreGuard<'static>> = None;
    #[cfg(all(
        feature = "explicit-frame-demo",
        not(feature = "explicit-normal-control")
    ))]
    let mut worker = {
        let mut cpu = esp_hal::system::CpuControl::new(p.CPU_CTRL);
        let _ = writeln!(
            serial,
            "Evenodd APP startup; WDT-3.15 mitigation unverified"
        );
        let guard = if result.is_ok() {
            inkplate5v2::StreamRequest::start_worker(&mut cpu, shared::startup)
        } else {
            None
        };
        if guard.is_none() || !shared::ready() {
            let _ = writeln!(serial, "APP preflight failed");
            loop {
                watchdog.feed();
                delay.delay_millis(100);
            }
        }
        guard
    };
    #[cfg(all(
        feature = "explicit-frame-demo",
        feature = "explicit-normal-control",
        feature = "explicit-psram-80"
    ))]
    let psram = Psram::new(
        p.PSRAM,
        esp_hal::psram::PsramConfig {
            cache_speed: esp_hal::psram::PsramCacheSpeed::PsramCacheF80mS80m,
            ..Default::default()
        },
    );
    #[cfg(any(
        not(feature = "explicit-frame-demo"),
        all(
            feature = "explicit-normal-control",
            not(feature = "explicit-psram-80")
        )
    ))]
    let psram = Psram::new(p.PSRAM, Default::default());
    // The pinned HAL defaults to private, noncoherent PSRAM caches.
    // Use a shared mapping for the complete benchmark matrix, even
    // single-core cases, so the comparisons have the same cache mode.
    #[cfg(all(
        feature = "explicit-frame-demo",
        not(feature = "explicit-normal-control")
    ))]
    let psram = Psram::new(
        p.PSRAM,
        esp_hal::psram::PsramConfig {
            #[cfg(feature = "explicit-psram-80")]
            cache_speed: esp_hal::psram::PsramCacheSpeed::PsramCacheF80mS80m,
            psram_vaddr_mode: esp_hal::psram::PsramVaddrMode::Evenodd,
            ..Default::default()
        },
    );
    let (ptr, capacity) = psram.raw_parts();
    let _ = writeln!(serial, "PSRAM capacity: {capacity} bytes");
    #[cfg(feature = "explicit-frame-demo")]
    let _ = writeln!(
        serial,
        "PSRAM mode: {}; HAL request {}",
        if cfg!(feature = "explicit-normal-control") {
            "Normal (single core only)"
        } else {
            "Evenodd"
        },
        if cfg!(feature = "explicit-psram-80") {
            "F80mS80m"
        } else {
            "F80mS40m"
        }
    );
    if ptr.is_null() || capacity < required_psram() {
        let _ = writeln!(serial, "ERROR: insufficient PSRAM");
        loop {
            watchdog.feed();
            delay.delay_millis(100);
        }
    }
    #[cfg(feature = "explicit-frame-demo")]
    {
        // SAFETY: capacity checked above. PRO exclusively owns this region
        // before any frame or scratch references exist. No allocator or DMA.
        let region: &'static mut [u8] =
            unsafe { core::slice::from_raw_parts_mut(ptr, required_psram()) };
        let mut storage = Some(region);
        for mask in [0x55, 0xaa] {
            let Some(bytes) = storage.take() else { break };
            memory::fill(bytes, mask);
            if let Err((offset, expected, actual)) =
                memory::verify(core::hint::black_box(&*bytes), mask)
            {
                let _ = writeln!(
                    serial,
                    "PSRAM PRO mismatch at {offset}: expected {expected}, read {actual}"
                );
                break;
            }
            #[cfg(feature = "explicit-normal-control")]
            {
                storage = Some(bytes);
            }
            #[cfg(not(feature = "explicit-normal-control"))]
            {
                storage = shared::publish(bytes, mask);
            }
            if storage.is_none() {
                let _ = writeln!(serial, "PSRAM APP mismatch or timeout, mask {mask}");
                break;
            }
            let _ = writeln!(
                serial,
                "PSRAM probe passed: {} bytes, mask {mask}, APP={}",
                required_psram(),
                worker.is_some()
            );
        }
        if storage.is_none() {
            loop {
                watchdog.feed();
                delay.delay_millis(100);
            }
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
    #[cfg(not(feature = "explicit-frame-demo"))]
    let _ = writeln!(
        serial,
        "Commands: ARM TIMING CHECK | ARM LOGIC CHECK | ARM BIAS CHECK | ARM DEMO NORMAL | ARM DEMO INVERT | BENCH ROWS | BENCH LUTS | BENCH DMA | BENCH ENCODED | BENCH LOCALITY | STATUS | RECOVER"
    );
    #[cfg(all(feature = "encoded-demo", not(feature = "explicit-frame-demo")))]
    let _ = writeln!(
        serial,
        "Extra commands: ARM ENCODED FLASH | ARM ENCODED PSRAM"
    );
    #[cfg(feature = "explicit-frame-demo")]
    let _ = writeln!(
        serial,
        "DETACHED: BENCH EXPLICIT FRAME | BENCH STREAM SINGLE{} | STATUS | RECOVER",
        if cfg!(feature = "explicit-normal-control") {
            ""
        } else {
            " | BENCH STREAM ALL"
        }
    );
    #[cfg(feature = "explicit-input-controls")]
    let _ = writeln!(
        serial,
        "Input controls: BENCH PSRAM WINDOW | BENCH SRAM WINDOW | BENCH SRAM REPEAT | BENCH COMPACT FULL | BENCH COMPACT PSRAM | BENCH COMPACT SRAM | BENCH COMPACT LUT4\r\nWord controls: BENCH WORD DIRECT | BENCH WORD LUT | BENCH WORD DIRECT4 | BENCH WORD LUT4 | BENCH WORD LUT4 IMAGE | BENCH WORD LUT4 IMAGE PACED\r\nWord locality: BENCH WORD LUT4 PSRAM WINDOW | BENCH WORD LUT4 SRAM WINDOW | BENCH WORD LUT4 SRAM REPEAT"
    );
    #[cfg(all(
        feature = "explicit-input-controls",
        feature = "explicit-normal-control"
    ))]
    let _ = writeln!(
        serial,
        "Detached qualification: DETACHED CYCLE | DETACHED CYCLE INVERT | DETACHED PREFILL | DETACHED PREFILL INVERT"
    );
    #[cfg(feature = "explicit-optical-demo")]
    let _ = writeln!(
        serial,
        "Explicit optical: ARM EXPLICIT LOGIC NORMAL | ARM EXPLICIT LOGIC INVERT | ARM EXPLICIT NORMAL | ARM EXPLICIT INVERT (one-shot per boot; reset required)"
    );
    let mut line = [0u8; 32];
    let mut len = 0;
    let mut overflow = false;
    let mut logic_passed = false;
    let mut bias_passed = false;
    #[cfg(feature = "explicit-optical-demo")]
    let mut explicit_used = false;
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
                        #[cfg(feature = "explicit-frame-demo")]
                        command
                            if board.state() == BoardState::Idle && detached_command(command) =>
                        {
                            logic_passed = false;
                            bias_passed = false;
                            watchdog.feed();
                            let inverted = matches!(
                                command,
                                b"DETACHED CYCLE INVERT" | b"DETACHED PREFILL INVERT"
                            );
                            pattern::draw(&mut fb, inverted);
                            let all = !matches!(
                                command,
                                b"BENCH EXPLICIT FRAME"
                                    | b"BENCH STREAM SINGLE"
                                    | b"BENCH WORD LUT4 IMAGE"
                                    | b"DETACHED CYCLE"
                                    | b"DETACHED CYCLE INVERT"
                                    | b"DETACHED PREFILL"
                                    | b"DETACHED PREFILL INVERT"
                                    | b"BENCH WORD LUT4 IMAGE PACED"
                            );
                            let streaming = &line[..len] != b"BENCH EXPLICIT FRAME";
                            let offset =
                                required_psram() - FRAME_BYTES - inkplate5v2::COPY_STORAGE_BYTES;
                            #[cfg(feature = "explicit-input-controls")]
                            // SAFETY: the compact phase immediately precedes the
                            // frozen chart in the probed region, after any encoded
                            // storage. No future writes or reuse after publication.
                            let compact_storage = unsafe {
                                core::slice::from_raw_parts_mut(
                                    ptr.add(offset - inkplate5v2::COMPACT_STORAGE_BYTES),
                                    inkplate5v2::COMPACT_STORAGE_BYTES,
                                )
                            };
                            // SAFETY: verified capacity, disjoint from fb and encoded storage.
                            // This terminal command may run only once per boot. Freeze the
                            // copied image for the rest of the boot; APP never borrows fb.
                            let frozen: &'static mut [u8] = unsafe {
                                core::slice::from_raw_parts_mut(ptr.add(offset), FRAME_BYTES)
                            };
                            frozen.copy_from_slice(fb.as_bytes());
                            let frame = inkplate5v2::Frame::from_bytes(frozen).unwrap();
                            // SAFETY: separate checked PSRAM region, PRO only; worker never
                            // accesses this scratch. It is not a DMA source.
                            let copy_storage = unsafe {
                                core::slice::from_raw_parts_mut(
                                    ptr.add(offset + FRAME_BYTES),
                                    inkplate5v2::COPY_STORAGE_BYTES,
                                )
                            };
                            if all && !cfg!(feature = "explicit-normal-control") {
                                let _ = writeln!(
                                    serial,
                                    "Dual-core detached stress: WDT-3.15 mitigation unverified"
                                );
                            }
                            let request = streaming.then_some(inkplate5v2::StreamRequest {
                                #[cfg(feature = "explicit-input-controls")]
                                compact_storage,
                                #[cfg(feature = "explicit-input-controls")]
                                input: match command {
                                    b"DETACHED CYCLE" | b"DETACHED CYCLE INVERT" => {
                                        inkplate5v2::StreamInput::DetachedCycle
                                    }
                                    b"DETACHED PREFILL" | b"DETACHED PREFILL INVERT" => {
                                        inkplate5v2::StreamInput::DetachedPrefill
                                    }
                                    b"BENCH WORD DIRECT" => inkplate5v2::StreamInput::Words(
                                        inkplate5v2::WordKernel::Direct,
                                    ),
                                    b"BENCH WORD LUT" => inkplate5v2::StreamInput::Words(
                                        inkplate5v2::WordKernel::Positioned,
                                    ),
                                    b"BENCH WORD DIRECT4" => inkplate5v2::StreamInput::Words(
                                        inkplate5v2::WordKernel::Direct4,
                                    ),
                                    b"BENCH WORD LUT4" => inkplate5v2::StreamInput::Words(
                                        inkplate5v2::WordKernel::Positioned4,
                                    ),
                                    b"BENCH WORD LUT4 IMAGE" => {
                                        inkplate5v2::StreamInput::WordsImage(
                                            inkplate5v2::WordKernel::Positioned4,
                                        )
                                    }
                                    b"BENCH WORD LUT4 IMAGE PACED" => {
                                        inkplate5v2::StreamInput::WordsImagePaced(
                                            inkplate5v2::WordKernel::Positioned4,
                                        )
                                    }
                                    b"BENCH WORD LUT4 PSRAM WINDOW" => {
                                        inkplate5v2::StreamInput::WordsPsramWindow(
                                            inkplate5v2::WordKernel::Positioned4,
                                        )
                                    }
                                    b"BENCH WORD LUT4 SRAM WINDOW" => {
                                        inkplate5v2::StreamInput::WordsSramWindow(
                                            inkplate5v2::WordKernel::Positioned4,
                                        )
                                    }
                                    b"BENCH WORD LUT4 SRAM REPEAT" => {
                                        inkplate5v2::StreamInput::WordsSramRepeated(
                                            inkplate5v2::WordKernel::Positioned4,
                                        )
                                    }
                                    b"BENCH COMPACT LUT4" => inkplate5v2::StreamInput::CompactLut4,
                                    b"BENCH COMPACT FULL" => inkplate5v2::StreamInput::CompactFull,
                                    b"BENCH COMPACT PSRAM" => {
                                        inkplate5v2::StreamInput::CompactPsramWindow
                                    }
                                    b"BENCH COMPACT SRAM" => {
                                        inkplate5v2::StreamInput::CompactSramWindow
                                    }
                                    b"BENCH PSRAM WINDOW" => inkplate5v2::StreamInput::PsramWindow,
                                    b"BENCH SRAM WINDOW" => inkplate5v2::StreamInput::SramWindow,
                                    b"BENCH SRAM REPEAT" => inkplate5v2::StreamInput::SramRepeated,
                                    _ => inkplate5v2::StreamInput::Full,
                                },
                                copy_storage,
                                worker: if all { worker.as_mut() } else { None },
                            });
                            let result = board.display().detached_explicit_frames(frame, request);
                            let _ = writeln!(
                                serial,
                                "Explicit frame: {result:?}; state={:?}",
                                board.state()
                            );
                            #[cfg(all(
                                feature = "explicit-input-controls",
                                feature = "explicit-normal-control"
                            ))]
                            if matches!(
                                command,
                                b"DETACHED CYCLE"
                                    | b"DETACHED CYCLE INVERT"
                                    | b"DETACHED PREFILL"
                                    | b"DETACHED PREFILL INVERT"
                            ) {
                                let watermark = stack::measure();
                                let _ = writeln!(
                                    serial,
                                    "Stack high-water: used={} free={} total={}",
                                    watermark.used, watermark.free, watermark.total
                                );
                            }
                            while serial.read_ready() {
                                let _ = serial.read(&mut byte);
                            }
                        }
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
                        #[cfg(feature = "explicit-optical-demo")]
                        b"ARM EXPLICIT LOGIC NORMAL" | b"ARM EXPLICIT LOGIC INVERT"
                            if board.state() == BoardState::Idle =>
                        {
                            if explicit_used {
                                let _ = writeln!(
                                    serial,
                                    "Explicit check already attempted; reset required"
                                );
                            } else {
                                explicit_used = true;
                                logic_passed = false;
                                bias_passed = false;
                                watchdog.feed();
                                let inverted = &line[..len] == b"ARM EXPLICIT LOGIC INVERT";
                                pattern::draw(&mut fb, inverted);
                                let start = Instant::now();
                                let result = board.display().explicit_logic_check(fb.as_frame());
                                let elapsed_us = start.elapsed().as_micros();
                                let _ = writeln!(
                                    serial,
                                    "Explicit logic: {result:?}; {elapsed_us} us; state={:?}",
                                    board.state()
                                );
                                while serial.read_ready() {
                                    let _ = serial.read(&mut byte);
                                }
                            }
                        }
                        #[cfg(feature = "explicit-optical-demo")]
                        b"ARM EXPLICIT NORMAL" | b"ARM EXPLICIT INVERT"
                            if board.state() == BoardState::Idle =>
                        {
                            if explicit_used {
                                let _ = writeln!(
                                    serial,
                                    "Explicit refresh already attempted; reset required"
                                );
                            } else {
                                explicit_used = true;
                                logic_passed = false;
                                bias_passed = false;
                                watchdog.feed();
                                let inverted = &line[..len] == b"ARM EXPLICIT INVERT";
                                pattern::draw(&mut fb, inverted);
                                let start = Instant::now();
                                let result =
                                    board.display().refresh_explicit_profiled(fb.as_frame());
                                let elapsed_us = start.elapsed().as_micros();
                                match result {
                                    Ok(report) => {
                                        let _ = writeln!(
                                            serial,
                                            "Explicit refresh: Ok(()); {elapsed_us} us; state={:?}",
                                            board.state()
                                        );
                                        let _ = writeln!(serial, "Digital shutdown verified");
                                        let profile = report.profile;
                                        let cycle = report.cycle;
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
                                            "One-shot explicit refresh used; reset required before another attempt"
                                        );
                                    }
                                    Err(error) => {
                                        let _ = writeln!(
                                            serial,
                                            "Explicit refresh: Err({error:?}); {elapsed_us} us; state={:?}",
                                            board.state()
                                        );
                                        let _ = writeln!(serial, "Fault; no automatic retry");
                                    }
                                }
                                while serial.read_ready() {
                                    let _ = serial.read(&mut byte);
                                }
                            }
                        }
                        _ if cfg!(feature = "explicit-frame-demo") => {
                            let _ = writeln!(serial, "Detached experiment: command refused");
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
