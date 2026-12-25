# Optional defmt formatting (#109)

This is the offline, formatting-only slice of #109. No new BSP log sites,
no logger, allocator, transport, runtime, linker script or panic handler
is installed, and no HAL logging feature is selected. No hardware evidence
or powered logging authorization follows from compilation or host tests.

## Feature ownership and downstream use

- Default features remain empty. Enable `defmt` for `defmt::Format` on
  useful BSP state, error, async, wait and diagnostic/report values.
  It only enables the pinned optional defmt 1.1.1 dependency; neither
  ESP32 nor Embassy is implicitly selected. Hardware and runtime
  features remain independent.
- Native Format derives cover portable buffer errors, state, async
  events, waits and numerical reports. Detailed board errors retain
  nested primary/cleanup Debug evidence through Debug2Format, a
  cold-path text adapter. Completion/request errors never emit framebuffer
  bytes or take ownership; FailureReport encodes only the populated
  UTF-8 prefix and truncation flag.
- A downstream binary that actually emits a defmt record must itself
  select and qualify the global logger, encoding, linker metadata and
  transport; see the [defmt setup](https://defmt.ferrous-systems.com/setup).
  Formatting values is not an implicit log call. Do not format failures
  until required cleanup/containment has finished; Debug2Format is not
  a bounded-latency logger. The normal serial command/evidence output
  is unchanged. For example, in an application with an already qualified
  defmt transport, `defmt::info!("buffer error: {}", error)` can format
  a returned `BufferError` without inspecting the framebuffer.

## Why HAL diagnostics and the example are deferred

An earlier compile-only experiment in PR #111
([source 67d797d](https://github.com/marre/inkplate5v2-rs/tree/67d797da14bf0a611bf0c925616e8057e14dcdf5))
weakly forwarded `esp-hal?/defmt` and linked a separate esp-log 0.1.0,
single-core, panel-off UART0 smoke example. That experiment is preserved in
Git history for later work, not exposed by the formatting feature. Neither
the logger dependency, example nor its linker integration is shipped here.

Pinned source audit of the esp-hal-v1.3.0 release:

- [HAL Cargo features](https://github.com/esp-rs/esp-hal/blob/esp-hal-v1.3.0/esp-hal/Cargo.toml)
  couple `defmt` to diagnostic macros and several dependencies, not only
  Format implementations. [fmt.rs](https://github.com/esp-rs/esp-hal/blob/esp-hal-v1.3.0/esp-hal/src/fmt.rs)
  maps panic/assert/unwrap to defmt macros when selected. A log attempt
  can precede the core panic handler; retaining the existing handler alone
  does not establish fault-path equivalence. A log filter alone is not
  a qualification of panic/reentry behavior. Do not forward the feature
  implicitly, even for an already selected HAL.
- [Classic ESP32 PSRAM](https://github.com/esp-rs/esp-hal/blob/esp-hal-v1.3.0/esp-hal/src/psram/esp32.rs)
  contains initialization diagnostics; cache-sensitive code/data
  placement and early boot logger availability remain to be established.
  [DMA](https://github.com/esp-rs/esp-hal/blob/esp-hal-v1.3.0/esp-hal/src/dma/mod.rs)
  and [I2C](https://github.com/esp-rs/esp-hal/blob/esp-hal-v1.3.0/esp-hal/src/i2c/master/mod.rs)
  require call-path and timing audit before enabling any logs.
- In [esp-log 0.1.0 defmt.rs](https://github.com/esp-rs/esp-hal/blob/esp-hal-v1.3.0/esp-log/src/defmt.rs),
  Logger::acquire obtains an exclusive mutable reference to static
  Framer before [frame.rs](https://github.com/esp-rs/esp-hal/blob/esp-hal-v1.3.0/esp-log/src/frame.rs)
  enters its critical section. Its stated exclusivity argument therefore
  needs a reentry/multicore soundness review, not just a timing test.
  The critical section spans frame encoding and writer writes/flush;
  blocking UART and interrupt latency are not established safe in
  containment or timing-critical contexts. No backend adopted or fixed
  here. Keep HAL's deprecated esp-println and any independent UART
  writer out of the same transport. A typed UART TX writer does not
  by itself establish safe serialization.
- The previous experiment dropped early HAL logs before installing an
  application UART writer after successful checked standby. It cannot
  prove early initialization, panic-path or ISR logging safe.
- Do not enable esp-rtos/Embassy logging features automatically;
  esp-rtos defmt forwarding and scheduler/timer/interrupt diagnostics
  need separate review. No runtime is selected by this BSP feature.

## Reproducible offline checks

Host (trait checks do not emit log frames):

```sh
cargo +stable test --lib --tests --features defmt
cargo +stable test --lib --tests --features defmt,diagnostics
cargo +stable clippy --lib --tests --features defmt,diagnostics -- -D warnings
```

ESP32 (after sourcing export-esp.sh):

```sh
cargo +esp check --lib --features esp32,defmt --target xtensa-esp32-none-elf -Zbuild-std=core
cargo +esp check --lib --features embassy,diagnostics,defmt --target xtensa-esp32-none-elf -Zbuild-std=core
cargo +esp build --release --example demo --features demo,defmt --target xtensa-esp32-none-elf -Zbuild-std=core
cargo +esp build --release --example embassy_async_demo --features embassy,defmt --target xtensa-esp32-none-elf -Zbuild-std=core
```

The example links above test that formatting alone imposes no logger
or linker setup; the examples do not emit defmt records. CI also checks
the portable and ESP32 dependency trees for absence of unwanted target,
runtime, HAL-defmt and esp-log dependencies/features. Feature unification
by a downstream application can enable them independently; that is not
covered by this qualification. Compilation is not a timing equivalence
measurement.

## Remaining #109 work (not completed by this slice)

- Resolve backend soundness/reentrancy and UART serialization first;
  retain independent watchdog, bounded cleanup, startup order and
  one owner. Establish HAL panic/assert paths, ISR/cache-sensitive
  safety and early log behavior. Avoid any new BSP log sites until
  a bounded safe emission point is proven. Preserve the existing
  HIL/text evidence contract (#110).
- Define a distinct application-controlled, explicitly panel-off
  experiment only after source review. Reproduce the earlier prototype
  from its referenced commit if useful; do not activate it by enabling
  plain formatting. Keep ordinary text examples available.
- Demonstrate compile-time DEFMT_LOG filters and decode real bytes with
  the exact unstripped ELF, compatible espflash framing/decoder, source,
  lockfile, toolchain and hashes. Compare equivalent feature-off/on
  filtered/enabled release section/flash and static RAM sizes; measure
  stack, timing, watchdog and logic-only scan pulse counts/margins.
- No flashing, scan, live UART or panel power in this offline slice.
  Use fresh-boot/isolation and separate explicit operator authorization
  for staged device evidence. No powered logging until the safety audit
  and panel-off evidence justify it; multicore qualification is gated
  by #103. Reset does not establish external panel shutdown.
