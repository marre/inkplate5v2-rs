// SPDX-License-Identifier: Apache-2.0
#![no_std]
#![no_main]

#[path = "demo/pattern.rs"]
mod pattern;

use core::{
    fmt::Write,
    future::Future,
    panic::PanicInfo,
    sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, Ordering},
    task::{Context, Poll, Waker},
};
use embedded_hal::delay::DelayNs;
use esp_hal::{
    Blocking,
    clock::CpuClock,
    delay::Delay,
    main,
    psram::{Psram, PsramConfig, PsramVaddrMode},
    rtc_cntl::{Rtc, RwdtStage, RwdtStageAction},
    system::{CpuControl, Stack},
    time::{Duration, Instant},
    uart::{Config, Uart},
};
use inkplate5v2::{
    BoardResources, DisplayClient, DisplayPhase, DisplayShared, DisplayStatus, DisplayWait,
    DisplayWorker, FRAME_BYTES, Framebuffer, HEIGHT, Inkplate5V2, OperationOutcome,
    PgoodInterruptResources, ROW_BYTES, SystemClock, WaitRequest,
};

esp_bootloader_esp_idf::esp_app_desc!();

const CAPACITY: usize = 4 * 1024 * 1024;
const HALF: usize = CAPACITY / 2;
const TICK_CYCLES: u32 = 240_000;
const POWERED_BUILD: bool = cfg!(feature = "background-powered-experimental");

static DISPLAY: DisplayShared = DisplayShared::new_polling();
static mut APP_STACK: Stack<16384> = Stack::new();
static REGION: AtomicPtr<u8> = AtomicPtr::new(core::ptr::null_mut());
static STARTED: AtomicBool = AtomicBool::new(false);
static PEER_VERIFIED: AtomicBool = AtomicBool::new(false);
static READY: AtomicBool = AtomicBool::new(false);
static FAILED: AtomicBool = AtomicBool::new(false);
static TEST_REQUEST: AtomicU32 = AtomicU32::new(0);
static TEST_RETURNED: AtomicU32 = AtomicU32::new(0);

#[panic_handler]
fn panic(_info: &PanicInfo<'_>) -> ! {
    // No panel I/O from panic, no assumption that reset contains bias.
    loop {
        core::hint::spin_loop();
    }
}

#[derive(Clone, Copy, Debug)]
enum Mapping {
    Evenodd,
    LowHigh,
}

#[derive(Clone, Copy, Debug)]
struct Layout {
    mapping: Mapping,
    second: usize,
}

impl Layout {
    fn parse(line: &[u8]) -> Option<Self> {
        let (mapping, second) = match line {
            b"INIT EVENODD SAME" => (Mapping::Evenodd, FRAME_BYTES),
            b"INIT EVENODD SPLIT" => (Mapping::Evenodd, HALF),
            b"INIT LOWHIGH SAME" => (Mapping::LowHigh, FRAME_BYTES),
            b"INIT LOWHIGH SPLIT" => (Mapping::LowHigh, HALF),
            _ => return None,
        };
        Some(Self { mapping, second })
    }

    fn hal(self) -> PsramVaddrMode {
        match self.mapping {
            Mapping::Evenodd => PsramVaddrMode::Evenodd,
            Mapping::LowHigh => PsramVaddrMode::LowHigh,
        }
    }
}

struct LineReader {
    bytes: [u8; 48],
    len: usize,
    overflow: bool,
}

impl LineReader {
    const fn new() -> Self {
        Self {
            bytes: [0; 48],
            len: 0,
            overflow: false,
        }
    }

    fn poll(&mut self, serial: &mut Uart<'_, Blocking>) -> Option<&[u8]> {
        // Bound each pass even when a host continuously sends bytes.
        for _ in 0..64 {
            if !serial.read_ready() {
                break;
            }
            let mut byte = [0];
            if serial.read(&mut byte) != Ok(1) {
                self.overflow = true;
                continue;
            }
            match byte[0] {
                b'\r' | b'\n' => {
                    let len = self.len;
                    let valid = !self.overflow;
                    self.len = 0;
                    self.overflow = false;
                    if !valid {
                        return Some(&[]);
                    }
                    if len != 0 {
                        return Some(&self.bytes[..len]);
                    }
                }
                value if self.len < self.bytes.len() => {
                    self.bytes[self.len] = value;
                    self.len += 1;
                }
                _ => self.overflow = true,
            }
        }
        None
    }
}

#[inline(always)]
fn cycles() -> u32 {
    esp_hal::xtensa_lx::timer::get_cycle_count()
}

