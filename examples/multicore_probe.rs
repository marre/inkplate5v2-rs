// SPDX-License-Identifier: Apache-2.0
#![no_std]
#![no_main]
#![feature(asm_experimental_arch)]

#[path = "demo/pattern.rs"]
mod pattern;
#[path = "multicore/probe.rs"]
mod probe;

use core::{
    fmt::Write,
    panic::PanicInfo,
    sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, Ordering},
};
use esp_hal::{
    clock::CpuClock,
    delay::Delay,
    interrupt::software::SoftwareInterrupt,
    main,
    peripherals::{DPORT, GPIO, Interrupt, SYSTEM, TIMG1},
    psram::{Psram, PsramConfig, PsramVaddrMode},
    rtc_cntl::{Rtc, RwdtStage, RwdtStageAction},
    system::{Cpu, CpuControl, Stack, is_running},
    time::{Duration, Instant},
    uart::{Config, Uart},
};
use inkplate5v2::{
    BoardResources, BoardState, FRAME_BYTES, Framebuffer, Inkplate5V2, PRODUCER_BLOCKS,
    PacedPhaseSample, PgoodInterruptResources, ProducerProfileSample, ROW_BYTES,
};
use probe::{
    BOUNDED_CHUNKS, BOUNDED_PAUSE_CYCLES, BOUNDED_ROWS_PER_CHUNK, HALF_WORDS, Mapping, Mode,
    Operation, PACED_DURATION_MS, PACED_MAX_PHASES, PACED_WINDOW_MS, PASSES, PRO_WORDS,
    PROFILE_PAIRS, RENDER_CHUNKS, RENDER_ROWS_PER_CHUNK, SHARED_WORDS, SOAK_WINDOW_MS,
    SOAK_WINDOWS, Stats, checksum, command, progress_ok, sweep, verify, word,
};

esp_bootloader_esp_idf::esp_app_desc!();

static mut APP_STACK: Stack<8192> = Stack::new();
static REGION: AtomicPtr<u32> = AtomicPtr::new(core::ptr::null_mut());
static STARTED: AtomicBool = AtomicBool::new(false);
static READY: AtomicBool = AtomicBool::new(false);
static STOP: AtomicBool = AtomicBool::new(false);
static DONE: AtomicBool = AtomicBool::new(false);
static FAILED: AtomicBool = AtomicBool::new(false);
static EPOCH: AtomicU32 = AtomicU32::new(0);
static APP_PROGRESS: AtomicU32 = AtomicU32::new(0);
static APP_MAP_EPISODES: AtomicU32 = AtomicU32::new(0);
static APP_RENDER_MAX: AtomicU32 = AtomicU32::new(0);
static APP_RENDER_COUNT: AtomicU32 = AtomicU32::new(0);
static APP_SHARED_COUNT: AtomicU32 = AtomicU32::new(0);
static IRQ_COUNT: AtomicU32 = AtomicU32::new(0);
static IRQ_MAX: AtomicU32 = AtomicU32::new(0);
static APP_MASK: AtomicU32 = AtomicU32::new(0);
static APP_MAX: AtomicU32 = AtomicU32::new(0);
static APP_CHUNKS: AtomicU32 = AtomicU32::new(0);
static APP_HIST: [AtomicU32; 6] = [const { AtomicU32::new(0) }; 6];
static mut PACED_SAMPLES: [PacedPhaseSample; PACED_MAX_PHASES] =
    [PacedPhaseSample::EMPTY; PACED_MAX_PHASES];

#[panic_handler]
fn panic(_info: &PanicInfo<'_>) -> ! {
    // No power manipulation or watchdog feed from a panic.
    loop {
        core::hint::spin_loop();
    }
}

#[inline(always)]
fn cycles() -> u32 {
    esp_hal::xtensa_lx::timer::get_cycle_count()
}

fn interrupt_mask() -> u32 {
    let value: u32;
    // SAFETY: read-only local CPU interrupt-enable register.
    unsafe { core::arch::asm!("rsr.intenable {0}", out(reg) value, options(nomem, nostack)) };
    value
}

// Stay in internal code and touch only internal atomics while PRO maps PSRAM.
#[esp_hal::ram]
fn await_region() -> *mut u32 {
    STARTED.store(true, Ordering::Release);
    loop {
        let ptr = REGION.load(Ordering::Acquire);
        if !ptr.is_null() {
            return ptr;
        }
        core::hint::spin_loop();
    }
}

// Sample gaps in a tight internal-RAM loop for one second at 240 MHz.
// This measures observed CPU progress, not the handler's execution time.
#[esp_hal::ram]
fn gap_probe() -> (u32, u32, u32) {
    let start = cycles();
    let mut previous = start;
    let mut max = 0u32;
    let mut over_20us = 0u32;
    let mut over_250us = 0u32;
    loop {
        let now = cycles();
        let delta = now.wrapping_sub(previous);
        previous = now;
        max = max.max(delta);
        if delta > 4_800 {
            over_20us += 1;
        }
        if delta > 60_000 {
            over_250us += 1;
        }
        if now.wrapping_sub(start) >= 240_000_000 {
            return (max, over_20us, over_250us);
        }
    }
}

