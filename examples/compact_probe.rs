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
    PgoodInterruptResources, producer_benchmark,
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

    let psram = Psram::new(
        p.PSRAM,
        PsramConfig {
            psram_vaddr_mode: PsramVaddrMode::Normal,
            ..Default::default()
        },
    );
    let (ptr, capacity) = psram.raw_parts();
    let _ = writeln!(serial, "PSRAM capacity: {capacity} bytes; mode Normal");
    if ptr.is_null() || capacity < FRAME_BYTES {
        let _ = writeln!(serial, "ERROR: insufficient PSRAM");
        loop {
            rtc.rwdt.feed();
            delay.delay_millis(100);
        }
    }
    // SAFETY: capacity checked above. This program exclusively owns PSRAM,
    // installs no allocator and uses only this checked region for the image.
    let region: &'static mut [u8] = unsafe { core::slice::from_raw_parts_mut(ptr, FRAME_BYTES) };
    for mask in [0x55, 0xaa] {
        if !probe(region, mask) {
            let _ = writeln!(serial, "PSRAM probe failed: mask {mask}");
            loop {
                rtc.rwdt.feed();
                delay.delay_millis(100);
            }
        }
        let _ = writeln!(
            serial,
            "PSRAM probe passed: {} bytes, mask {mask}, APP=false",
            FRAME_BYTES
        );
    }
    let mut fb = Framebuffer::new(region).unwrap();
    pattern::draw(&mut fb, false);
    let _ = writeln!(serial, "Chart drawn (normal); board Idle; no panel power");

    while serial.read_ready() {
        let mut byte = [0];
        let _ = serial.read(&mut byte);
    }
    let _ = writeln!(serial, "Commands: STATUS | BENCH COMPACT");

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
                    match command {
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