fn tick(start: u32) {
    while cycles().wrapping_sub(start) < TICK_CYCLES {
        core::hint::spin_loop();
    }
}

// APP must not fetch flash code or access PSRAM while PRO changes the
// mapping. This is the same early-start protocol as #103.
#[esp_hal::ram]
fn await_region() -> *mut u8 {
    STARTED.store(true, Ordering::Release);
    loop {
        let ptr = REGION.load(Ordering::Acquire);
        if !ptr.is_null() || FAILED.load(Ordering::Acquire) {
            return ptr;
        }
        core::hint::spin_loop();
    }
}

fn wait_for(flag: &AtomicBool) -> bool {
    let start = Instant::now();
    while !flag.load(Ordering::Acquire) {
        if FAILED.load(Ordering::Acquire) || start.elapsed().as_millis() >= 10_000 {
            return false;
        }
        core::hint::spin_loop();
    }
    !FAILED.load(Ordering::Acquire)
}

fn expected(index: usize, slot: usize, generation: u8) -> u8 {
    let mixed = index ^ (index >> 8) ^ (index >> 16) ^ (slot * 0x5b);
    (mixed as u8).wrapping_add(generation)
}

fn write_pattern(bytes: &mut [u8], slot: usize, generation: u8) {
    for (index, byte) in bytes.iter_mut().enumerate() {
        // SAFETY: this is a live, exclusively borrowed framebuffer byte.
        unsafe { core::ptr::write_volatile(byte, expected(index, slot, generation)) };
    }
}

fn verify_pattern(bytes: &[u8], slot: usize, generation: u8) -> bool {
    bytes.iter().enumerate().all(|(index, byte)| {
        // SAFETY: this is a live initialized byte under our current ownership.
        unsafe { core::ptr::read_volatile(byte) == expected(index, slot, generation) }
    })
}

// A blocking delay adapter is intentional: PRO's only task is the display
// owner. APP remains independent through scan and all qualified waits.
struct OwnerWait(Delay);

impl DelayNs for OwnerWait {
    fn delay_ns(&mut self, ns: u32) {
        self.0.delay_nanos(ns);
    }
}

impl DisplayWait for OwnerWait {
    async fn wait(&mut self, request: WaitRequest) {
        self.delay_ms(request.milliseconds);
    }
}

fn render_rows(frame: &mut Framebuffer<'_>, row: &mut usize, inverted: bool) {
    let end = (*row + 4).min(HEIGHT);
    for y in *row..end {
        let bytes = &mut frame.as_bytes_mut()[y * ROW_BYTES..(y + 1) * ROW_BYTES];
        for (x, byte) in bytes.iter_mut().enumerate() {
            let value = pattern::shade(x * 2, y) << 4 | pattern::shade(x * 2 + 1, y);
            *byte = if inverted { !value } else { value };
        }
    }
    *row = if end == HEIGHT { 0 } else { end };
}

fn verify_chart(frame: &Framebuffer<'_>, inverted: bool) -> bool {
    frame.as_bytes().iter().enumerate().all(|(index, &byte)| {
        let y = index / ROW_BYTES;
        let x = index % ROW_BYTES * 2;
        let expected = pattern::shade(x, y) << 4 | pattern::shade(x + 1, y);
        byte == if inverted { !expected } else { expected }
    })
}

fn take_queued(client: &DisplayClient<'_>) -> Framebuffer<'static> {
    let DisplayStatus::Busy {
        id,
        phase: DisplayPhase::Queued,
    } = client.status()
    else {
        panic!("expected queued frame");
    };
    let frame = client.cancel(id).unwrap().expect("queued frame");
    let completion = client.try_take_completion(id).unwrap();
    assert_eq!(completion.outcome(), OperationOutcome::Cancelled);
    assert!(completion.frame().is_none());
    while client.try_next_event().is_some() {}
    frame
}

fn queued_roundtrip(
    client: &DisplayClient<'_>,
    mut frame: Framebuffer<'static>,
    slot: usize,
) -> Framebuffer<'static> {
    let address = frame.as_bytes().as_ptr() as usize;
    write_pattern(frame.as_bytes_mut(), slot, 0x69);
    client.submit_refresh(frame).expect("queue empty");
    let generation = (slot + 1) as u32;
    TEST_REQUEST.store(generation, Ordering::Release);
    let start = cycles();
    while TEST_RETURNED.load(Ordering::Acquire) != generation {
        assert!(!FAILED.load(Ordering::Acquire));
        assert!(cycles().wrapping_sub(start) < 2_400_000_000);
        core::hint::spin_loop();
    }
    // PRO used the real public client API to cancel, inspect, mutate and
    // resubmit this frame. Only APP cancels the returned queued command.
    let frame = take_queued(client);
    assert_eq!(frame.as_bytes().as_ptr() as usize, address);
    assert!(verify_pattern(frame.as_bytes(), slot, 0xc3));
    frame
}