// The HAL temporarily unmaps the APP WDT interrupt during its level-4
// rendezvous. Seeing 16 followed by 24 is direct evidence of those map
// writes, not a count of all invocations. No register is written here.
#[esp_hal::ram]
fn observe_handler() -> u32 {
    let source = Interrupt::TG1_WDT_LEVEL as usize;
    let start = cycles();
    let mut unmapped = false;
    let mut episodes = 0u32;
    let mut previous = start;
    while cycles().wrapping_sub(start) < 240_000_000 {
        // CPU-3.16: avoid continuous simultaneous DPORT accesses. Space
        // samples by at least 2 us, with a MEMW before the volatile read.
        while cycles().wrapping_sub(previous) < 480 {
            core::hint::spin_loop();
        }
        previous = cycles();
        // SAFETY: barrier only; does not change interrupt masks or registers.
        unsafe { core::arch::asm!("memw", options(nostack)) };
        match DPORT::regs().core_1_intr_map(source).read().map().bits() {
            16 => unmapped = true,
            24 if unmapped => {
                episodes += 1;
                unmapped = false;
            }
            24 => {}
            _ => {
                FAILED.store(true, Ordering::Release);
                break;
            }
        }
    }
    episodes
}

#[esp_hal::ram]
#[esp_hal::handler]
fn load_irq() {
    // FROM_CPU_INTR2 is owned solely by this diagnostic. The handler
    // acknowledges only its own source, just as SoftwareInterrupt::reset
    // would; no TIMG, GPIO, IPC or level-4 handler is installed or changed.
    let reg = SYSTEM::regs().cpu_intr_from_cpu(2);
    reg.write(|w| w.cpu_intr().clear_bit());
    let _ = reg.read();
    IRQ_COUNT.fetch_add(1, Ordering::Release);
}

// Deliberately separate CPU-only work from PSRAM bandwidth work.
#[esp_hal::ram]
fn cpu_batch(mut seed: u32) -> u32 {
    for _ in 0..4096 {
        seed = seed.rotate_left(7).wrapping_mul(0x9e37_79b9);
        seed = core::hint::black_box(seed);
    }
    seed
}

fn interrupt_batch(irq: &SoftwareInterrupt<'_, 2>) -> bool {
    let before = IRQ_COUNT.load(Ordering::Acquire);
    let start = cycles();
    irq.raise();
    while IRQ_COUNT.load(Ordering::Acquire) == before {
        if cycles().wrapping_sub(start) >= 240_000 {
            return false;
        }
        core::hint::spin_loop();
    }
    if IRQ_COUNT.load(Ordering::Acquire) != before.wrapping_add(1) {
        return false;
    }
    let elapsed = cycles().wrapping_sub(start);
    if elapsed >= 240_000 {
        return false;
    }
    IRQ_MAX.fetch_max(elapsed, Ordering::Relaxed);
    // One request per approximately 1 ms; a delayed acknowledgement is
    // reported rather than silently increasing the request rate.
    while cycles().wrapping_sub(start) < 240_000 {
        core::hint::spin_loop();
    }
    true
}

#[esp_hal::ram]
fn spin_cycles(limit: u32) {
    let start = cycles();
    while cycles().wrapping_sub(start) < limit {
        core::hint::spin_loop();
    }
}

#[inline(never)]
fn render_with(
    data: &mut [u32],
    epoch: u32,
    rows_per_chunk: usize,
    pause_cycles: u32,
    shared: Option<&[u32]>,
) -> bool {
    let start = cycles();
    let inverted = epoch & 1 != 0;
    let chunks = inkplate5v2::HEIGHT / rows_per_chunk;
    for chunk in 0..chunks {
        let y_start = chunk * rows_per_chunk;
        let y_end = y_start + rows_per_chunk;
        let byte_start = y_start * ROW_BYTES;
        let byte_end = y_end * ROW_BYTES;
        {
            // SAFETY: the aligned initialized words are exclusively borrowed.
            // Reborrow the framebuffer bytes for this chunk, then end the
            // byte borrow before restoring the address/epoch test words.
            let bytes = unsafe {
                core::slice::from_raw_parts_mut(data.as_mut_ptr().cast::<u8>(), FRAME_BYTES)
            };
            let mut fb = Framebuffer::new(bytes).unwrap();
            pattern::draw_rows(&mut fb, inverted, y_start, y_end);
            for i in byte_start..byte_end {
                let y = i / ROW_BYTES;
                let x = i % ROW_BYTES * 2;
                let expected = pattern::shade(x, y) << 4 | pattern::shade(x + 1, y);
                let expected = if inverted { !expected } else { expected };
                // SAFETY: byte points to initialized, exclusively owned storage.
                if unsafe { core::ptr::read_volatile(&fb.as_bytes()[i]) } != expected {
                    return false;
                }
            }
        }
        let word_start = byte_start / 4;
        let word_end = byte_end / 4;
        for (i, value) in data[word_start..word_end].iter_mut().enumerate() {
            // SAFETY: exclusive initialized word, after the byte borrow ended.
            unsafe { core::ptr::write_volatile(value, word(HALF_WORDS + word_start + i, epoch)) };
        }
        APP_PROGRESS.fetch_add(1, Ordering::Release);
        if let Some(shared) = shared {
            let start_word = chunk * shared.len() / chunks;
            let end_word = (chunk + 1) * shared.len() / chunks;
            if end_word > start_word
                && verify(&shared[start_word..end_word], PRO_WORDS + start_word, 0).is_err()
            {
                return false;
            }
        }
        if pause_cycles != 0 && chunk + 1 < chunks {
            spin_cycles(pause_cycles);
        }
    }
    APP_RENDER_MAX.fetch_max(cycles().wrapping_sub(start), Ordering::Relaxed);
    APP_RENDER_COUNT.fetch_add(1, Ordering::Relaxed);
    true
}

