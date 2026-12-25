# ROM performance and Xtensa diagnostic opportunities

Status: investigation plan, not measured performance or a proposed change to
the supported scan engine. Target: classic ESP32 WROVER-E, esp-hal 1.3.0.
The primary application acquires data over Wi-Fi, quiesces radio activity,
refreshes, verifies shutdown and enters deep sleep (#86). Concurrent radio
operation is optional.

## Why investigate

The current single-core IRQ path has already approached the vendor scan
cadence. The #100 device baseline was about 1.492 s scan / 2.285–2.292 s
full refresh, with a 1,911 us producer window, 2,120 us slot cadence and
248–249 us minimum producer margin. See
[testing](testing.md) and [performance](performance.md).
Faster encoding/copying may primarily increase deadline headroom rather
than shorten a fixed-rate scan. Do not equate a microbenchmark win with
a faster full refresh, or reduce mandatory shutdown dwell to claim a gain.

## Separate the three investigation tracks

- **esp-rom-sys — potential performance improvement:** verify the actual
  classic ESP32 ROM exports, compare against existing Rust/compiler and HAL
  implementations, and measure only plausible candidates.
- **xtensa-lx — diagnostics and maintainability:** the crate is maintained
  in the esp-hal monorepo (the old standalone repository is archived).
  esp-hal 1.3.0 already uses xtensa-lx 0.13-compatible infrastructure.
  The crate provides low-level CPU register/instruction wrappers, not
  accelerated copying, SIMD or image encoding. Review existing CPU-specific
  assembly for equivalence to maintained wrappers, especially CCOUNT, core
  identification and stack/program-counter access for diagnostics (#112).
  Prefer documented public HAL interfaces, then existing correct local
  helpers; consider a direct dependency only for a demonstrated gap.
  Do not depend on hidden HAL reexports. Inspect generated assembly and
  IRAM placement before replacing a helper; an identical instruction is
  not a performance improvement. Leave interrupt, timer-compare, stack
  modification and startup/exception ownership with HAL/runtime.
- **Encoder code generation — independent optimization:** inspect Rust/LLVM
  output and benchmark isolated packing candidates only if measurements
  identify a remaining bottleneck. Do not attribute these improvements to
  xtensa-lx.

## Candidate inventory

| Candidate | Potential value | First check |
| --- | --- | --- |
| ROM memory copy/fill routines | Improve detached frame staging, repeated patterns or internal DMA slot preparation | Verify actual ESP32 ROM symbols and ABI in resolved esp-rom-sys/ESP-IDF link inputs; compare with the compiler's existing copy/fill lowering |
| Xtensa cycle counter | Precise diagnostics and maintained wrapper; not an assumed speedup | Prefer existing HAL/public helper, compare emitted instructions and measurement overhead |
| CPU/core identification | Replace local architecture-specific unsafe code when equivalent | Check HAL interfaces first, then xtensa-lx processor ID semantics and generated code |
| Existing barriers (independent audit) | Preserve DMA publication and ordering correctness | Audit compiler vs hardware ordering; do not assume xtensa-lx provides a replacement |
| Rust/compiler packing (independent of either crate) | Reduce instructions per pixel for the LUT encoder | Inspect current optimized assembly, then evaluate small isolated alternatives only if an actual bottleneck remains |
| ROM CRC/checksum | Potentially speed detached test/evidence integrity checks | Compare against existing implementation only where checksum semantics match; not a scan optimization |

These are candidates, not claims that a given ROM routine is exported or
faster. ROM bindings are low-level; prefer the HAL's public wrappers or
ordinary Rust/compiler intrinsics if they already produce equivalent code.
A call into ROM may still touch cached flash/PSRAM or depend on state.
Do not infer IRAM/cache-off safety from a ROM address alone. No flash
erase/write, cache reconfiguration, interrupt masking changes or ROM delay
substitution in the production power/scan path.

## Offline work

1. Record the exact main SHA, Xtensa compiler/toolchain, generated lockfile
   and dependency/feature tree. Identify the resolved esp-rom-sys and
   xtensa-lx versions (do not guess from the latest crates.io releases).
2. Inventory existing memory copy/fill, packed-row encoder, CCOUNT and
   timer helpers, barriers and architecture-specific assembly. Determine
   whether esp-hal or LLVM already supplies the desired operation.
3. Inspect optimized ELF symbols, disassembly, IRAM/DRAM placement and
   transitive callees. Check ROM exports on classic ESP32, ABI, alignment,
   length, overlap rules, memory region restrictions and revision/errata
   applicability. Keep portable host code unchanged.
4. Only if justified, add small diagnostics-only candidate kernels and
   equivalence tests; no new default dependencies or production fast path.
   Use compiler fences/black-box appropriately, avoid measuring dead-code
   elimination, and preserve the ordinary baseline in the same ELF.

## Panel-off experiments

Use the existing staged safety gates in [testing](testing.md), and the
serial HIL runner (#110) when available. Run with the panel confirmed
isolated/off, never request bias/OE/SPV, and abort on any uncertainty.
No oscilloscope or logic analyzer is assumed.

- Compare existing Rust/compiler copy/fill with any verified ROM
  equivalent for aligned/unaligned sizes representative of row/slot
  staging and the 460,800-byte framebuffer. Distinguish internal-to-internal,
  PSRAM-to-internal and supported PSRAM-to-PSRAM cases; never benchmark
  DMA directly from PSRAM. Separate overlapping moves from nonoverlapping
  copies. Check byte-for-byte output and guard regions.
- Compare LUT encoder variants on identical patterns and real image data,
  with the same waveform phase, output layout and guard bytes. Measure
  cycles/byte, effective throughput and total slot preparation latency.
- Compare CCOUNT sampling overhead and wrap-safe delta logic against the
  existing timing reference; CCOUNT is per-core and 32-bit. At 240 MHz it
  wraps in about 17.90 s. Do not compare raw counter values across cores
  or use it as an unqualified wall-time replacement.
- Alternate baseline and candidate within the same ELF; warm/cold cache
  scenarios, identical clock and PSRAM mapping, repeated fresh boots,
  realistic alignment/length, disjoint ownership and representative
  interrupt load. Do not disable interrupts to make results look better.
  Report distributions, maxima, minimum margin, correctness and code/data
  footprint, not only mean throughput.
- If a candidate wins in detached tests, exercise the existing routed
  logic-only normal/invert path with the same pulse/phase contract,
  slot cadence, deadlines, PGOOD policy and cleanup. Capture exact ELF,
  source, lock hash and serial reports. Multicore experiments only with
  the mapping/resource ownership qualified by #103/#90.

## Go/no-go

Promote a candidate only if it improves observed worst-case margin or
maintainability without correctness regressions, added unbounded latency,
new unsafe ownership assumptions or meaningful IRAM/SRAM growth. Report
even negative results. A separate implementation PR must show exact-head
CI, independent Codex review and required device evidence. Any powered
normal/invert/repeat test requires separate explicit operator authorization
after successful panel-off gates. No intentional powered fault injection,
no automatic recovery/retry and no relaxed timing or safety guards.
No performance result or hardware qualification is asserted by this plan.

## References

- [Espressif ancillary crates](https://docs.espressif.com/projects/rust/book/introduction/ancillary-crates.html)
- [esp-rom-sys](https://docs.rs/esp-rom-sys/)
- [esp-hal ROM API](https://docs.rs/esp-hal/1.3.0/esp_hal/rom/)
- [xtensa-lx](https://docs.rs/xtensa-lx/)
- [xtensa-lx source at esp-hal 1.3.0](https://github.com/esp-rs/esp-hal/tree/esp-hal-v1.3.0/xtensa-lx/src)
- [CCOUNT implementation at esp-hal 1.3.0](https://github.com/esp-rs/esp-hal/blob/esp-hal-v1.3.0/xtensa-lx/src/timer.rs)
- [ESP-IDF performance guidance](https://docs.espressif.com/projects/esp-idf/en/stable/esp32/api-guides/performance/speed.html)
- [Engineering history](../HISTORY.md), #86, #90, #103, #110, #112, #113.