fn panel_off_owner(base: usize, layout: Layout) {
    let client = DisplayClient::new(&DISPLAY);
    for slot in 0..2 {
        let start = Instant::now();
        while TEST_REQUEST.load(Ordering::Acquire) != (slot + 1) as u32 {
            if start.elapsed().as_millis() >= 10_000 {
                FAILED.store(true, Ordering::Release);
                panic!("APP handoff timeout");
            }
            core::hint::spin_loop();
        }
        let mut frame = take_queued(&client);
        let expected_address = base + if slot == 0 { 0 } else { layout.second };
        assert_eq!(frame.as_bytes().as_ptr() as usize, expected_address);
        assert!(verify_pattern(frame.as_bytes(), slot, 0x69));
        write_pattern(frame.as_bytes_mut(), slot, 0xc3);
        client.submit_refresh(frame).expect("queue empty");
        TEST_RETURNED.store((slot + 1) as u32, Ordering::Release);
    }
}

fn refresh(
    serial: &mut Uart<'_, Blocking>,
    client: &DisplayClient<'_>,
    mut frame: Framebuffer<'static>,
    other: &mut Framebuffer<'static>,
    inverted: bool,
    render: bool,
) -> (Framebuffer<'static>, bool) {
    pattern::draw(&mut frame, inverted);
    let address = frame.as_bytes().as_ptr() as usize;
    let id = client.submit_refresh(frame).expect("queue empty");
    let mut scan_ticks = 0u32;
    let mut scan_rows = 0u32;
    let mut scan_max_gap = 0u32;
    let mut app_max_gap = 0u32;
    let mut row = 0;
    let mut previous = cycles();
    let mut previous_scan = false;
    loop {
        let now = cycles();
        app_max_gap = app_max_gap.max(now.wrapping_sub(previous));
        let scanning = matches!(
            client.status(),
            DisplayStatus::Busy {
                phase: DisplayPhase::Scan,
                ..
            }
        );
        if scanning {
            scan_ticks += 1;
            if previous_scan {
                scan_max_gap = scan_max_gap.max(now.wrapping_sub(previous));
            }
            if render {
                render_rows(other, &mut row, !inverted);
                scan_rows += 4;
            }
        }
        previous = now;
        previous_scan = scanning;

        if let Some(completion) = client.try_take_completion(id) {
            let summary = completion.summary();
            let report = completion.diagnostic_report();
            let (completed, outcome, frame) = completion.into_parts();
            let frame = frame.expect("terminal frame");
            let valid = completed == id
                && frame.as_bytes().as_ptr() as usize == address
                && verify_chart(&frame, inverted);
            let _ = writeln!(
                serial,
                "RESULT id={} {outcome:?} address={address:#x} unchanged={valid} status={:?}",
                id.get(),
                client.status()
            );
            let _ = writeln!(
                serial,
                "APP scan_ticks={scan_ticks} render_rows={scan_rows} scan_max_gap_cycles={scan_max_gap} app_max_gap_cycles={app_max_gap}"
            );
            if let Some(summary) = summary {
                let _ = writeln!(serial, "SUMMARY {summary:?}");
            }
            if let Some(report) = report {
                let _ = writeln!(
                    serial,
                    "FAILURE {report}; truncated={}",
                    report.is_truncated()
                );
            }
            while let Some(event) = client.try_next_event() {
                let _ = writeln!(serial, "EVENT {event:?}");
            }
            let ok = valid
                && outcome == OperationOutcome::Ready
                && client.status() == DisplayStatus::Idle
                && scan_ticks >= 2
                && scan_max_gap != 0
                && (!render || scan_rows != 0);
            return (frame, ok);
        }
        // Sample at about 1 kHz when render work is cheaper; no shared lock
        // is held across rendering or this local-cycle wait.
        tick(now);
    }
}