fn render(data: &mut [u32], epoch: u32) -> bool {
    debug_assert_eq!(inkplate5v2::HEIGHT / RENDER_ROWS_PER_CHUNK, RENDER_CHUNKS);
    render_with(data, epoch, RENDER_ROWS_PER_CHUNK, 0, None)
}

fn bounded_row(data: &mut [u32], row: usize, shared: &[u32]) -> bool {
    debug_assert_eq!(inkplate5v2::HEIGHT / BOUNDED_ROWS_PER_CHUNK, BOUNDED_CHUNKS);
    let y_start = row * BOUNDED_ROWS_PER_CHUNK;
    let y_end = y_start + BOUNDED_ROWS_PER_CHUNK;
    let byte_start = y_start * ROW_BYTES;
    let byte_end = y_end * ROW_BYTES;
    {
        // SAFETY: aligned initialized words are exclusively borrowed for the
        // byte view, then restored before the word restoration.
        let bytes =
            unsafe { core::slice::from_raw_parts_mut(data.as_mut_ptr().cast::<u8>(), FRAME_BYTES) };
        let mut fb = Framebuffer::new(bytes).unwrap();
        pattern::draw_rows(&mut fb, false, y_start, y_end);
        for i in byte_start..byte_end {
            let y = i / ROW_BYTES;
            let x = i % ROW_BYTES * 2;
            let expected = pattern::shade(x, y) << 4 | pattern::shade(x + 1, y);
            // SAFETY: byte points to initialized, exclusively owned storage.
            if unsafe { core::ptr::read_volatile(&fb.as_bytes()[i]) } != expected {
                return false;
            }
        }
    }
    let start_word = row * shared.len() / BOUNDED_CHUNKS;
    let end_word = (row + 1) * shared.len() / BOUNDED_CHUNKS;
    if end_word > start_word
        && verify(&shared[start_word..end_word], PRO_WORDS + start_word, 0).is_err()
    {
        return false;
    }
    let word_start = byte_start / 4;
    let word_end = byte_end / 4;
    for (i, value) in data[word_start..word_end].iter_mut().enumerate() {
        // SAFETY: exclusive initialized word, after the byte borrow ended.
        unsafe { core::ptr::write_volatile(value, word(HALF_WORDS + word_start + i, 0)) };
    }
    APP_PROGRESS.fetch_add(1, Ordering::Release);
    true
}

fn peer(mode: Mode, mut irq: SoftwareInterrupt<'static, 2>) -> ! {
    let ptr = await_region();
    if mode == Mode::Irq {
        irq.set_interrupt_handler(load_irq);
    }
    APP_MASK.store(interrupt_mask(), Ordering::Relaxed);
    APP_MAP_EPISODES.store(observe_handler(), Ordering::Relaxed);
    let mut stats = Stats::default();
    {
        // SAFETY: PRO initialized this disjoint half, relinquished access
        // before publication, and will not reacquire until DONE is acquired.
        let data = unsafe { core::slice::from_raw_parts_mut(ptr, HALF_WORDS) };
        // SAFETY: the published pointer was derived from the full allocation.
        // The preceding aligned 64 KiB is immutable for the rest of the run;
        // it does not overlap either CPU's mutable test region.
        let shared = unsafe { core::slice::from_raw_parts(ptr.sub(SHARED_WORDS), SHARED_WORDS) };
        let mut epoch = 0u32;
        if mode == Mode::Bounded {
            READY.store(true, Ordering::Release);
            let mut row = 0usize;
            loop {
                if STOP.load(Ordering::Acquire) {
                    break;
                }
                let start = cycles();
                if !bounded_row(data, row, shared) {
                    FAILED.store(true, Ordering::Release);
                    break;
                }
                APP_RENDER_MAX.fetch_max(cycles().wrapping_sub(start), Ordering::Relaxed);
                APP_RENDER_COUNT.fetch_add(1, Ordering::Relaxed);
                APP_SHARED_COUNT.fetch_add(1, Ordering::Relaxed);
                spin_cycles(BOUNDED_PAUSE_CYCLES);
                row = (row + 1) % BOUNDED_CHUNKS;
            }
        } else {
            // First pass verifies PRO -> APP visibility in every other dual-core mode.
            loop {
                if sweep(data, HALF_WORDS, epoch, &mut stats, cycles).is_err() {
                    FAILED.store(true, Ordering::Release);
                    break;
                }
                epoch = epoch.wrapping_add(1);
                EPOCH.store(epoch, Ordering::Release);
                if verify(shared, PRO_WORDS, 0).is_err() {
                    FAILED.store(true, Ordering::Release);
                    break;
                }
                APP_SHARED_COUNT.fetch_add(1, Ordering::Relaxed);
                if mode == Mode::Render && !render(data, epoch) {
                    FAILED.store(true, Ordering::Release);
                    break;
                }
                if mode != Mode::Render {
                    APP_PROGRESS.fetch_add(1, Ordering::Release);
                }
                READY.store(true, Ordering::Release);
                if !matches!(mode, Mode::Stress | Mode::Render) || STOP.load(Ordering::Acquire) {
                    break;
                }
            }
        }
    }
    let mut seed = 1u32;
    while !FAILED.load(Ordering::Acquire) && !STOP.load(Ordering::Acquire) {
        match mode {
            Mode::Cpu => seed = cpu_batch(seed),
            Mode::Irq if interrupt_batch(&irq) => {}
            Mode::Irq => {
                FAILED.store(true, Ordering::Release);
                break;
            }
            _ => break,
        }
        APP_PROGRESS.fetch_add(1, Ordering::Release);
    }
    APP_MAX.store(stats.max_cycles, Ordering::Relaxed);
    APP_CHUNKS.store(stats.chunks, Ordering::Relaxed);
    for (target, count) in APP_HIST.iter().zip(stats.histogram) {
        target.store(count, Ordering::Relaxed);
    }
    DONE.store(true, Ordering::Release);
    // Keep APP running (and the HAL workaround active) until reset.
    loop {
        core::hint::spin_loop();
    }
}

