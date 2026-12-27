# inkplate5v2-rs

Native `no_std` Rust board support package (BSP) for the Soldered Inkplate 5 Gen 2, built on esp-hal 1.3.0 and embedded-graphics-core. The supported target is the classic ESP32 WROVER-E with the ED052TC4 1280 x 720, eight-shade panel.

See [Inkpanel](apps/inkpanel/README.md) for the separate experimental HTTPS image display application, offline builds and USB configuration.

**Status: pre-1.0, single-board bring-up.** The explicit 16-bit I2S1 DMA
full-grayscale refresh path is implemented and has been exercised on one
physical board (ESP32 revision v3.1, Normal single-core 40 MHz PSRAM, LUT4).
The operator visually accepted the exact tested simple-IRQ normal-path source
`590b88d`; that is normal-path optical acceptance only, not analog or
powered-fault qualification. Final consolidated source/ELF `3e5b475` was
staged and powered-verified separately without a new visual observation.
Physical timing, analog rails, XSTL datasheet compliance, temperature/
endurance and application coexistence remain unverified. The dependency is
migrated to esp-hal 1.3.0 (WDT-3.15 cache-livelock workaround linked); the
panel-off fixture, logic-only checks, powered POLLED/IRQ A/B and ordinary
normal/invert/repeat pass on exact ELFs `2dd21be1`/`d4d71723`; the operator
visually confirmed the powered normal and inverted output. The separate
multicore qualification remains pending, so no multicore mode is supported.
The async worker (#105, source `53484bc`) also passed powered normal/invert/
repeat at about 2.297 s with 654 ms of async wait availability; the operator
reported that the device still looks good on 2026-12-21. This is qualitative
visual acceptance, not an additional hash-identified optical test. See
[async evidence](docs/evidence/async-display/README.md). This is not a
release-qualified or electrically qualified driver.
History and results are recorded in [HISTORY.md](HISTORY.md),
[simple-IRQ evidence](docs/evidence/simple-irq-scan/README.md),
[integration evidence](docs/evidence/integration/README.md) and the
[esp-hal 1.3.0 migration record](docs/evidence/esp-hal-1.3-migration/README.md).

## Features

- Caller-owned 1280 x 720 Gray4 `Framebuffer`/`Frame` and embedded-graphics draw target, with no allocator.
- Blocking full grayscale refresh (48 cleaning frames, 9 image phases, 1 park frame) using one explicit 16-bit I2S1 DMA stream and the validated MIT-derived waveform.
- Automatic checked logic/bias ramp, verified vertical CKV/SPV sequence, ordered shutdown and explicit recovery. Supplying optional IRQ resources selects the supported normal path: cached one-write SPV transitions with bounded IRQ checkpoints, one final full audit and verified shutdown. Omitting them retains the validated polled path with full frame-boundary checks and six-transaction SPV; the recorded IRQ shadow is diagnostics-only. Deferred expander-POR/non-PGOOD detection bounds are documented in [PGOOD supervision](docs/pgood-supervision.md); no in-scan heartbeat and no hardware-interlock claim.
- `PgoodInterruptResources` explicitly transfers `IO_MUX` + `GPIO34` (JP6/INT) and one shared GPIO interrupt handler with a bounded IRAM sticky ISR, armed before OE and disarmed before shutdown; omitting the tokens leaves GPIO34 and the dispatcher with the application. The 500 ms dwell remains.
- Repeatable refreshes on the same board instance: each verified refresh returns Idle and reuses persistent internal DMA storage; any fault is latched Faulted and never retried.
- A safe ordinary example (`demo`), optional `diagnostics` mode for routed logic-only checks and timing profiles, an opt-in `embassy` compatibility example (`embassy_demo`) using the pinned esp-rtos/Embassy runtime around the unchanged synchronous driver, and an opt-in async display example (`embassy_async_demo`) using the runtime-independent worker/client API with exclusive framebuffer ownership, wait-phase yielding and cancellation rules.

Battery, SD, RTC, expansion GPIO, partial refresh, async scan engine/power APIs inside scan, other panels and other boards are out of scope. The opt-in `embassy` feature demonstrates single-core runtime integration; scan and short startup waits remain synchronous and other executor tasks run during ramp/shutdown waits. Networking, scheduling, PSRAM allocation and watchdog supervision stay with the application.

## Quick start

Enable the target feature `esp32` for the board API. The example application supplies typed peripheral tokens, allocates its PSRAM framebuffer and configures an independent watchdog; the BSP owns the I2S1/DMA peripherals, board I2C/expander/PMIC and its internal static DMA arena/descriptors. Use an independent reset supervisor such as the RTC WDT; do not use the TIMG1 watchdog when esp-hal's cache-livelock workaround can run (PSRAM mapped and APP core running), because the HAL then owns TIMG1 and level-4 CPU interrupt 24.

```rust,ignore
let p = esp_hal::init(esp_hal::Config::default());
let resources = BoardResources {
    i2c: p.I2C0, sda: p.GPIO21, scl: p.GPIO22,
    i2s: p.I2S1, dma_channel: p.DMA_I2S1,
    cl: p.GPIO0, le: p.GPIO2, ckv: p.GPIO32, sph: p.GPIO33,
    d0: p.GPIO4, d1: p.GPIO5, d2: p.GPIO18, d3: p.GPIO19,
    d4: p.GPIO23, d5: p.GPIO25, d6: p.GPIO26, d7: p.GPIO27,
    pgood_interrupt: Some(PgoodInterruptResources { io_mux: p.IO_MUX, pin: p.GPIO34 }),
};
let mut board = Inkplate5V2::new(resources);
board.initialize()?;                    // inert preflight and checked standby
let mut storage = unsafe { core::slice::from_raw_parts_mut(psram_ptr, FRAME_BYTES) };
let mut fb = Framebuffer::new(storage)?; // draw with embedded-graphics
board.display().refresh(fb.as_frame())?; // full refresh and verified shutdown
```

`Display::refresh` returns once digital shutdown is verified and the board is Idle, ready for another refresh. Failures retain primary and cleanup evidence (via `Debug`) in `RefreshFailure`, leave the board Faulted and cannot be retried until reset. `board.display().recover()` attempts explicit containment without rearming.

## Build

Host checks (portable library, no ESP32 toolchain required):

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo test --lib --tests --features diagnostics
```

Target library and examples (requires the Xtensa Rust toolchain; see [development](docs/development.md)):

```sh
cargo +esp check --lib --features esp32 --target xtensa-esp32-none-elf -Zbuild-std=core
cargo +esp build --release --example demo --features demo --target xtensa-esp32-none-elf -Zbuild-std=core
cargo +esp build --release --example demo --features diagnostics --target xtensa-esp32-none-elf -Zbuild-std=core
cargo +esp build --release --example embassy_demo --features embassy --target xtensa-esp32-none-elf -Zbuild-std=core
cargo +esp build --release --example embassy_async_demo --features embassy --target xtensa-esp32-none-elf -Zbuild-std=core
```

The example boots inert (no panel refresh), performs checked standby and a PSRAM probe, and accepts explicit serial commands. Confirm flash backup/ROM recovery and obtain separate hardware authorization before any powered stage. See [demo](docs/demo.md) and [testing](docs/testing.md) for the staged procedure, commands and evidence.

## Application support

- [Configuration storage crate](crates/config-storage/README.md): reusable application-owned settings, independent of the BSP.
- [Config-demo firmware](apps/config-demo/README.md): opt-in panel-off storage and partition verification binaries. See the existing hardware evidence and qualification gates before flashing.

## Documentation

- [Engineering history and performance progression](HISTORY.md)
- [API contract](docs/api.md) and [architecture](docs/architecture.md)
- [Demo firmware and serial commands](docs/demo.md)
- [Embassy compatibility example and runtime ownership](docs/embassy.md)
- [Shared resumable power lifecycle](docs/resumable-lifecycle.md)
- [Cancellation-safe async display API](docs/async-display.md)
- [Testing, hardware gates and evidence](docs/testing.md)
- [Performance measurements](docs/performance.md)
- [Board resources and electrical constraints](docs/board-resources.md)
- [PGOOD supervision, ownership and fault matrix](docs/pgood-supervision.md)
- [Panel timing contract and XSTL limitation](docs/panel-timing.md)
- [Provenance and licensing](docs/provenance.md)
- [Final integration evidence](docs/evidence/integration/README.md)
- [Expertimental history archive](docs/archive.md)

## License

Apache-2.0. The imported MIT waveform notice is retained under [LICENSES](LICENSES). See [LICENSE](LICENSE), [CONTRIBUTING.md](CONTRIBUTING.md) and [provenance](docs/provenance.md).