fn app(mut serial: Uart<'static, Blocking>, layout: Layout) -> ! {
    let ptr = await_region();
    if ptr.is_null() {
        let _ = writeln!(serial, "FAIL: PRO rejected PSRAM capacity");
        panic!();
    }
    {
        // SAFETY: PRO initialized these exact disjoint ranges and published
        // exclusive ownership before REGION. All borrows end before the ACK.
        let first = unsafe { core::slice::from_raw_parts_mut(ptr, FRAME_BYTES) };
        let second =
            unsafe { core::slice::from_raw_parts_mut(ptr.add(layout.second), FRAME_BYTES) };
        if !verify_pattern(first, 0, 0x35) || !verify_pattern(second, 1, 0x35) {
            FAILED.store(true, Ordering::Release);
            let _ = writeln!(serial, "FAIL: APP initial memory verification");
            panic!();
        }
        write_pattern(first, 0, 0xa2);
        write_pattern(second, 1, 0xa2);
    }
    PEER_VERIFIED.store(true, Ordering::Release);
    while !READY.load(Ordering::Acquire) {
        if FAILED.load(Ordering::Acquire) {
            let _ = writeln!(serial, "FAIL: PRO return verification");
            panic!();
        }
        core::hint::spin_loop();
    }
    // SAFETY: PRO completed its second exclusive verification and released
    // ownership permanently via READY. The regions are disjoint, initialized,
    // cache-line aligned, and never borrowed again through raw pointers.
    let mut first =
        Framebuffer::new(unsafe { core::slice::from_raw_parts_mut(ptr, FRAME_BYTES) }).unwrap();
    let mut second = Framebuffer::new(unsafe {
        core::slice::from_raw_parts_mut(ptr.add(layout.second), FRAME_BYTES)
    })
    .unwrap();
    let _ = writeln!(
        serial,
        "PSRAM handoff passed: 4 MiB auto, layout={layout:?} first={:#x} second={:#x}",
        first.as_bytes().as_ptr() as usize,
        second.as_bytes().as_ptr() as usize
    );
    let client = DisplayClient::new(&DISPLAY);
    if !POWERED_BUILD {
        first = queued_roundtrip(&client, first, 0);
        second = queued_roundtrip(&client, second, 1);
        let _ = writeln!(
            serial,
            "PANEL-OFF cross-core queue/cancel passed; worker never polled"
        );
        // Keep both unique frame owners alive; no powered command in this ELF.
        core::hint::black_box((&first, &second));
        loop {
            core::hint::spin_loop();
        }
    }

    // Do not accept serial input queued before the boot handoff completed.
    while serial.read_ready() {
        let mut byte = [0];
        let _ = serial.read(&mut byte);
    }
    let _ = writeln!(
        serial,
        "EXPERIMENTAL: #103 qualification + separate operator authorization required"
    );
    let _ = writeln!(
        serial,
        "Commands: ARM REFRESH NORMAL IDLE | ARM REFRESH INVERT IDLE | ARM REFRESH NORMAL RENDER | ARM REFRESH INVERT RENDER"
    );
    let mut reader = LineReader::new();
    loop {
        let start = cycles();
        if let Some(command) = reader.poll(&mut serial) {
            let request = match command {
                b"ARM REFRESH NORMAL IDLE" => Some((false, false)),
                b"ARM REFRESH INVERT IDLE" => Some((true, false)),
                b"ARM REFRESH NORMAL RENDER" => Some((false, true)),
                b"ARM REFRESH INVERT RENDER" => Some((true, true)),
                _ => None,
            };
            if let Some((inverted, render)) = request {
                let (returned, ok) =
                    refresh(&mut serial, &client, first, &mut second, inverted, render);
                first = returned;
                if !ok {
                    let _ = writeln!(serial, "FAIL: terminal result; no more refreshes this boot");
                    core::hint::black_box((&first, &second));
                    loop {
                        core::hint::spin_loop();
                    }
                }
                // The next command uses the other physical frame. No copy;
                // LowHigh roles alternate, not only the favorable first case.
                core::mem::swap(&mut first, &mut second);
                // Discard queued serial input; each operation needs fresh arm.
                while serial.read_ready() {
                    let mut byte = [0];
                    let _ = serial.read(&mut byte);
                }
            } else {
                let _ = writeln!(serial, "Invalid command");
            }
        }
        tick(start);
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
    let revision = esp_hal::efuse::chip_revision();
    let _ = writeln!(
        serial,
        "Background experiment: powered_build={POWERED_BUILD}, revision={}.{}",
        revision.major, revision.minor
    );
    if revision.major != 3 || revision.minor != 1 {
        let _ = writeln!(serial, "FAIL: restricted to ESP32 v3.1");
        panic!();
    }
    let _ = writeln!(
        serial,
        "Select: INIT EVENODD SAME | INIT EVENODD SPLIT | INIT LOWHIGH SAME | INIT LOWHIGH SPLIT"
    );
    let delay = Delay::new();
    let mut reader = LineReader::new();
    let layout = loop {
        rtc.rwdt.feed();
        if let Some(line) = reader.poll(&mut serial) {
            if let Some(layout) = Layout::parse(line) {
                break layout;
            }
            let _ = writeln!(serial, "Invalid mapping/placement");
        }
        delay.delay_millis(1);
    };
    let mut board = Inkplate5V2::new(BoardResources {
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
    });
    let result = board.initialize();
    let _ = writeln!(serial, "Initialize: {result:?}; state={:?}", board.state());
    if result.is_err() {
        let _ = writeln!(serial, "FAIL: no worker; board retained");
        loop {
            rtc.rwdt.feed();
            delay.delay_millis(100);
        }
    }
    let mut worker = DisplayWorker::new(board, &DISPLAY).unwrap();
    rtc.rwdt.feed();

    let mut cpu_control = CpuControl::new(p.CPU_CTRL);
    // SAFETY: one startup per boot; the static stack is never otherwise
    // accessed. Keep the guard alive for the lifetime of the program.
    let stack = unsafe { &mut *(&raw mut APP_STACK) };
    // Only the blocking UART moves; the board/controller, clock and RTC WDT
    // stay exclusively on PRO. No UART interrupt is installed.
    let _guard = cpu_control
        .start_app_core(stack, move || app(serial, layout))
        .unwrap();
    if !wait_for(&STARTED) {
        FAILED.store(true, Ordering::Release);
        panic!();
    }
    let psram = Psram::new(
        p.PSRAM,
        PsramConfig {
            psram_vaddr_mode: layout.hal(),
            ..Default::default()
        },
    );
    let (ptr, capacity) = psram.raw_parts();
    if ptr.is_null()
        || capacity != CAPACITY
        || !(ptr as usize).is_multiple_of(32)
        || layout.second < FRAME_BYTES
        || !layout.second.is_multiple_of(32)
        || layout.second + FRAME_BYTES > capacity
    {
        FAILED.store(true, Ordering::Release);
        panic!();
    }
    {
        // SAFETY: exclusive PSRAM allocation, capacity/alignment checked;
        // the two disjoint ranges are fully initialized before publication.
        // PSRAM is memory, not DMA storage.
        let first = unsafe { core::slice::from_raw_parts_mut(ptr, FRAME_BYTES) };
        let second =
            unsafe { core::slice::from_raw_parts_mut(ptr.add(layout.second), FRAME_BYTES) };
        write_pattern(first, 0, 0x35);
        write_pattern(second, 1, 0x35);
    }
    REGION.store(ptr, Ordering::Release);
    if !wait_for(&PEER_VERIFIED) {
        FAILED.store(true, Ordering::Release);
        panic!();
    }
    {
        // SAFETY: APP relinquished both ranges before PEER_VERIFIED.
        // APP cannot acquire them again until READY is released.
        let first = unsafe { core::slice::from_raw_parts(ptr, FRAME_BYTES) };
        let second = unsafe { core::slice::from_raw_parts(ptr.add(layout.second), FRAME_BYTES) };
        if !verify_pattern(first, 0, 0xa2) || !verify_pattern(second, 1, 0xa2) {
            FAILED.store(true, Ordering::Release);
            panic!();
        }
    }
    READY.store(true, Ordering::Release);
    if !POWERED_BUILD {
        // Real zero-copy handoff through DisplayClient, but no worker poll,
        // no refresh, no bias. Only the two queued-cancel rounds are accepted.
        panel_off_owner(ptr as usize, layout);
        loop {
            rtc.rwdt.feed();
            delay.delay_millis(100);
        }
    }
    let mut wait = OwnerWait(Delay::new());
    let clock = SystemClock;
    let mut service = core::pin::pin!(worker.run(&mut wait, &clock));
    let mut cx = Context::from_waker(Waker::noop());
    loop {
        // Compile-time gate: in the panel-off build there is no poll of the
        // real worker, even if a command is queued. In the powered candidate
        // the sole owner drives all phases to completion independently of APP.
        assert!(matches!(service.as_mut().poll(&mut cx), Poll::Pending));
        // The blocking adapter never yields during an active operation.
        // Feed only after returning to the idle command wait, never from APP.
        rtc.rwdt.feed();
        delay.delay_millis(1);
    }
}