fn wait(flag: &AtomicBool) -> bool {
    let start = Instant::now();
    while !flag.load(Ordering::Acquire) {
        if FAILED.load(Ordering::Acquire) || start.elapsed().as_millis() >= 10_000 {
            return false;
        }
        core::hint::spin_loop();
    }
    !FAILED.load(Ordering::Acquire)
}

fn audit(serial: &mut impl Write, mapping: Mapping) -> bool {
    let dport = DPORT::regs();
    let gpio_source = Interrupt::GPIO as usize;
    let _ = writeln!(
        serial,
        "GPIO dispatcher map={}/{} GPIO34 int_ena={}",
        dport.core_0_intr_map(gpio_source).read().map().bits(),
        dport.core_1_intr_map(gpio_source).read().map().bits(),
        GPIO::regs().pin(34).read().int_ena().bits()
    );
    let pro = dport.pro_cache_ctrl().read();
    let app = dport.app_cache_ctrl().read();
    let running = is_running(Cpu::AppCpu);
    if mapping == Mapping::Normal {
        // Do not touch the potentially clock-gated TIMG1 in the control run.
        let _ = writeln!(serial, "Audit: APP={running}; Normal control");
        return !running && !pro.pro_dram_split().bit() && !pro.pro_dram_hl().bit();
    }
    let regs = TIMG1::regs();
    let source = Interrupt::TG1_WDT_LEVEL as usize;
    let pro_map = dport.core_0_intr_map(source).read().map().bits();
    // The handler may transiently unmap APP while this read occurs.
    let start = cycles();
    let app_map = loop {
        let map = dport.core_1_intr_map(source).read().map().bits();
        if map != 16 || cycles().wrapping_sub(start) >= 240_000 {
            break map;
        }
    };
    let wdt = regs.wdtconfig0().read();
    let pro_mask = interrupt_mask();
    let app_mask = APP_MASK.load(Ordering::Relaxed);
    let enabled = wdt.wdt_en().bit();
    let prescale = regs.wdtconfig1().read().wdt_clk_prescale().bits();
    let hold = regs.wdtconfig2().read().hold().bits();
    let irq_enabled = regs.int_ena().read().wdt().bit();
    let _ = writeln!(
        serial,
        "Audit: APP={running} WDT={enabled} stage0={} level={} irq_enabled={irq_enabled} map={pro_map}/{app_map} intenable={pro_mask:#x}/{app_mask:#x} split={}/{} lowhigh={}/{} wdtconfig0={:#x}",
        wdt.wdt_stg0().bits(),
        wdt.wdt_level_int_en().bit(),
        pro.pro_dram_split().bit(),
        app.app_dram_split().bit(),
        pro.pro_dram_hl().bit(),
        app.app_dram_hl().bit(),
        wdt.bits()
    );
    let _ = writeln!(serial, "TIMG1 stage0: prescale={prescale} hold={hold}");
    let cache_mode_ok = match mapping {
        Mapping::Normal => false,
        Mapping::Evenodd => {
            pro.pro_dram_split().bit()
                && app.app_dram_split().bit()
                && !pro.pro_dram_hl().bit()
                && !app.app_dram_hl().bit()
        }
        Mapping::LowHigh => {
            !pro.pro_dram_split().bit()
                && !app.app_dram_split().bit()
                && pro.pro_dram_hl().bit()
                && app.app_dram_hl().bit()
        }
    };
    running
        && enabled
        && prescale == 1
        && hold == 1_600_000
        && wdt.wdt_stg0().bits() == 1
        && wdt.wdt_level_int_en().bit()
        && !wdt.wdt_edge_int_en().bit()
        && wdt.wdt_stg1().bits() == 0
        && wdt.wdt_stg2().bits() == 0
        && wdt.wdt_stg3().bits() == 0
        && irq_enabled
        && pro_map == 24
        && app_map == 24
        && pro_mask & (1 << 24) != 0
        && app_mask & (1 << 24) != 0
        && cache_mode_ok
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
        "Multicore qualification: panel-off only, no automatic operation"
    );
    let _ = writeln!(serial, "INIT POLLED within 2 s; otherwise IRQ");
    let start = Instant::now();
    let mut boot_line = [0u8; 32];
    let mut boot_len = 0usize;
    let mut boot_overflow = false;
    let mut selection = 1u8;
    while start.elapsed().as_millis() < 2000 {
        if !serial.read_ready() {
            delay.delay_millis(1);
            continue;
        }
        let mut byte = [0];
        if serial.read(&mut byte) != Ok(1) {
            boot_overflow = true;
            continue;
        }
        match byte[0] {
            b'\r' | b'\n' => {
                if !boot_overflow && &boot_line[..boot_len] == b"INIT POLLED" {
                    selection = 0;
                    break;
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
    }
    let use_irq = selection != 0;
    let pgood_interrupt = if use_irq {
        Some(PgoodInterruptResources {
            io_mux: p.IO_MUX,
            pin: p.GPIO34,
        })
    } else {
        None
    };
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
    let mut board = Inkplate5V2::new(resources);
    let result = board.initialize();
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
    let revision = esp_hal::efuse::chip_revision();
    let _ = writeln!(
        serial,
        "Chip revision: {}.{}",
        revision.major, revision.minor
    );
    if revision.major != 3 || revision.minor != 1 {
        let _ = writeln!(serial, "FAIL: qualification restricted to ESP32 v3.1");
        panic!();
    }

    let _ = writeln!(
        serial,
        "ARM <SINGLE|IDLE|STRESS|RENDER|CPU|IRQ> <MEMORY|SOAK|NORMAL|INVERT|FIXTURE|DEADLINE> [EVENODD|LOWHIGH]"
    );
    let mut line = [0u8; 64];
    let mut len = 0usize;
    let mut overflow = false;
    let (mode, operation, mapping) = loop {
        rtc.rwdt.feed();
        if !serial.read_ready() {
            delay.delay_millis(1);
            continue;
        }
        let mut byte = [0];
        if serial.read(&mut byte) != Ok(1) {
            overflow = true;
            continue;
        }
        match byte[0] {
            b'\r' | b'\n' => {
                if !overflow
                    && let Some((mode, operation, mapping)) = command(&line[..len])
                    && (operation != Operation::Fixture || use_irq)
                {
                    break (mode, operation, mapping);
                }
                let _ = writeln!(serial, "Rejected command (fixture requires IRQ)");
                len = 0;
                overflow = false;
            }
            value if len < line.len() => {
                line[len] = value;
                len += 1;
            }
            _ => overflow = true,
        }
    };
    let _ = writeln!(
        serial,
        "Mode={mode:?} operation={operation:?} IRQ={use_irq} mapping={mapping:?}"
    );
    rtc.rwdt.feed();
    let mut cpu_control = CpuControl::new(p.CPU_CTRL);
    let _guard = if mode == Mode::Single {
        None
    } else {
        // SAFETY: one startup per boot; the static stack is never otherwise
        // accessed, and the guard remains live for the rest of this boot.
        let stack = unsafe { &mut *(&raw mut APP_STACK) };
        let irq = SoftwareInterrupt::new(p.FROM_CPU_INTR2);
        Some(
            cpu_control
                .start_app_core(stack, move || peer(mode, irq))
                .unwrap(),
        )
    };
    assert!(mode == Mode::Single || wait(&STARTED));
    let vaddr_mode = match mapping {
        Mapping::Normal => PsramVaddrMode::Normal,
        Mapping::Evenodd => PsramVaddrMode::Evenodd,
        Mapping::LowHigh => PsramVaddrMode::LowHigh,
    };
    let psram = Psram::new(
        p.PSRAM,
        PsramConfig {
            psram_vaddr_mode: vaddr_mode,
            ..Default::default()
        },
    );
    let (ptr, capacity) = psram.raw_parts();
    let _ = writeln!(
        serial,
        "PSRAM mode={mapping:?} capacity={capacity} requested=40MHz"
    );
    if ptr.is_null() || capacity != 4 * 1024 * 1024 || !(ptr as usize).is_multiple_of(32) {
        let _ = writeln!(serial, "FAIL: unexpected PSRAM region; reset required");
        panic!();
    }
    let ptr = ptr.cast::<u32>();
    // SAFETY: this program exclusively owns the checked full PSRAM range,
    // with no allocator, and initializes every word before creating slices.
    for i in 0..2 * HALF_WORDS {
        unsafe { ptr.add(i).write_volatile(word(i, 0)) };
    }
    for i in 0..2 * HALF_WORDS {
        // SAFETY: the entire region was initialized above and is still exclusive.
        if unsafe { ptr.add(i).read_volatile() } != word(i, 0) {
            let _ = writeln!(serial, "FAIL: initial PRO word {i}");
            panic!();
        }
    }
    if mode != Mode::Single {
        // SAFETY: the offset is inside the checked allocation, cache-line aligned.
        REGION.store(unsafe { ptr.add(HALF_WORDS) }, Ordering::Release);
        if !wait(&READY) {
            let _ = writeln!(serial, "FAIL: APP initial handoff");
            panic!();
        }
    }
    if mode == Mode::Idle && !wait(&DONE) {
        let _ = writeln!(serial, "FAIL: idle peer did not relinquish memory");
        panic!();
    }
    // Read-only audit; a mapped/enabled interrupt is not proof of handler
    // service or of a bounded recovery latency.
    if !audit(&mut serial, mapping) {
        let _ = writeln!(serial, "FAIL: runtime ownership/mapping audit");
        panic!();
    }
    let _ = writeln!(
        serial,
        "APP observed HAL map episodes={}",
        APP_MAP_EPISODES.load(Ordering::Acquire)
    );
    let (max, over_20us, over_250us) = gap_probe();
    let _ = writeln!(
        serial,
        "PRO internal gap 1s: max_cycles={max} over_20us={over_20us} over_250us={over_250us}"
    );
    let mut stats = Stats::default();
    let start = Instant::now();
    let mut pro_epoch = 0u32;
    let memory_before = APP_PROGRESS.load(Ordering::Acquire);
    {
        // SAFETY: APP accesses only the other half. This region remains PRO-owned.
        let data = unsafe { core::slice::from_raw_parts_mut(ptr, PRO_WORDS) };
        // SAFETY: immutable aligned subrange, initialized before publication.
        // APP may simultaneously read this region but neither core writes it.
        let shared = unsafe { core::slice::from_raw_parts(ptr.add(PRO_WORDS), SHARED_WORDS) };
        let windows = if operation == Operation::Soak {
            SOAK_WINDOWS
        } else {
            1
        };
        for window in 0..windows {
            let window_start = Instant::now();
            let before = APP_PROGRESS.load(Ordering::Acquire);
            loop {
                if let Err(index) = sweep(data, 0, pro_epoch, &mut stats, cycles) {
                    let _ = writeln!(serial, "FAIL: PRO word {index} epoch {pro_epoch}");
                    panic!();
                }
                pro_epoch = pro_epoch.wrapping_add(1);
                if let Err(index) = verify(shared, PRO_WORDS, 0) {
                    let _ = writeln!(serial, "FAIL: immutable shared word {index}");
                    panic!();
                }
                if FAILED.load(Ordering::Acquire) {
                    let _ = writeln!(serial, "FAIL: peer workload");
                    panic!();
                }
                if operation == Operation::Soak {
                    if window_start.elapsed().as_millis() >= SOAK_WINDOW_MS {
                        break;
                    }
                } else if pro_epoch == PASSES {
                    break;
                }
            }
            if operation == Operation::Soak {
                let after = APP_PROGRESS.load(Ordering::Acquire);
                if !progress_ok(mode, before, after) || FAILED.load(Ordering::Acquire) {
                    let _ = writeln!(serial, "FAIL: peer progress in window {window}");
                    panic!();
                }
                let _ = writeln!(
                    serial,
                    "SOAK window={} elapsed_us={} pro_passes={pro_epoch} app_delta={} stats={stats:?}",
                    window + 1,
                    window_start.elapsed().as_micros(),
                    after.wrapping_sub(before)
                );
                // Only feed at panel-off, completed, verified work windows.
                // A stuck PRO or APP prevents further feeds.
                rtc.rwdt.feed();
            }
        }
    }
    let memory_after = APP_PROGRESS.load(Ordering::Acquire);
    if !progress_ok(mode, memory_before, memory_after) {
        let _ = writeln!(serial, "FAIL: no peer progress during memory test");
        panic!();
    }
    let _ = writeln!(
        serial,
        "Memory peer progress={}",
        memory_after.wrapping_sub(memory_before)
    );
    let _ = writeln!(
        serial,
        "PRO passes={pro_epoch} elapsed_us={} stats={stats:?}",
        start.elapsed().as_micros()
    );
    for i in 0..PRO_WORDS {
        // SAFETY: PRO still exclusively owns this initialized mutable region.
        if unsafe { ptr.add(i).read_volatile() } != word(i, pro_epoch) {
            let _ = writeln!(serial, "FAIL: final PRO word {i}");
            panic!();
        }
    }
    let _ = writeln!(
        serial,
        "APP passes before operation={}",
        EPOCH.load(Ordering::Acquire)
    );
    assert!(!FAILED.load(Ordering::Acquire));
    let mut operation_ok = true;
    if !matches!(operation, Operation::Memory | Operation::Soak) {
        // SAFETY: the framebuffer is entirely within PRO's initialized half;
        // the prior word slice is out of scope and APP cannot access this half.
        let region = unsafe { core::slice::from_raw_parts_mut(ptr.cast::<u8>(), FRAME_BYTES) };
        let mut fb = Framebuffer::new(region).unwrap();
        pattern::draw(
            &mut fb,
            matches!(operation, Operation::Invert | Operation::PacedInvert),
        );
        let before = APP_PROGRESS.load(Ordering::Acquire);
        let start = Instant::now();
        if operation == Operation::Fixture {
            let result = board.display().explicit_pgood_fixture(fb.as_frame());
            let after = APP_PROGRESS.load(Ordering::Acquire);
            operation_ok = result.as_ref().is_ok_and(|report| {
                report.transport_aborted
                    && report.transport_event_observed
                    && report.cleanup_verified
            }) && progress_ok(mode, before, after);
            let _ = writeln!(
                serial,
                "Operation peer progress={}",
                after.wrapping_sub(before)
            );
            let _ = writeln!(serial, "Fixture: {result:?}");
        } else if operation == Operation::Deadline {
            let result = board.display().explicit_deadline_fixture(fb.as_frame());
            let after = APP_PROGRESS.load(Ordering::Acquire);
            let verified = result
                .as_ref()
                .is_err_and(|failure| failure.deadline_fixture_verified());
            operation_ok = verified && progress_ok(mode, before, after);
            let _ = writeln!(
                serial,
                "Operation peer progress={}",
                after.wrapping_sub(before)
            );
            let _ = writeln!(serial, "Deadline: {result:?}; verified={verified}");
        } else if matches!(operation, Operation::Paced | Operation::PacedInvert) {
            let frame_before = checksum(fb.as_bytes());
            let mut received = 0usize;
            let mut window_progress = [0u32; 16];
            let mut windows = 0usize;
            let mut last_progress = before;
            let mut shared_ok = true;
            let mut window_failed = false;
            let mut sample_overflow = false;
            let result = {
                let samples_ptr = core::ptr::addr_of_mut!(PACED_SAMPLES);
                let mut on_phase = |sample: PacedPhaseSample| {
                    let index = sample.phase as usize;
                    if index < PACED_MAX_PHASES {
                        // SAFETY: the probe owns the static buffer and the
                        // callback runs synchronously on PRO; each index is written once.
                        unsafe {
                            (*samples_ptr)[index] = sample;
                        }
                        received = received.max(index + 1);
                    } else {
                        sample_overflow = true;
                    }
                };
                let mut on_window = || -> bool {
                    if FAILED.load(Ordering::Acquire) {
                        window_failed = true;
                        return false;
                    }
                    let progress = APP_PROGRESS.load(Ordering::Acquire);
                    if progress == last_progress {
                        window_failed = true;
                        return false;
                    }
                    let delta = progress.wrapping_sub(last_progress);
                    if windows < window_progress.len() {
                        window_progress[windows] = delta;
                    }
                    windows += 1;
                    last_progress = progress;
                    // SAFETY: this region is immutable after publication and APP only reads it.
                    let shared =
                        unsafe { core::slice::from_raw_parts(ptr.add(PRO_WORDS), SHARED_WORDS) };
                    if verify(shared, PRO_WORDS, 0).is_err() {
                        shared_ok = false;
                        window_failed = true;
                        return false;
                    }
                    rtc.rwdt.feed();
                    true
                };
                board.display().explicit_paced_transport(
                    fb.as_frame(),
                    PACED_DURATION_MS,
                    PACED_WINDOW_MS,
                    &mut on_phase,
                    &mut on_window,
                )
            };
            let after = APP_PROGRESS.load(Ordering::Acquire);
            let wall_us = start.elapsed().as_micros();
            let frame_ok = checksum(fb.as_bytes()) == frame_before;
            // SAFETY: shared region remains immutable and APP reads it concurrently.
            let shared_final_ok = unsafe {
                let shared = core::slice::from_raw_parts(ptr.add(PRO_WORDS), SHARED_WORDS);
                verify(shared, PRO_WORDS, 0).is_ok()
            };
            operation_ok = result.as_ref().is_ok_and(|report| {
                report.phases > 0
                    && report.blocks > 0
                    && report.windows > 0
                    && report.min_margin_us > 0
                    && report.min_margin_us != u64::MAX
                    && report.max_late_us <= 20
                    && report.max_handoff_us <= 250
            }) && progress_ok(mode, before, after)
                && frame_ok
                && shared_ok
                && shared_final_ok
                && !sample_overflow
                && !window_failed;
            let _ = writeln!(
                serial,
                "Operation peer progress={}",
                after.wrapping_sub(before)
            );
            let _ = writeln!(
                serial,
                "Paced: {result:?}; wall_us={wall_us}; frame_ok={frame_ok}; shared_ok={shared_ok}; shared_final_ok={shared_final_ok}; window_failed={window_failed}; sample_overflow={sample_overflow}"
            );
            let mut chunks = 0u32;
            for index in 0..windows.min(window_progress.len()) {
                chunks = chunks.wrapping_add(window_progress[index]);
            }
            let rate = if wall_us == 0 {
                0
            } else {
                u64::from(chunks).saturating_mul(1_000_000) / wall_us
            };
            let _ = writeln!(
                serial,
                "Paced APP windows={windows} stored_progress={:?} chunks_total={chunks} chunks_per_s={rate}",
                &window_progress[..windows.min(window_progress.len())]
            );
            // SAFETY: received entries were written by the synchronous callback above.
            let samples = unsafe { &*core::ptr::addr_of!(PACED_SAMPLES) };
            for index in 0..received {
                let item = samples[index];
                let _ = writeln!(
                    serial,
                    "PACED phase={} blocks={} elapsed_us={} max_refill_us={} min_margin_us={} max_late_us={} max_handoff_us={} pads={:02x}/{:02x}/{:02x}/{:02x}/{:02x}",
                    item.phase,
                    item.blocks,
                    item.elapsed_us,
                    item.max_refill_us,
                    item.min_margin_us,
                    item.max_late_us,
                    item.max_handoff_us,
                    item.idle_pads,
                    item.begin_pads,
                    item.vertical_pads,
                    item.handover_pads,
                    item.rows_pads,
                );
            }
        } else if operation == Operation::Producer {
            let mut buffered = [ProducerProfileSample::default(); PRODUCER_BLOCKS];
            let result = board.display().producer_profile(
                fb.as_frame(),
                PROFILE_PAIRS,
                &mut |sample| {
                    let index = sample.block as usize;
                    if index < PRODUCER_BLOCKS {
                        buffered[index] = sample;
                    }
                    if index + 1 == PRODUCER_BLOCKS {
                        for item in &buffered {
                            let _ = writeln!(
                                serial,
                                "PRODUCER detail={} repeat={} block={} psram_read={} psram_warm={} encode={} sram_write={} descriptor={} handoff={} fill_total={} producer_total={} dma_wait={} stall={} cache_stall={}",
                                item.detail as u8,
                                item.repeat,
                                item.block,
                                item.psram_read_cycles,
                                item.psram_warm_cycles,
                                item.encode_cycles,
                                item.sram_write_cycles,
                                item.descriptor_cycles,
                                item.handoff_cycles,
                                item.fill_total_cycles,
                                item.producer_total_cycles,
                                item.dma_wait_cycles,
                                item.stall_cycles,
                                item.cache_stall_cycles,
                            );
                        }
                    }
                },
            );
            let after = APP_PROGRESS.load(Ordering::Acquire);
            operation_ok = result.is_ok() && progress_ok(mode, before, after);
            let _ = writeln!(
                serial,
                "Operation peer progress={}",
                after.wrapping_sub(before)
            );
            let _ = writeln!(serial, "Producer profile: {result:?}");
        } else {
            let result = board.display().explicit_logic_check(fb.as_frame());
            let after = APP_PROGRESS.load(Ordering::Acquire);
            operation_ok = result.as_ref().is_ok_and(|report| {
                report.blocks == 30
                    && report.min_margin_us > 0
                    && report.min_margin_us != u64::MAX
                    && report.max_late_us <= 20
                    && report.max_handoff_us <= 250
            }) && progress_ok(mode, before, after);
            let _ = writeln!(
                serial,
                "Operation peer progress={}",
                after.wrapping_sub(before)
            );
            let _ = writeln!(serial, "Logic: {result:?}");
        }
        let _ = writeln!(
            serial,
            "Operation elapsed_us={} state={:?}",
            start.elapsed().as_micros(),
            board.state()
        );
        operation_ok &= board.state() == BoardState::Faulted;
    }
    let _ = writeln!(
        serial,
        "APP passes after operation={}",
        if mode == Mode::Bounded {
            APP_SHARED_COUNT.load(Ordering::Acquire)
        } else {
            EPOCH.load(Ordering::Acquire)
        }
    );
    if mode != Mode::Single {
        STOP.store(true, Ordering::Release);
        if !wait(&DONE) {
            let _ = writeln!(serial, "FAIL: APP completion");
            panic!();
        }
        let _ = writeln!(
            serial,
            "APP work={} shared_checks={} renders={} render_max_cycles={} irq_count={} irq_max_cycles={}",
            APP_PROGRESS.load(Ordering::Relaxed),
            APP_SHARED_COUNT.load(Ordering::Relaxed),
            APP_RENDER_COUNT.load(Ordering::Relaxed),
            APP_RENDER_MAX.load(Ordering::Relaxed),
            IRQ_COUNT.load(Ordering::Relaxed),
            IRQ_MAX.load(Ordering::Relaxed)
        );
        let epoch = if mode == Mode::Bounded {
            0
        } else {
            EPOCH.load(Ordering::Acquire)
        };
        let passes = if mode == Mode::Bounded {
            APP_SHARED_COUNT.load(Ordering::Acquire)
        } else {
            epoch
        };
        let hist = core::array::from_fn::<_, 6, _>(|i| APP_HIST[i].load(Ordering::Relaxed));
        let _ = writeln!(
            serial,
            "APP passes={passes} chunks={} max_cycles={} histogram={hist:?}",
            APP_CHUNKS.load(Ordering::Relaxed),
            APP_MAX.load(Ordering::Relaxed)
        );
        // SAFETY: DONE was acquired; APP has permanently relinquished the
        // initialized second half and remains in its internal idle loop.
        for i in HALF_WORDS..2 * HALF_WORDS {
            if unsafe { ptr.add(i).read_volatile() } != word(i, epoch) {
                let _ = writeln!(serial, "FAIL: final APP word {i}");
                panic!();
            }
        }
    }
    operation_ok &= !FAILED.load(Ordering::Acquire);
    let _ = writeln!(
        serial,
        "Completed: operation_ok={operation_ok}; reset required; no retry"
    );
    loop {
        rtc.rwdt.feed();
        delay.delay_millis(100);
    }
}
