# Classic ESP32 HAL defmt: application-side compile-only qualification

Refs #109; depends on the formatting-only slice of #111. None of this
enables HAL logging in the BSP, installs a logger, or produces an executable
for the external probe. It does not qualify a logger or authorize flashing.

## What survives from the previous logging experiment

The separate application could select its own pinned HAL feature, while the
BSP's `defmt` feature remains value formatting only. Pinned compatible
dependencies and existing diagnostic types are useful. The prior esp-log
UART0 smoke example, linker glue, broad HAL forwarding and early/PSRAM
log filter builds are **not** carried forward: linking is not evidence that
the logger is sound or safe during panic, IRQ, cache changes or scan.

The original prototype is archived at
[67d797da](https://github.com/marre/inkplate5v2-rs/tree/67d797da14bf0a611bf0c925616e8057e14dcdf5).
Its relevant source observations are preserved in [logging](logging.md).

## Repeatable offline checks

`tools/defmt-hal-probe` is a private, library-only fixture, not a BSP
feature, executable, application example or logger. Its manifest explicitly
requests the same pinned classic ESP32 HAL plus its defmt feature and
the BSP formatting option. Cargo unifies HAL features in that fixture
only. Type-check actual HAL PSRAM configuration/address mode, DMA/I2C
errors and BSP state, nested failure and recovery types in the same graph.
No log macro is executed or linked; the fixture introduces no unsafe code,
peripheral access or global handler.

```sh
DEFMT_LOG=off CARGO_TARGET_DIR=target/defmt-hal-probe cargo +esp check \
  --manifest-path tools/defmt-hal-probe/Cargo.toml --lib \
  --target xtensa-esp32-none-elf -Zbuild-std=core
```

CI checks the resolved graph contains HAL defmt and no esp-log,
esp-println or esp-rtos from this probe. This is separate from the
normal BSP's negative feature-isolation gate. The fixture has its own
resolved lock; capture the lock and exact toolchain if reproducing
the result. This check is not a trace/filter/decoder demonstration.

The existing ordinary release demo builds (same source/workload, formatting
off/on, no logger) now emit both ELFs' SHA-256, Cargo.lock hash, and readelf
segment/section listings before subsequent builds overwrite the file.
Compare loadable segments and relevant allocated sections; debug/defmt
metadata may change disk size without changing the flashed image.
Do not equate reported section size with stack high-water or execution
time. These are baseline static measurements only. No powered/logging
variant is built by this slice; do not flash an ELF from CI.

## Go/no-go for an eventual logger

These are source-derived risks, not measured hardware failures:

- [HAL fmt.rs](https://github.com/esp-rs/esp-hal/blob/esp-hal-v1.3.0/esp-hal/src/fmt.rs#L7-L170)
  routes assert and panic through defmt when selected;
  [unwrap](https://github.com/esp-rs/esp-hal/blob/esp-hal-v1.3.0/esp-hal/src/fmt.rs#L264-L280)
  likewise. Filtering ordinary diagnostics or retaining the old core
  panic handler does not prove panic-path liveness.
- The [IRAM PSRAM init](https://github.com/esp-rs/esp-hal/blob/esp-hal-v1.3.0/esp-hal/src/psram/esp32.rs#L349-L438)
  can panic for unsupported chip/pin branches and emits diagnostics;
  [mapping/cache configuration](https://github.com/esp-rs/esp-hal/blob/esp-hal-v1.3.0/esp-hal/src/psram/esp32.rs#L499-L537)
  includes info calls. These are not necessarily cache-off at every
  site: determine exact cache state, placement and transitive calls
  before enabling a transport here. Drop early records safely if needed.
- [DMA RX](https://github.com/esp-rs/esp-hal/blob/esp-hal-v1.3.0/esp-hal/src/dma/mod.rs#L1155-L1156)
  and [DMA TX](https://github.com/esp-rs/esp-hal/blob/esp-hal-v1.3.0/esp-hal/src/dma/mod.rs#L1427-L1428)
  preparation have debug/trace calls, including a descriptor read.
  No broad filters in timing-critical paths. A complete I2C, ISR and
  scheduler/call-graph audit remains required.
- [esp-log defmt](https://github.com/esp-rs/esp-hal/blob/esp-hal-v1.3.0/esp-log/src/defmt.rs#L25-L57)
  creates the mutable static Framer reference before
  [Framer::acquire](https://github.com/esp-rs/esp-hal/blob/esp-hal-v1.3.0/esp-log/src/frame.rs#L43-L84)
  obtains the critical section. Review this exclusivity contract
  before relying on reentry or multicore. Its
  [erased writer](https://github.com/esp-rs/esp-hal/blob/esp-hal-v1.3.0/esp-log/src/lib.rs#L101-L116)
  calls write_all/flush and drops their errors, so a safe, bounded failure
  path cannot be inferred. Its panic takeover assumes the interrupted
  writer never resumes. Such a backend has not been adopted here.

The next device-specific implementation needs a demonstrably sound
application-owned backend (or a qualified upstream fix), single UART0
ownership with parser/decoder separation, bounded/nonblocking behavior
on failure, and no new logging from containment, powered scan, DMA/PGOOD
ISR or cache-disabled code. Prove these from source and exact ELF before
creating a separate explicit panel-off logger fixture. Then use operator
authorization and a fresh isolated boot to qualify actual filtering,
decode, watchdog, stack and timings. Keep #109 open; multicore logging
depends on #103 and powered qualification is separate. Neither an ordinary
demo static comparison nor the compile-only HAL probe is hardware evidence.

## Static comparison after #123 and #125

Built the two ordinary demo variants above at merge tree
`2dddc56916ab07697b4a6e2547743b2f18590b18` (main `a09b7f6`, forward word
encoder, release opt-level 2, rustc +esp 1.100.0-nightly 860c29730).
SHA-256 identities for this local run follow.

| File | SHA-256 |
| --- | --- |
| Shared Cargo.lock | `6a71a8190ec31d7e96d5e3431cc7d50d7152b69370185660100f53b276db2be4` |
| demo | `a2eb2c16183170d22a18ffcdd8a6e89cf2f10d3669ef1d4abb815d15ab246011` |
| demo,defmt | `44d3d62d43ab933ea3b4e7f967db5440e7d9b4f4a780c4c697bec15984d917bf` |

At 0x3f400020 the LOAD file and memory sizes went from 0x3530 to
0x352e (.rodata 0x3430 to 0x342c, plus two bytes of .defmt.end).
The remaining LOAD addresses and file/memory sizes were identical.

| Address | File bytes (hex) | Memory bytes (hex) |
| --- | --- | --- |
| 0x3ffb0000 | 6d0 | 30000 |
| 0x40080000 | 400 | 400 |
| 0x40080400 | 4f0c | 4f0c |
| 0x400d0020 | 3384f | 3384f |

These sizes apply only to these ELFs. No backend, device, timing or
stack qualification is implied.
