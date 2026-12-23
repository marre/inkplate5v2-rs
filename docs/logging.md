# Optional defmt diagnostics (#109)

Status: experimental, compile/qualification work in progress. No new BSP
log sites, no hardware authorization, no production or powered logging
qualification. The existing text demos and evidence format are unchanged.

## Feature ownership

- The default crate remains allocator-free, no_std, runtime- and
  logger-independent. Enable `defmt` for portable diagnostic formatting.
  It weakly forwards `esp-hal?/defmt`; it does not select ESP32 or Embassy.
- Native Format derives cover state, portable buffer errors, async status,
  events, waits and numerical reports. Detailed board errors and recovery
  reports retain their full existing nested Debug evidence through
  Debug2Format; this is a cold-path text adapter, not compressed structured
  encoding of every internal field. Completion/request errors never emit
  framebuffer bytes or take ownership; FailureReport encodes only the
  populated UTF-8 prefix and truncation flag.
- A downstream ESP32 binary with `esp32,defmt` must select its own global
  logger and link defmt.x (with the existing linkall.x). It must own the
  transport, initialize it, and qualify its safety. The BSP installs neither
  a logger nor a panic handler. HAL log-04 and defmt are mutually exclusive.
- `defmt-demo` is an application-only opt-in for the separate defmt_demo
  example. Do not combine defmt with the existing command-driven examples:
  they intentionally have no defmt logger/linker setup. The logging example
  is not a replacement regression harness, accepts no commands and cannot
  request panel bias. Building it with embassy/diagnostics selected checks
  feature compatibility but does not start the Embassy scheduler.

## Transport decision and safety audit

The pinned HAL release includes esp-println 0.19.0 (deprecated) and
esp-log 0.1.0 (replacement). The former writes UART0 through ROM routines;
its framed logger and printer share their own lock, not the existing
esp-hal Uart driver's ownership/serialization. Do not use both writers.
The latter creates a typed esp-hal UART0 TX on GPIO1 at 115200 baud,
installs it in application static storage, and uses an espflash-compatible
rzCOBS frame prefix and metadata. Use it only in this isolated experiment.
There is no second transmitter, RX driver or command parser. The ordinary
demo remains the alternative for serial regression and powered tests.

The smoke example installs the logger only after successful checked
board initialization and standby. It retains the RTC watchdog and existing
non-logging panic policy. No log is intentionally emitted from the BSP
or during containment. Early HAL initialization and preflight diagnostics
are dropped because no writer has been installed. A failed preflight
remains terminal and cannot enter the logging stage. Keep the APP core
stopped. The backend holds a critical section across framing and blocking
UART writes/flush; it is not bounded fault containment, is not suitable
for timing-critical paths, and its reentry/multicore soundness and latency
are not established. HAL high-priority/cache-sensitive contexts need
separate audit. Do not use a broad trace/debug filter on hardware.

Initial pinned-source audit (esp-hal-v1.3.0):
- [Classic ESP32 PSRAM](https://github.com/esp-rs/esp-hal/blob/esp-hal-v1.3.0/esp-hal/src/psram/esp32.rs)
  logs detected size, pins, dummy clocks, virtual mapping and flash ID.
  Some sites are within low-level initialization; whether the logger and
  all called code/data are safe across cache changes remains to be verified
  before enabling those sites on a device.
- [DMA](https://github.com/esp-rs/esp-hal/blob/esp-hal-v1.3.0/esp-hal/src/dma/mod.rs)
  emits debug/trace during RX/TX preparation (including descriptor details).
  Do not enable these levels in scan or fault handling. Absence of BSP log
  calls does not prove absence of HAL log calls in powered paths.
- [HAL I2C master module](https://github.com/esp-rs/esp-hal/blob/esp-hal-v1.3.0/esp-hal/src/i2c/master/mod.rs)
  has formatting support; a full call-graph/panic/ISR audit is still needed.
- [esp-log source](https://github.com/esp-rs/esp-hal/tree/esp-hal-v1.3.0/esp-log)
  and [esp-println source](https://github.com/esp-rs/esp-hal/tree/esp-hal-v1.3.0/esp-println)
  (MIT OR Apache-2.0) are dependency/API references, not copied code.
- esp-rtos 0.5.0 has a defmt feature forwarding to esp-hal; Embassy
  executor/time also have optional logging features. Do not forward them
  automatically: scheduler/timer/interrupt logging changes execution and
  requires a separate audit. The BSP's optional formatting does not select
  or replace any runtime or executor platform.

## Build and evidence

Host (no logger needed; trait-bound checks do not emit log frames):

```sh
cargo +stable test --lib --tests --features defmt
cargo +stable test --lib --tests --features defmt,diagnostics
cargo +stable clippy --lib --tests --features defmt,diagnostics -- -D warnings
```

ESP32 (after sourcing export-esp.sh):

```sh
DEFMT_LOG=off cargo +esp check --lib --features esp32,defmt --target xtensa-esp32-none-elf -Zbuild-std=core
DEFMT_LOG=off cargo +esp check --lib --features embassy,diagnostics,defmt --target xtensa-esp32-none-elf -Zbuild-std=core
DEFMT_LOG=off cargo +esp build --release --example defmt_demo --features defmt-demo --target xtensa-esp32-none-elf -Zbuild-std=core
```

For offline linking/filtering comparison, build again with:
```sh
DEFMT_LOG=off,defmt_demo=info,esp_hal::psram=info cargo +esp build --release --example defmt_demo --features defmt-demo --target xtensa-esp32-none-elf -Zbuild-std=core
```

The latter filter is a **compile-only candidate** until cache-state audit
and separate panel-off authorization. Start with `off` on hardware.
DEFMT_LOG is compile-time; changing the monitor cannot enable removed
records. Scope any later increase to specific approved modules.

Archive each unstripped ELF separately before rebuilding, with exact
commit, Cargo.lock, toolchain, DEFMT_LOG, cargo tree -e features and
sha256sum. Use readelf -SW and espflash image/size tooling for flash
loadable sections and internal RAM; debug/defmt metadata is not flashed.
Once approved for a specific ELF and filter, flash and monitor that
same ELF, not a rebuilt or stripped copy:

```sh
espflash flash --monitor target/xtensa-esp32-none-elf/release/examples/defmt_demo
```

espflash selects defmt-espflash from the ELF metadata; use a release with
support for the resolved defmt wire format. ROM boot text can coexist with
framed records but plain serial capture is not decoded evidence. The
existing machine-readable text regression harness must use the ordinary
examples without logging features. See the [defmt setup](https://defmt.ferrous-systems.com/setup)
and [filtering](https://defmt.ferrous-systems.com/filtering) documentation.

## Remaining qualification

- Compare equivalent off/filtered/enabled firmware builds (not different
  workloads), flash image sizes and static internal RAM; measure stack
  high-water and startup/logic-only timing. CI's section listings for
  filtered vs info smoke are only an initial static comparison.
- Establish exact-head CI and Codex review; verify actual filter and
  decoder output with archived ELF. Audit PSRAM cache-off, HAL panic
  macros, DMA, I2C, ISR and scheduler call paths before enabling logs.
- Only after the usual fresh boot/isolation and explicit authorization,
  check inert startup, logic-only pulse counts/margins and watchdog
  behavior on equivalent firmware. No powered logging until the safety
  audit and panel-off evidence justify it. Powered normal/invert/repeat,
  fault/recovery and multicore checks (gated by #103) remain outstanding.
- The smoke example has no scan or fault injection and does not qualify
  a powered logging build. Reset is not proof of external panel shutdown.
