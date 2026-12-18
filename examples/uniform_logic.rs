// SPDX-License-Identifier: Apache-2.0
#![no_std]
#![no_main]

use core::{fmt::Write, panic::PanicInfo};
use esp_hal::{
    clock::CpuClock,
    delay::Delay,
    dma_tx_buffer, main,
    time::{Duration, Instant},
    timer::timg::{MwdtStage, TimerGroup},
    uart::{Config, Uart},
};
use inkplate5v2::{BoardResources, BoardState, DMA_ROW_BYTES, Inkplate5V2, PadCounters};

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
    let mut watchdog = TimerGroup::new(p.TIMG1).wdt;
    watchdog.set_timeout(MwdtStage::Stage0, Duration::from_secs(30));
    watchdog.enable();
    watchdog.feed();
    let mut serial = Uart::new(p.UART0, Config::default().with_baudrate(115_200))
        .unwrap()
        .with_tx(p.GPIO1)
        .with_rx(p.GPIO3);
    let delay = Delay::new();
    let _ = writeln!(
        serial,
        "Inkplate 5 Gen 2 explicit uniform logic qualification: no automatic refresh"
    );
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
    let mut board = Inkplate5V2::new(resources);
    let result = board.initialize();
    let _ = writeln!(serial, "Initialize: {result:?}; state={:?}", board.state());
    watchdog.feed();
    if result.is_err() {
        let _ = writeln!(
            serial,
            "Preflight failed. Do not arm; inspect power and logs."
        );
        loop {
            watchdog.feed();
            delay.delay_millis(100);
        }
    }
    let mut counters = PadCounters::new(
        p.PCNT0_UNIT0,
        p.PCNT0_UNIT1,
        p.PCNT0_UNIT2,
        p.PCNT0_UNIT3,
        p.PCNT0_UNIT4,
    );
    let _ = writeln!(
        serial,
        "Commands: STATUS | RECOVER | ARM UNIFORM 1 | ARM UNIFORM 2 | ARM UNIFORM 2 AA | ARM UNIFORM 2 REPEAT | ARM UNIFORM 3 | ARM UNIFORM 4 | ARM UNIFORM 8 | ARM UNIFORM 16 | ARM UNIFORM 32 | ARM UNIFORM 720 | ARM SESSION 2 | ARM SESSION 8 | ARM SESSION 49"
    );
    let _ = writeln!(
        serial,
        "Logic-only rows; bias/OE/GMODE/SPV never requested. One arm per boot; reset required."
    );
    let mut line = [0u8; 32];
    let mut len = 0;
    let mut overflow = false;
    loop {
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
                            let verified = result
                                .as_ref()
                                .is_some_and(|outcome| outcome.digital_shutdown_verified());
                            let _ = writeln!(serial, "Recovery: {result:?}");
                            let _ = writeln!(serial, "Digital shutdown verified: {verified}");
                        }
                        command
                            if board.state() == BoardState::Idle
                                && matches!(
                                    command,
                                    b"ARM UNIFORM 1"
                                        | b"ARM UNIFORM 2"
                                        | b"ARM UNIFORM 2 AA"
                                        | b"ARM UNIFORM 2 REPEAT"
                                        | b"ARM UNIFORM 3"
                                        | b"ARM UNIFORM 4"
                                        | b"ARM UNIFORM 8"
                                        | b"ARM UNIFORM 16"
                                        | b"ARM UNIFORM 32"
                                        | b"ARM UNIFORM 720"
                                        | b"ARM SESSION 2"
                                        | b"ARM SESSION 8"
                                        | b"ARM SESSION 49"
                                ) =>
                        {
                            watchdog.feed();
                            let session = matches!(
                                command,
                                b"ARM SESSION 2" | b"ARM SESSION 8" | b"ARM SESSION 49"
                            );
                            let chains = match command {
                                b"ARM SESSION 2" => 2,
                                b"ARM SESSION 8" => 8,
                                b"ARM SESSION 49" => 49,
                                _ => 0,
                            };
                            let rows = match command {
                                b"ARM UNIFORM 1" => 1,
                                b"ARM UNIFORM 2"
                                | b"ARM UNIFORM 2 AA"
                                | b"ARM UNIFORM 2 REPEAT" => 2,
                                b"ARM UNIFORM 3" => 3,
                                b"ARM UNIFORM 4" => 4,
                                b"ARM UNIFORM 8" => 8,
                                b"ARM UNIFORM 16" => 16,
                                b"ARM UNIFORM 32" => 32,
                                _ => 720,
                            };
                            if session {
                                let _ = writeln!(serial, "Uniform session start: chains={chains}");
                            } else {
                                let _ = writeln!(serial, "Uniform logic start: rows={rows}");
                            }
                            let repeat = command == b"ARM UNIFORM 2 REPEAT";
                            let control = repeat || command == b"ARM UNIFORM 2 AA";
                            if control {
                                let _ = writeln!(
                                    serial,
                                    "Pair control: 0xaa / 0xaa, repeat_address={repeat}"
                                );
                            }
                            let start = Instant::now();
                            if session {
                                let result = board.display().uniform_session(chains, &mut counters);
                                let elapsed_us = start.elapsed().as_micros();
                                let _ = writeln!(
                                    serial,
                                    "Uniform session: {result:?}; state={:?}; operation_us={elapsed_us}",
                                    board.state()
                                );
                            } else {
                                let result = if control {
                                    board.display().uniform_pair_control(repeat, &mut counters)
                                } else {
                                    board.display().uniform_logic(rows, &mut counters)
                                };
                                let elapsed_us = start.elapsed().as_micros();
                                let _ = writeln!(
                                    serial,
                                    "Uniform logic: {result:?}; state={:?}; operation_us={elapsed_us}",
                                    board.state()
                                );
                            }
                            if let Some(progress) = counters.uniform_progress() {
                                let _ = writeln!(serial, "Chain progress: {progress:?}");
                            }
                            while serial.read_ready() {
                                let _ = serial.read(&mut byte);
                            }
                        }
                        _ => {
                            let _ = writeln!(
                                serial,
                                "Rejected: check command, Idle state and one-shot reset requirement"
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
