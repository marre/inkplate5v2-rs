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

## DMA buffer alignment (classic ESP32 I2S1)

Status: source-level preliminary investigation; linked addresses and device
measurements are pending. Inspired by the independent Tesserae ESP32-S3
parallel driver, which requests 64-byte-aligned DMA line buffers and uses
32-byte LCD DMA bursts. Its i80/GDMA hardware is not the classic ESP32 I2S
DMA engine; neither setting is evidence of a benefit on this board. No
external driver code is imported.

### Existing evidence and scope

- [Current allocation and address checks](../src/transport/registers/explicit.rs):
  `claim_storage` uses the pinned HAL's static internal DMA allocation
  macros; `in_dram` checks 4-byte alignment and the addressable DRAM range.
  That check is a minimum, not proof of the actual linker placement or the
  macro's effective alignment.
- [Current slot partitioning](../src/transport/registers/explicit/stream/optical.rs)
  and [timing storage](../src/transport/registers/explicit/stream.rs):
  inspect the arena base, both slots, each half, row starts and the timing
  buffer independently. The 1,536-byte row stream is divisible by 64;
  12-row half-slot and 24-row slot offsets therefore preserve a 64-byte
  arena base alignment. Descriptor alignment is a separate contract;
  do not pad or change the hardware descriptor layout.
- [Prior aligned word experiments](explicit-frame-engine.md#aligned-fused-word-controls)
  already established aligned u32 encoder stores and selected LUT4.
  A previous input-control experiment also used 32-byte-aligned input.
  Neither isolates output arena alignment at fixed code, cadence and
  workload. Do not reopen already rejected staging/encoder experiments.
- Production uses internal SRAM for DMA; PSRAM is CPU-accessed input.
  No direct PSRAM DMA, partial updates, neutral-row skipping, new
  waveforms, faster clocks, reduced safety checks or shortened holds.

### Offline deliverables

1. Pin main SHA, lockfile, toolchain and HAL source; inspect actual macro
   expansions/types, classic ESP32 I2S DMA descriptor requirements,
   burst configuration and any relevant silicon errata. Use classic ESP32
   TRM and HAL sources, distinguishing I2S DMA from ESP32-S3 GDMA.
   Document which alignments are mandatory versus merely hypothetical.
2. Build the ordinary and diagnostics ELFs with the repository's existing
   build profile; inspect symbol addresses, section alignment and map/
   disassembly (e.g. Xtensa readelf -sW/-SW and nm -n). Record address
   modulo 4/16/32/64 for the arena, all slots/halves/row starts, timing
   storage, descriptors and representative PSRAM input. If symbols are
   unavailable, add diagnostics-only address reporting. Record static
   SRAM/IRAM and app-size impact. Do not infer 64-byte alignment from
   a runtime check or a source attribute alone.
3. If all relevant output bases are already 64-byte aligned, document
   that fact; do not make a production change merely to add an attribute.
   Assess whether the linker guarantee is stable across supported builds.
   If a useful question remains, prepare a minimal diagnostics-only
   benchmark and host tests, without modifying ordinary allocation or
   public API. Prefer same-ELF offset views of an over-aligned, bounded
   internal test arena, with enough slack for the largest offset.
   Select actual residues representative of 4-, 16-, 32- and 64-byte
   alignment, e.g. offsets 4, 16, 32, 0 from a verified 64-byte base,
   only if legal under the verified HAL/hardware contract. Hold lengths,
   descriptor topology, input alignment, memory region, code layout,
   clock, PSRAM mapping and waveform bytes constant. Never construct
   overlapping active DMA views; preserve static ownership, checked
   stop, barriers, and buffer bounds. Test the arena range and row/slot
   arithmetic, guards and byte-for-byte encoder output. No intentional
   invalid descriptor or address tests on hardware.

### Device experiment (deferred until available)

Use #110/HIL where available and the existing panel-off gates. Start
with CPU-only LUT4 encoding, then detached DMA with identical data and
the existing routed logic-only path only if authorized by its documented
gates. Bias, OE and SPV remain inactive. Do not run powered refreshes
under this investigation. Keep the 240 MHz CPU, Normal single-core
40 MHz PSRAM and 16 MHz nominal CL baseline; use the current build
optimization settings unchanged. Keep I2S burst flags fixed initially;
any burst-control question belongs in a separate experiment.

Alternate/randomize legal alignment variants within the same ELF,
repeat across fresh boots, include representative normal/inverted and
high-entropy frames, and distinguish cold and warm cache conditions.
Record actual addresses/residues, raw serial evidence, exact ELF/source/
lock hashes, trial count, median/p95/max refill and DMA completion times,
minimum producer margin, launch lateness, handoff, descriptor errors,
pulse counts where available, and guard/output equivalence. Report
CPU-only throughput separately from actual concurrent DMA refill.
Run the baseline at each session to expose drift; measure enough trials
to distinguish a small change from noise. Keep watchdog and interrupts
under the supported policy; no relaxation of the 1,911 us producer
window, 2,120 us slot cadence, timing checks or cleanup.

### Decision

A stricter alignment may increase refill headroom without changing
full-frame latency, since scan cadence is fixed. The default outcome is
documentation only, including a negative or inconclusive result. Adopt
a stronger production alignment only in a separate reviewed PR if a
reproducible, material worst-case improvement or a verified hardware
requirement justifies it, without SRAM/IRAM or reliability regression.
Do not claim a scan speedup from an isolated benchmark.

References: [Tesserae parallel driver](https://github.com/dmellok/tesserae-device-firmware/blob/main/src/panel/drivers/parallel_epd_gray.c),
[ESP32 Technical Reference Manual](https://www.espressif.com/sites/default/files/documentation/esp32_technical_reference_manual_en.pdf),
[esp-hal DMA documentation](https://docs.rs/esp-hal/1.3.0/esp_hal/dma/),
[prior performance evidence](performance.md) and [testing gates](testing.md).

## References

- [Espressif ancillary crates](https://docs.espressif.com/projects/rust/book/introduction/ancillary-crates.html)
- [esp-rom-sys](https://docs.rs/esp-rom-sys/)
- [esp-hal ROM API](https://docs.rs/esp-hal/1.3.0/esp_hal/rom/)
- [xtensa-lx](https://docs.rs/xtensa-lx/)
- [xtensa-lx source at esp-hal 1.3.0](https://github.com/esp-rs/esp-hal/tree/esp-hal-v1.3.0/xtensa-lx/src)
- [CCOUNT implementation at esp-hal 1.3.0](https://github.com/esp-rs/esp-hal/blob/esp-hal-v1.3.0/xtensa-lx/src/timer.rs)
- [ESP-IDF performance guidance](https://docs.espressif.com/projects/esp-idf/en/stable/esp32/api-guides/performance/speed.html)
- [Engineering history](../HISTORY.md), #86, #90, #103, #110, #112, #113.
