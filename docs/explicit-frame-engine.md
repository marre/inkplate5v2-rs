> **Archived experiment record.** This document describes a retired experiment; the implementation surface was removed in the consolidated driver. Evidence and rationale are retained; see [HISTORY.md](../HISTORY.md) and [docs/archive.md](archive.md).

Before flashing, apply the [mandatory layout check](testing.md#testing-and-hardware-validation).
Historical commands that omit the partition table can destroy settings.
>
> **Dependency note (issue #89 stage 1).** Measurements and source links
> below were collected on esp-hal `7d89def`. The current dependency is
> esp-hal 1.3.0 and now links the upstream WDT-3.15 workaround; the historical
> “no workaround installed” statements describe the old builds, not the
> current tree. Runtime multicore qualification remains open.

# Explicit-clock frame engine

The [Evenodd startup fix](#evenodd-device-results) passed all 21 detached
cases on two boots on 2026-12-18. This remains an independent experiment.
The production 8-bit transport, waveform and power authorization are unchanged.

## Decision and evidence

Use a single 16-bit I2S1 LCD word stream for D0..D7, SPH, LE, CKV and CL.
Native BCK (#67–69) validated digital counts, but finite per-row resets
and synchronization remain expensive. PR #69 measured 56.06 MB/s
prefilled at the corrected 32 Mword/s detached profile, versus 30.18
at 16 Mword/s. Explicit expansion is still ~57 us/row from compact
input; do not make a 24 us image producer a prerequisite for uniform
frames. The 80.5 us native diagnostic includes PCNT/instrumentation,
not a production comparison. Historical Soldered uniform/image
frames measured ~17.45/~64 ms; their electrical timing and return
boundary are not identical to ours.

Sources: [#65](https://github.com/marre/inkplate5v2-rs/pull/65),
[#66](https://github.com/marre/inkplate5v2-rs/pull/66),
[#67](https://github.com/marre/inkplate5v2-rs/pull/67),
[#68](https://github.com/marre/inkplate5v2-rs/pull/68),
[#69 evidence](https://github.com/marre/inkplate5v2-rs/blob/b6341a5c634564649d956a4f4b695a8e03e594b6/docs/testing.md).
Independent branch from main avoids promoting the stacked diagnostics.

## Boundaries

Keep the existing waveform/refresh plan (49 uniform and 9 image passes),
framebuffer, board resource owner, I2C owner and checked power lifecycle.
Private explicit-frame encoder compiles logical drive bytes to wire-order
words; finite transport consumes already staged immutable data. The
refresh coordinator will select preparation and transport schedules.
SPV remains an expander operation outside the row stream. No generic
panel framework, new public production API or required allocator.
Preserve existing fallback and keep native BCK as a reference experiment.

## Digital schedule

Candidate lanes: D0..7 bits 0..7, SPH bit 8, LE 9, CKV 10, CL 11,
remaining bits zero. 16-bit LCD mapping uses I2S1O_DATA8..23; CL is
DATA19, not BCK. HAL owns clock: request 32 MHz parallel rate, PLL
160 MHz / (2 + 1/2) = 64 MHz MCLK; local 16-bit LCD profile matches
the detached #69 register evidence. Model 32 Mword/s, 31.25 ns/word,
two words per 16 MHz CL period. Verify on scope, not from readback alone.

Each row contains 320 active byte pairs, 16 zero-data SPH-high padding
pairs, then 32 words CKV low/LE low, 32 LE high, 32 LE low. CL stays
low through guards; SPH high. FIFO swaps adjacent 16-bit words in
each 32-bit unit; store high-CL then low-CL in little endian memory.
768 words / 1536 bytes, 24 us nominal. 720 rows = 17.28 ms before
frame setup and settle; 49 = 846.72 ms row stream alone. Frame-end
and next-frame handovers must be separately qualified.

This schedule is provisional, not a proof of ED052TC4 timing.
Check ED052TC4 v2.0 pp.9–13, especially XSTL setup/hold (240-period
maximum ambiguity versus 320 SPH-low counts), CKV/LE/data setup/hold,
source settling and actual panel-side cadence. Do not equate shorter
frame times or extra inter-row idle with equivalent grayscale exposure.
See [panel timing](panel-timing.md) and [board resources](board-resources.md).

## Finite uniform chains

Use one immutable row and a finite list of 720 aligned internal-SRAM
descriptors referencing it, EOF only on last descriptor, null tail,
no circular DMA, no auto writeback. Expected 12 bytes/descriptor
(8640 bytes) plus 1536 row bytes; validate actual layout and memory.
For asymmetric validation use two distinct row buffers. Start once
per chain; fresh EOF plus independent TX idle; bounded stop and fence.
Retain ownership after timeout; never reuse descriptors or expose
buffers if completion is uncertain. No reliance on reserved PARK bit.
Use pinned HAL allocation/descriptor interfaces; local register access
only under owned I2S1/DMA and clock guards. Audit aliasing, MMIO ordering
and FIFO/descriptor behavior before routing. Detached proof first.

## Image pipeline

Start with same explicit transport, not powered clock-mode switching.
Candidate deterministic image row cadence near vendor image-frame
duration; verify exposure before changing it. Compare fused phase
encoding with compact PSRAM input, LUT placement, aligned word writes
and preinitialized fixed tails. A fused encoder can map pairs of Gray4
source bytes directly to one drive byte's two timing words, preserving
right-to-left order. No full expanded image in internal SRAM; classic
ESP32 cannot DMA directly from PSRAM. Prefetch/encode during uniform
passes only with bounded supervision and measured contention. For
image blocks, avoid arbitrary starvation gaps: prefill enough data or
prove sustained producer cadence, fixed row schedule and safe underrun
containment. Two buffers do not solve an average rate deficit. No
multicore requirement until single-core results justify it.

## Power and fault handling

Preserve current comprehensive checks, checked SPV, ordered shutdown
and 500 ms discharge dwell. GPIO34 PGOOD delivery demonstrated but
latched fault capture and latency unqualified (#65/#66). Future qualified
session supervisor: sticky IRQ evidence, bounded polling during DMA,
frame checkpoints and at least one direct PMIC status check/frame
initially. A full frame chain must be abortable without waiting 17 ms;
measure worst-case fault-to-stop-new-work/OE-low/safe-off, including
I2C timeout. Retain resources if abort uncertain. Do not introduce
powered fault injection or automatic retry. No change to analog rail
order/dwell without physical evidence.

## Implementation and gates

1. Pure fixed row compiler and fused image encoding candidate; host
   tests independently decode wire order, edges and adjacent rows.
2. Detached-only clock build, finite asymmetric/repeated descriptor
   chain benchmark, exact elapsed time and fresh EOF/idle evidence.
   Board checked standby before/after; no pads routed, logic/bias/OE
   or SPV requested. Terminal fault-latched session even on success.
3. Separately authorized logic-only routing, single/two/32/720 rows,
   physical cadence, setup/hold, handover/park, gap and abort tests.
4. Qualified powered uniform frame with existing power contract.
5. Image producer tests (including PSRAM contention), deterministic
   image cadence and optical qualification across shades/repeats/temp.
6. Only then integrate full refresh, compare request-to-image including
   preparation, scan time, return time and verified-off separately.
7. Evaluate PGOOD optimization after equivalent coverage and bounded
   response demonstrated. No merge without exact-head green CI and
   independent Codex review.

Target: uniform frame near 18–20 ms including setup, image initially
near 60–65 ms if qualified. ~1.6 s request-to-image is an engineering
goal, not measured; fully-off includes independent shutdown dwell.

## Initial implementation

The opt-in build is detached-only. It requests the faster HAL clock
at checked initialization but refuses the ordinary refresh, logic and
bias commands and refuses scan routing. The terminal command builds
two staged row slots and a 720-entry descriptor allocation in internal
SRAM using HAL static allocation macros, then executes three finite
chains (2 asymmetric, 32 uniform, 720 uniform). It rechecks digital
standby before and after the benchmark, never requests panel logic,
bias, OE or SPV, and stays Faulted. The two-row/32-row/720-row tests
here are detached, not pad-count tests. Each chain reports programmed
bytes and CPU-observed start-to-stop time. The separate preparation
bucket includes stopped verification, reset, row encoding and descriptor
construction; neither bucket includes power preflight or image preparation.
On uncertain completion the singleton storage is never accessed again.
Any failed preflight, transfer or postflight invokes the existing checked
containment path and retains its outcome alongside the original error.
Containment may wake the PMIC to verify standby, but never requests bias
or OE. Success is an inactive digital snapshot, not analog rail evidence.

Build after checking the exact source revision and local prerequisites:

    cargo +esp build --release --example demo --features explicit-frame-demo --target xtensa-esp32-none-elf -Zbuild-std=core

After an operator-authorized flash, confirm checked initialization and
Idle. Send BENCH EXPLICIT FRAME. Record full report, register readbacks,
ELF SHA-256, toolchain and final Faulted status. Do not send ARM LOGIC
CHECK in this build; the standard regression uses the ordinary build.
The command also benchmarks direct fused encoding of eight variable
image phases from the demo PSRAM chart into internal SRAM before
starting DMA. It separately times a full reference comparison of
every row; fixed tails are initialized once for the fused path.
These times exclude chart drawing and concurrent DMA contention.

CI run [50190989733](https://github.com/marre/inkplate5v2-rs/actions/runs/50190989733)
on 4bac0790 linked the detached demo and all baseline ESP32 builds.
Host formatting failed before Clippy/tests; this follow-up addresses the
reported formatting and adds the preparation timing and checked failure
containment. Final-head checks and independent review remain required.
No local Rust toolchain or device access was available to the author.

For the first device result, compare the 720-row elapsed time with
17,280 us nominal and 19,731 us extrapolated from the old eight-row
56.06 MB/s result. Report both preparation and transfer times; a fast
result alone cannot prove that each physical edge was emitted. If any
error or unexpected standby state is reported, preserve the complete
primary/cleanup report and stop. No retry or routed/powered test.
Routed integration, physical timing and PGOOD response remain blocked.

## Same-build streaming experiment

The existing command remains the minimal baseline. A shared 96 KiB
internal DMA arena replaces the two-row allocation; the first two
rows are reused for the original asymmetric and repeated-descriptor
trials. The descriptor list is reused only after verified finite
completion. The stream engine partitions the same arena into two
48 KiB logical slots, each with two 24 KiB static halves. At 8, 16 or
32 rows only the required prefix of each half is used. Two-core mode
moves the inactive slot's right half to a persistent APP worker using
a release/acquire mailbox, while PRO fills the left half and retains
exclusive DMA/board ownership. The descriptor list joins the halves
in row order, not by copying. The worker stack is 8 KiB. No generic
application-core ownership is added to the production API.

Commands (one terminal command per fresh boot, same firmware):
- BENCH EXPLICIT FRAME: original 2/32/720-row uniform and eight-phase
  fused CPU benchmark only.
- BENCH STREAM SINGLE: original benchmark plus 15 stream cases.
- BENCH STREAM ALL: original benchmark plus all 21 cases, including
  six explicitly opted-in dual-core trials.

Each streaming case processes 640 rows from phase zero, divisible by
8/16/32, with one finite DMA start/stop per block (not a gapless ring).
Cases: prefilled DMA; fused single CPU; fused single CPU overlap;
pre-expanded PSRAM copy overlap; SRAM constant-write overlap;
fused dual CPU; fused dual CPU overlap. Prefilled repeats the first
block. The other cases use consecutive source rows. The write-only
control sends arbitrary bytes while pads are detached. Timing excludes
a separate complete validation pass and post-run checks of the
last timed blocks. Copy scratch contains 983040 bytes of reference
expanded data in PSRAM; it is never accessed by DMA. A frozen copy
of the chart (460800 bytes, separate PSRAM region) ensures true static
immutable worker input even on a timeout. No allocation per block.

Record total time, initial fill, refill count/sum/max, core barrier
wait sum/max, finite DMA start (including reset/link preparation)
and finish-wait sum/max, EOF+idle observed after refill count,
maximum stopped-to-next-start handoff, and validation time.
EOF+idle after refill is a proxy for producer lateness, not a physical
underrun counter. The reported handoff is not an oscilloscope gap.
DMA only reads the active slot; PRO does not recycle it until verified
EOF+idle+stop. On uncertain completion or worker timeout all singleton
storage is permanently abandoned, board remains Faulted, original
containment path runs. No worker job holds borrowed application data.

All cases in the dual-capable build explicitly select the HAL's Evenodd shared
PSRAM cache mapping. The pinned revision's default Normal mapping
has private caches and must not be used for cross-core PSRAM sharing.
The newer HAL documentation makes this distinction explicit:
https://docs.espressif.com/projects/rust/esp-hal/main/esp32/esp_hal/psram/enum.PsramVaddrMode.html .
Normal-mode results from earlier builds are not a controlled direct
comparison to this new matrix. PSRAM speed stays at the pinned
default 40 MHz. Record the cache mode with the results. The new
observed DMA duration fields include concurrent refill and are an
upper bound on completion latency if EOF occurred before observation.

The pinned HAL supports CpuControl but lacks an independently verified
WDT-3.15 workaround. Espressif documents v3.0/v3.1 live lock when
three external-memory cache accesses collide. See
https://docs.espressif.com/projects/esp-chip-errata/en/latest/esp32/03-errata-description/esp32/watchdog-issue-caused-by-live-lock.html .
The APP hot loop is placed in IRAM, not a proven workaround; no global
interrupt masking or flash operations are added. Dual-core tests are
explicitly selected only on a detached board with the existing demo
watchdog enabled. HAL core startup itself can wait indefinitely;
watchdog reset is the fallback, not proof of safe DMA or rail state.
Do not start APP on an already running core or use this as a powered
supervision implementation. If the dual run stalls or resets, record
it as a failure and reboot into the single-core command; do not retry
automatically. No new HAL dependency or clock change.

Initial host/target CI at fc47215 passed (run 50192017529).
See the dated device results below for subsequent matrix runs.

## Controlled fused encoder performance comparison

CI run [50240549623](https://github.com/marre/inkplate5v2-rs/actions/runs/50240549623)
passed on 09cc747, including the detached streaming firmware. That
is compilation/host evidence only; no device result has been recorded.

All three terminal benchmark commands now report three rotated
CPU-only trials of the following kernels:

- Two-stage: GrayPhase from the original PSRAM framebuffer to a
  320-byte internal logical row, then explicit timing expansion.
- Fused direct: PSRAM framebuffer directly to explicit timing words.
- Fused cached: copy the 640-byte PSRAM source row into an internal
  scratch row, then run the same fused kernel.

Each sample covers all eight variable phases, 5760 rows, with
identical source order, internal DMA destination and preinitialized
fixed tails. The timer includes phase table construction and all
row conversion/copy work; it excludes tail initialization and
the separately timed full byte-for-byte reference validation.
A compiler black box consumes the output on every row. The three
modes rotate order on each of three trials to reduce warm-cache
bias. No additional DMA storage or PSRAM allocation is required;
cached source uses 640 bytes of stack scratch. No DMA or second
core runs during this CPU-only comparison. Streaming tests still
measure the direct fused kernel under single/dual-core DMA load.

Read encoder_trials (two_stage_us, fused_direct_us,
fused_cached_us for each of three samples). fused_encode_us is
the first direct-fused sample, retained for earlier log readers.
Calculate mean us/row = sample_us / 5760; effective stream MB/s =
8847360 / sample_us (decimal MB/s; includes the unchanged tail
bytes, not a physical SRAM write rate). Report all samples and
compare medians, not just the fastest run. Old #69 expansion-only
numbers are not equivalent to this framebuffer-to-stream workload.
At 24 us/row nominal, 40.8 us/row single-core is an illustrative
dual-core target assuming 85% scaling, not an acceptance proof.

This change only extends the detached diagnostic; no powered
behavior or automatic strategy selection changes. The extra timed
passes increase benchmark runtime; the independent 30-second
watchdog remains unchanged. If it expires, preserve the serial
log; do not extend or feed it inside a stalled operation.
Final-head CI and device timings are pending.

## Device validation results

Run on 2026-12-18 on an Inkplate 5 Gen 2 board (classic ESP32
revision v3.1, 40 MHz crystal, 4 MB flash), source `de5169f`,
rustc 1.100.0-nightly (860c29730 2026-11-16), cargo 1.100.0-nightly
(3acc79c0c 2026-11-05), espflash 4.7.0, Cargo.lock SHA-256
`dfc1ea574a14384e0f3f0f3e222c94f8dc1e5e4c0d1851850429794eae7ada63`.
Build command:

    cargo +esp build --release --example demo --features explicit-frame-demo --target xtensa-esp32-none-elf -Zbuild-std=core

Host `cargo +stable test --lib` passed 124 tests. Local
`cargo +stable fmt --check` reports diffs in `src/explicit_frame.rs`
and `src/transport/registers/explicit.rs`, matching the red host
CI on `de5169f`. No panel routing, bias, OE, SPV, refresh, scope or
analog rail test was performed. Every terminal run ended in the
intended detached `Faulted` state.

### Unmodified Evenodd configuration (blocked)

ELF SHA-256
`232af9c178e6b1ecf0a1a6c1e8939771f7a3aaf9872aa0fb5d32dd753626b95a`.
Boot reached `Initialize: Ok(()); state=Idle`, then printed
`PSRAM capacity: 0 bytes` and `ERROR: insufficient PSRAM`; no
benchmark command could be accepted. The pinned HAL's auto-detect
probe returns zero under Evenodd on this board.

As a diagnostic, setting `PsramSize::Size(4 * 1024 * 1024)` while
keeping Evenodd (ELF SHA-256
`668fa5ea74186152de94ea95614b7beb39930c89c5a585c04a8de8f3dffb69a4`)
restored `PSRAM capacity: 4194304 bytes`. `BENCH EXPLICIT FRAME`
returned Ok:

- Trials (rows, prepare_us, elapsed_us): `(2, 184, 116)`,
  `(32, 129, 783)`, `(720, 359, 17346)`; programmed bytes
  3072/49152/1105920.
- Encoder trials: two-stage `509641/509297/509297` us; fused direct
  `376574/376560/376561` us; fused cached `379511/379501/379502` us.
  `fused_encode_us=376574`, `reference_validation_us=3090436`.
- Readbacks: `clkm_conf=1081602`, `sample_rate_conf=4259905`,
  `fifo_conf=1652768`.

`BENCH STREAM SINGLE` then failed with `ExplicitEncoding`. An
instrumented diagnostic run localized it to the validation pass of
`Prefilled`, 8 rows, block 0: the encoded prefilled block did not
match the PSRAM reference copy. The transfer stop and standby_after
checks were Ok; cleanup stages were Ok with the sleeping PMIC
reporting `rails: Err(UntrustedControl)`, and the board remained
Faulted. Thus Evenodd with explicit size passes the kernel-only
baseline comparison but is not trustworthy for the streaming
validation on this configuration.

This is consistent with classic ESP32 Evenodd cache behavior in the
pinned HAL: `psram_cache_init` sets the DRAM split bits before
auto-detect, while the APP cache is only enabled later by
`CpuControl::start_app_core` (`start_core1`). That hypothesis has not
been proven by register inspection; no retry or powered test was
attempted.

### Normal mapping diagnostic (not the PR configuration)

Switching only the diagnostic build to the default `Normal` mapping
(ELF SHA-256
`97267dd9804612d366f63656247761c415d3760805e1da51233e984523c3de69`)
reported `PSRAM capacity: 4194304 bytes` and passed all three
commands:

- `BENCH EXPLICIT FRAME`: trials `(2, 210, 118)`,
  `(32, 126, 783)`, `(720, 354, 17344)`; encoder two-stage
  `637645/637010/637010` us, fused direct
  `505549/505546/505547` us, fused cached
  `501107/501105/501103` us; `reference_validation_us=3222751`;
  readbacks `clkm_conf=1081602`, `sample_rate_conf=4259905`,
  `fifo_conf=1652768`.
- `BENCH STREAM SINGLE`: all 15 single-core cases validated and
  returned Ok (6 dual-core entries `None`).
- `BENCH STREAM ALL`: all 21 cases returned and validated, including
  the six explicitly selected dual-core cases; no stall or watchdog
  reset. `copy_prepare_us=209544`, `dual_requested=true`.

Elapsed / DMA-observed microseconds for 8 / 16 / 32-row blocks from
the Normal `BENCH STREAM ALL` run:

| Kind | elapsed 8/16/32 us | DMA observed 8/16/32 us |
| --- | --- | --- |
| Prefilled | 18101 / 18069 / 19063 | 16222 / 15821 / 15638 |
| SingleCpu | 59057 / 58898 / 58597 | 0 / 0 / 0 |
| SingleOverlap | 64396 / 63287 / 62248 | 60803 / 59455 / 57538 |
| PsramCopy | 79585 / 75352 / 74419 | 73592 / 70206 / 68068 |
| SramWrite | 17405 / 16429 / 15995 | 16146 / 15834 / 15604 |
| DualCpu | 30951 / 30603 / 30474 | 0 / 0 / 0 |
| DualOverlap | 34924 / 33539 / 33148 | 32438 / 31334 / 30477 |

`Normal` is documented by both pinned and newer HAL as
noncoherent across cores; these results are diagnostic evidence that
the benchmark paths execute and validate on the board, not a
qualified shared-cache result and not a controlled comparison to
Evenodd. The split/APP-cache issue must be resolved (or an
independently verified coherence/flush mechanism used) before
accepting the streaming matrix, and final-head CI, formatting and
independent review remain required. No routed/powered validation is
authorized by these results.

### Historical PSRAM control at dc75e91

Build the demo with `--features explicit-normal-control` for the
single-core control. This selects HAL defaults (Normal, flash 80 MHz,
PSRAM 40 MHz configured) and refuses `BENCH STREAM ALL`. Use
`--features explicit-frame-demo` alone for Evenodd. Both retain
automatic size detection. Record capacity and mode for each boot.

At pinned esp-hal revision 7d89def, `src/psram/esp32.rs` calls
`psram_init` before probing at 1024-byte intervals. Evenodd sets both
DRAM split bits during that initialization. The APP cache flush and
enable sequence in `src/soc/esp32/cpu_control.rs` runs on APP startup,
which this control requested only later for dual streaming. This source
ordering does not establish the actual cache state at boot.

After the capacity check, PRO writes and verifies the entire required
region twice with complementary address patterns before creating any
frames. Record the first mismatch offset and values. Failure blocks
commands. Zero capacity still stops before the probe. A pass tests
only PRO visibility and can affect cache warmth. It cannot establish
APP visibility or qualify the matrix. Cross-core verification against
independently generated expectations remains open. Keep the panel
detached throughout.

### Detached control results, 2026-12-18

Tested `dc75e91f58c3504e18476ee12b985a609d352994` after green
[CI](https://github.com/marre/inkplate5v2-rs/actions/runs/50253086815)
and completed Codex review. Same board and jumper setup confirmed by
operator. ESP32 v3.1, 40 MHz crystal, 4 MB flash. Same rustc, lockfile
hash and espflash version as the de5169f run. Used the release build
command above with each feature separately, then
`espflash flash --port /dev/ttyUSB0 --baud 115200 --monitor --log-format serial <ELF>`.

- `explicit-normal-control` ELF SHA-256
  `02f081b045410a301de0f31d2224eac64b739302ab47181350b9ba37b7d0d84d`.
  Idle, 4194304 bytes, Normal, configured 40 MHz. PRO probe passed
  1904640 bytes. BENCH STREAM ALL refused. BENCH STREAM SINGLE
  returned Ok with 15 cases and six absent dual cases, terminal
  Faulted as designed. Trial elapsed times for 2/32/720 rows were
  117/780/17344 us. Register readbacks clkm_conf=1081602,
  sample_rate_conf=4259905, fifo_conf=1652768.
- `explicit-frame-demo` ELF SHA-256
  `b1b4c19c360086d84a3ab08eb454a54e752c6ecd3f713137c17fed8182b33453`.
  Idle, Evenodd, configured 40 MHz, capacity 0 bytes. Stopped at
  insufficient PSRAM before the PRO probe or any benchmark command.

This control reproduced the detection failure before APP startup. No cross-core, routed, powered, optical, scope or
analog rail validation was performed.

## Why Evenodd needs early APP startup

Select `explicit-frame-demo` only for detached multicore testing.
This build now starts APP at boot after successful board initialization,
including for the single-producer command. Use `explicit-normal-control`
to keep APP off. Neither build changes the production startup path.

[Espressif documents the APP cache requirement](https://github.com/espressif/esp-idf/blob/v5.4.2/components/esp_psram/esp32/esp_psram_impl_quad.c#L174-L181)
for Evenodd on classic ESP32. PRO handles even 32-byte ranges and APP
handles odd ones. The [pinned HAL size probe](https://github.com/esp-rs/esp-hal/blob/7d89defe15b838fd0171f168c84c5d684748b65a/esp-hal/src/psram/esp32.rs#L53-L92)
touches offsets `1023 + 1024*n`. Every offset is 63 modulo 64, so
even the first readback depends on the APP cache. Forcing 4 MiB skipped
the probe while leaving the same dependency in the frame data.
Mapping the APP MMU in `s_mapping` does not itself perform the APP
cache flush and enable in `start_core1`. Start the HAL worker once
before `Psram::new`, wait for its internal-RAM loop, and retain the
guard through the experiment. This avoids starting the core again
and flushing APP after writing the chart. No register workaround,
fixed capacity, HAL modification or clock change is involved.

PRO fills and verifies the entire workspace with each address pattern.
APP independently checks the same bytes before PRO writes the next
generation or constructs frames. The internal atomic handshake orders
ownership only. A timeout or mismatch permanently abandons the region
and prevents commands. PRO waits up to two seconds or 20 million polls
per handshake. The independent watchdog still covers HAL startup.
The probe checks PRO writes followed by APP reads, the direction used
for the immutable chart. It does not test concurrent writers.

## Evenodd device results

On 2026-12-18 the same Inkplate 5 Gen 2 (ESP32 v3.1, 40 MHz crystal,
4 MB flash) ran `4aa42426a601afe86f4c246c8f42cc43d573d50d` after
[CI](https://github.com/marre/inkplate5v2-rs/actions/runs/50255366866)
and independent Codex review. Both release builds linked. Local rustfmt
and Clippy passed, with 133 default and 138 feature tests passing.
The toolchain, lockfile hash and flash procedure match the dc75e91
control above. The tested `explicit-frame-demo` release ELF SHA-256 was
`ab8d8bd423119b872b0330020dd4f0e465ec663119b1436478b83925e0bf7e1b`.

Both the first boot after flashing and a fresh reset reached Idle and
autodetected 4,194,304 bytes with Evenodd at the configured 40 MHz.
PRO and APP verified both generations (`0x55`, `0xaa`) over the same
1,904,640 bytes. On each boot `BENCH STREAM ALL` returned Ok for all
21 cases, including Prefilled at 8 rows and all six dual cases. Both
runs ended in the intended terminal Faulted state without a watchdog
reset. This resolves the observed detection and streaming failures
on this board. Cache enable state was inferred from the HAL sequence
and the device comparison, without a direct register trace.

| Detached trial | First boot (µs) | After reset (µs) |
| --- | ---: | ---: |
| 2 rows | 118 | 117 |
| 32 rows | 780 | 781 |
| 720 uniform rows | 17,345 | 17,344 |
| SingleOverlap, 640 rows in 32-row blocks | 59,611 | 59,612 |
| DualOverlap, 640 rows in 32-row blocks | 45,865 | 45,865 |

First-run readbacks were `clkm_conf=1081602`, `sample_rate_conf=4259905`
and `fifo_conf=1652768`. The [full streaming measurements](evenodd-stream-4aa4242.csv)
include each block size and both boots. In both 32-row DualOverlap
trials DMA was already idle after all 19 refills. The lower elapsed
time with two producers still leaves gaps between blocks.

These are detached transfer times. WDT-3.15 mitigation and sustained
stress remain open. No panel routing, bias, physical clock measurement,
analog rail measurement or optical test was performed.

## Detached input locality controls

Build the release demo with `--features explicit-input-controls` for
40 MHz Evenodd. Use one command per boot after Idle and both generation
checks. The ordinary `explicit-frame-demo` and single-core Normal
control do not allocate the staging window.

| Command | Phase-zero input for each 640-row stream trial |
| --- | --- |
| BENCH STREAM ALL | Original PSRAM rows 0 through 639 |
| BENCH PSRAM WINDOW | PSRAM rows 320 through 351, cycled 20 times |
| BENCH SRAM WINDOW | Same changing rows copied once to internal SRAM |
| BENCH SRAM REPEAT | 32 identical chart rows 112 through 143 in SRAM, cycled 20 times |

The same direct fused kernel reads contiguous halves for all producer
cases. The repeated control retains the 20 KiB address footprint.
The 5,760-row encoder comparison still uses the full PSRAM chart.
Before staging, PRO expands the original chart independently for
validation. `copy_prepare_us` covers that reference. `stage_us` covers
one 20,480-byte input copy, outside the timed stream. The byte comparison
and validation pass warm the window. Adding one staging cost models only
this repeated window, not 20 changing blocks with concurrent DMA.
The existing 96 KiB arena holds two full 32-row output slots, so neither
can hold shared input while the other drains and the inactive one fills.

The linked control ELF has 138,000 bytes of BSS and 1,836 bytes of data.
The 32-byte aligned input starts at 0x3ffb2d80. The CPU0 linker stack
range is 0x3ffd2250 through 0x3ffe0000 exclusive (56,752 bytes, down
from 77,280 in the earlier 4aa4242 ELF). This is a linker reservation,
not a measured high-water mark. The 8 KiB APP stack is unchanged.

### Clock and watchdog gates

[WDT-3.15](https://docs.espressif.com/projects/esp-chip-errata/en/latest/esp32/03-errata-description/esp32/watchdog-issue-caused-by-live-lock.html)
applies to the observed v3.1 silicon. Three simultaneous external bus
misses on one cache set can stall both cores. Ordinary interrupts may
release contention outside critical sections. With lower interrupts
masked, Espressif specifies coordinated level 4 or 5 handlers on both
cores using one timer and staged execution. The historical `7d89def` startup
and demo did not install that workaround; in that control ELF,
`xtensa-esp32-elf-nm` resolved both level handlers to DefaultHandler at
0x400d8b98. The current esp-hal 1.3.0 links the upstream handler, but this
does not qualify powered dual-core scanning: activation, shared-PSRAM
startup, latency under cache contention and failure bounds are issue #89
stage 2. Keep powered dual-core scanning blocked until that qualification
passes.

The [board BOM](https://github.com/SolderedElectronics/Soldered-Inkplate-5-Gen2-hardware-design/blob/7450a321c3beac884dd3053d08eb61ed80828e30/OUTPUTS/V1.1.0/Soldered%20Inkplate%205%20Gen2%20BOM.csv)
names U11 only as ESP32-WROVER. The [WROVER-E ordering table](https://documentation.espressif.com/esp32-wrover-e_esp32-wrover-ie_datasheet_en.pdf#page=3)
lists N4R8 with 4 MB flash and 8 MB PSRAM. The 4 MiB mapped window
does not identify the fitted PSRAM. The [pinned HAL](https://github.com/esp-rs/esp-hal/blob/7d89defe15b838fd0171f168c84c5d684748b65a/esp-hal/src/psram/esp32.rs#L400-L412)
offers PsramCacheF80mS80m and routes SPICLK directly. The default is
F80mS40m. [Espressif's classic ESP32 driver](https://github.com/espressif/esp-idf/blob/v5.4.2/components/esp_psram/esp32/esp_psram_impl_quad.c#L922-L961)
requires an extra SPI host for certain 32 Mbit 1.8 V parts at 80 MHz.
Confirm the module variant before enabling that experiment. Do not
reserve an application SPI host or change registers to bypass this gate.

### Module identification and opt-in clock comparison

[Soldered identifies the 5V2 module as WROVER-E](https://docs.soldered.com/inkplate/5v2/hardware/free-gpio/).
[Espressif tables 1, 17 and 18](https://documentation.espressif.com/esp32-wrover-e_esp32-wrover-ie_datasheet_en.pdf#page=31)
specify 80 MHz support for flash and PSRAM. The board model, v3.1
silicon and 4 MB flash are consistent with N4R8. This is identification
by board specification, not a physical marking or PSRAM ID read.
The older 32 Mbit workaround above does not describe the specified
WROVER-E variants. Do not extrapolate to other modules.

Build `explicit-input-controls` alone for the default and add
`explicit-psram-80` for the separate detached comparison. Adding
`explicit-normal-control` keeps APP off and uses Normal; without it the
shared build uses Evenodd (the Normal control is necessarily
single-core). `explicit-psram-80` selects F80mS80m for both mappings,
with Normal otherwise using the HAL default F80mS40m. The bootloader
prints its own 40 MHz flash setting before the HAL runs. The [pinned HAL clock
configuration](https://github.com/esp-rs/esp-hal/blob/7d89defe15b838fd0171f168c84c5d684748b65a/esp-hal/src/psram/esp32.rs#L957-L999)
keeps the cache port at 80 MHz but changes the SPI flash port divider,
dummy cycles and PSRAM drive strength with the speed profile. Compare
complete HAL profiles. No physical PSRAM frequency was measured.
CPU, I2S and modeled 16 MHz CL settings are unchanged. See the
[detached run records](evidence/pr70/README.md).

## Compact phase expansion control

The `explicit-input-controls` build reserves another 204,800 bytes of
PSRAM for a single phase (640 rows × 320 logical drive bytes). This
brings the probed workspace to 2,109,440 bytes without `encoded-demo`.
The original chart, immutable Gray4 copy and independent expanded
reference remain disjoint. No compact input is DMA-visible. The worker
receives only immutable static row slices. Storage remains claimed on
failure. The 40 MHz ELF still has 138,000 bytes of BSS and uses the
first 10,240 bytes of the existing 20 KiB SRAM window for compact rows.

Run one terminal command per fresh boot after both probe generations
pass. Normal alone has no input-control commands; when
`explicit-normal-control` and `explicit-input-controls` are combined,
these commands run single-core with no worker and dual trials absent.
`BENCH STREAM ALL` remains refused under Normal.

| Command | Source for timed phase-zero expansion |
| --- | --- |
| BENCH COMPACT FULL | All 640 compact rows in PSRAM, in order |
| BENCH COMPACT PSRAM | Compact PSRAM rows 320 through 351, repeated 20 times |
| BENCH COMPACT SRAM | The same window staged once in internal SRAM |

`compact_prepare_us` covers the separate conversion of all 640 Gray4
rows into logical drive bytes, including for the window controls.
`stage_us` measures the optional one-time copy. For compact commands,
`copy_prepare_us` measures construction of the validation reference
with the direct fused encoder from original Gray4. Both cores expand
the compact bytes using the fixed-tail two-stage kernel. The other
matrix controls still measure prefilled, expanded-copy and constant
writes. The eight-phase CPU comparison still reads Gray4.

Compare expansion with the matching fused command in the same build.
For the full input, add preparation to expansion for the unhidden cost
of one phase. Validation prewarms the windows. The repeated windows
exclude the cost of staging successive distinct blocks. Neither
preparation nor reference generation runs concurrently with DMA.

## Aligned fused word controls

Use the detached `explicit-input-controls` build and optionally
`explicit-psram-80`. With `explicit-normal-control` also enabled these
commands run single-core, APP off, Normal mapping with the dual cases
absent; without it they use the Evenodd dual-capable matrix. Normal
still refuses `BENCH STREAM ALL`.
Run only one command per boot after Idle and both PSRAM generations.
Keep `BENCH STREAM ALL` as the unchanged full-chart workload using
the original byte encoder. The following commands each add one
candidate to the CPU comparison and select it for all Gray4 producer
trials in the same 21-case matrix.

| Command | Lookup result | FIFO pairs per iteration |
| --- | --- | ---: |
| BENCH WORD DIRECT | Two positioned byte contributions, assemble clock pair | 1 |
| BENCH WORD LUT | Two positioned 32-bit contributions, combine with OR | 1 |
| BENCH WORD DIRECT4 | Same byte contributions as DIRECT | 4 |
| BENCH WORD LUT4 | Same word contributions as LUT | 4 |

All candidates emit aligned little-endian u32 stores over exactly the
1,280 active bytes. They preserve the high-half-first FIFO order and
reverse both the pair traversal and the four destinations within an
unrolled group. A partial aligned view fails before any store. The
fixed 256-byte tail is initialized independently. The 2 KiB positioned
tables are set up per timed phase on PRO. For streaming, PRO prepares
phase zero once outside the timed blocks and publishes the immutable
internal tables with each job. APP has no additional table allocation.
Static storage remains claimed on any failure.

Each of the three CPU trials rotates the starting mode and includes
all 5,760 variable rows per mode. `word_us` includes the candidate's
table preparation. Before DMA, compare each candidate with the scalar
reference on all chart rows and all 65,536 Gray4 quads per variable
phase. Invert the active output before the chart check to catch skipped
stores. On the host, also check all four unrolled positions, every
phase including parking, adjacent rows and unaligned rejection.
The stream runs phase zero against the original expanded reference.
No changes to powered operation or clock configuration.

## Word control device results

On 2026-12-18 the same board ran `e0b5ed0`, which passed CI run
50271496657 and independent review. The [word records](evidence/pr70/word/README.md)
include both ELF hashes, all ten serial logs, the CSV and the
verifier. Tested 80 MHz first, then the 40 MHz control, one command
per fresh boot in the table order above. All ten boots detected
4 MiB Evenodd, passed both 2,109,440-byte probe generations on both
cores and all 21 stream cases, and ended terminal Faulted without a
watchdog reset. The 720-row uniform trial took 17,343–17,344 µs.
Readbacks were unchanged at clkm_conf 1081602, sample_rate_conf
4259905 and fifo_conf 1652768. The input-controls workspace probed
2,109,440 bytes; no compact input was selected.

CPU-only change versus same-boot fused-direct median, 5,760 rows
across all eight phases, µs. Each word median includes its table
preparation; all three samples are in the [evidence record](evidence/pr70/word/README.md).

| Profile | Direct | LUT | Direct4 | LUT4 |
| --- | ---: | ---: | ---: | ---: |
| 80 | +14.0% | −8.5% | −11.6% | −21.7% |
| 40 | +10.9% | −6.3% | −9.0% | −16.8% |

Direct alone was slower than fused. Direct4, LUT and LUT4 were faster,
with LUT4 best at both profiles. In the 640-row, 32-row-block matrix:

| Profile | Command | Single CPU µs | Dual CPU µs | Dual + DMA µs | Max refill µs | Idle/refills |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| 80 | Stream all | 44679 | 30219 | 32959 | 1506 | 19/19 |
| 80 | Word LUT4 | 33698 | 24514 | 27263 | 1220 | 19/19 |
| 40 | Stream all | 57321 | 43415 | 46157 | 2166 | 19/19 |
| 40 | Word LUT4 | 46343 | 37695 | 40436 | 1879 | 19/19 |

LUT4 reduced dual-overlap elapsed time by 17.3% at 80 MHz and
12.4% at 40 MHz, but its maximum refill still exceeds the 768 µs
nominal 32-row budget. DMA was already idle after all 19 refills
in every case, maximum barrier was 16–17 µs and handoff 54–55 µs.
PsramCopy and SramWrite controls were unchanged. Keep fused as the
baseline and LUT4 as the leading measured candidate; longer stress,
jitter bounds, WDT-3.15 mitigation and any routed or powered
qualification remain open.

## APP-off Normal LUT4 baseline

Commit `ecc0afc` enables the detached input/word controls under
`explicit-normal-control` and applies optional `explicit-psram-80` to
the Normal mapping. The [baseline record](evidence/normal-lut4-baseline/README.md)
has both ELF hashes, all seven serial logs, the eight-phase CPU table
and the stream matrix. All commands ran once per fresh boot with 4 MiB
Normal, both 2,109,440-byte probe generations on `APP=false`, no
worker, and terminal Faulted.

At 40 MHz full changing PSRAM input, LUT4 needed 2157 µs per 32-row
refill (single-overlap elapsed 48,806 µs for 640 rows); at 80 MHz it
needed 1525 µs (36,172 µs). Uniform frames use the prefilled 720-row
chain (17,345 µs, near the 18–20 ms target) and do not run LUT4; the
image target is initially near 60–65 ms per frame (~83–90 µs/row,
about 2,667–2,889 µs per 32 rows). Against that budget the 40 MHz
full-PSRAM refill is ~76% (about 24% headroom), 80 MHz ~54%, warm
80 MHz PSRAM window ~34%, and staged/repeated SRAM ~27%. All block
sizes stay near 76–79% at 40 MHz. The measured finite blocks leave
DMA idle after 19/19 refills; an explicit image schedule must pace
rows deterministically rather than relying on those accidental gaps.

Scaling the measured phase-zero 640-row overlap to 720 rows projects
~54.9 ms/frame at 40 MHz and ~40.7 ms at 80 MHz, inside 60–65 ms with
only ~5–10 ms whole-frame margin at 40 MHz before setup/settle and
supervision. The new full 720-row eight-phase run (`BENCH WORD LUT4
IMAGE`, 45 blocks of 16 changing rows, each phase block independently
validated) measured 56.156–56.195 ms/phase at 40 MHz and
41.950–41.958 ms at 80 MHz, with worst 16-row refill 1107–1108 µs
(69.3 µs/row) and 791–792 µs (49.5 µs/row), respectively. Against a
60–65 ms image frame that is ~77–83% of the per-block budget at 40 MHz
and ~55–59% at 80 MHz. Start/wait/handoff maxima were 185/381/115 µs
at 40 MHz; all 44 refills observed DMA already idle. Elapsed excludes
frame setup/settle, vertical start and supervision, which remain to
measure. Eight-phase CPU totals for 5,760 changing rows are LUT4
381,831/268,072 µs (~47.7/~33.5 ms per 720-row phase) versus fused
direct 498,282/384,520 µs (40/80). The one-time 32-row PSRAM-to-SRAM
stage copy costs 1,936 µs (40) and 1,041 µs (80); staging every block
would consume ~95% of the 40 MHz budget and is unnecessary with direct
PSRAM encoding. Deterministic explicit timing-word cadence, vertical
start/frame setup, supervision cost and exact SRAM/stack budget remain
to be implemented and measured in integration before any powered
explicit refresh. No routed, powered, scope, analog or optical test
was performed. Logs: [40 image](evidence/normal-lut4-baseline/bdb7c94-normal40-lut4-image.log),
[80 image](evidence/normal-lut4-baseline/143f2ae-normal80-lut4-image.log).

## Shared-filler image cadence proof

Commit `8b67240` adds a pure deterministic `ImageCadence` and paced
descriptor planner plus detached `BENCH WORD LUT4 IMAGE PACED`: 24-row
data blocks alternate with a shared immutable SPH-high/clock-low filler
descriptor (890 extra 32-bit pairs, 79.625 µs row period, 48
descriptors per block, EOF only on the last filler). All eight phases
over 720 changing rows returned Ok/Faulted on the 40/80 MHz Normal
APP-off ELFs, elapsed 63.977–63.981 ms/phase (40) and 63.504–63.513 ms
(80), worst 24-row refill 1636/1162 µs, and 0/29 refills already idle.
The [evidence record](evidence/image-cadence/README.md) has ELF hashes,
logs and descriptor details. The 890-pair choice is provisional and
not an exposure specification; vertical start/SPV, frame setup/settle,
PGOOD supervision, exact stack/SRAM budget and panel exposure
equivalence remain open. No production path, default or powered test
changed.

## Encoder close-out controls

Commit `1f98ce4` adds `BENCH WORD LUT4 PSRAM WINDOW`,
`BENCH WORD LUT4 SRAM WINDOW`, `BENCH WORD LUT4 SRAM REPEAT` and
`BENCH COMPACT LUT4`. The last uses a 256-entry internal-DRAM table of
precomputed u32 timing pairs and four-way unrolling over the same
1,280 active bytes and fixed tail; table preparation is included in
the timed `compact_prepare_us`. The [evidence record](evidence/pr70/encoder-closeout/README.md)
has both ELF hashes, all 14 serial logs, 294-trial CSV and verifier.
Both profiles ran all seven commands once per fresh boot; every boot
detected 4 MiB Evenodd, verified both 2,109,440-byte probe
generations on both cores, passed all 21 cases and ended Faulted.

LUT4 locality at 640 rows, 32 rows per block, dual + DMA µs (80/40):
full PSRAM 27615 / 40795 with max refill 1217 / 1876; PSRAM window
18177 / 18808 with 590 / 660; SRAM window 16661 / 16659 with 487 /
487; SRAM repeated 16660 / 16659 with 487 / 487. The staged SRAM copy
costs 1041 / 1942 µs once. Warm windows fall below the 768 µs nominal
refill at 80 MHz; the full changing input does not, and repeated
windows do not establish changing-block cadence. A fresh copy for
every changing block would add that staging cost per block.

Compact LUT4 phase-zero expansion is 17603 / 21830 µs versus scalar
compact 24444 / 31045, with 633 / 962 µs max refill; at 80 MHz it is
no longer late, at 40 MHz it still is. Preparation remains 41934 /
66789 µs and dominates: per-phase preparation plus expansion is
59537 / 88619 µs versus full fused LUT4 27615 / 40795. Projected over
eight 720-row variable phases at 80 MHz, original fused is ~301 ms,
LUT4 ~249 ms, scalar compact ~597 ms and compact LUT4 ~536 ms. More
than three quarters of compact preparation must be hidden to match
LUT4 raw stream time; full image compact storage is 1,843,200 bytes
(1.76 MiB). Keep fused as reference, LUT4 as leading candidate and
compact as an experiment; no 1.76 MiB pipeline or concurrent-
preparation benchmark is added under the close-out criterion.
Local fmt, Clippy and host tests passed; new-source CI and independent
review remain pending. No routed or powered test was performed.

## Logic-only uniform qualification follow-up

The separate [uniform logic-only qualification](uniform-logic-qualification.md)
documents a single-core, explicitly armed test path for 1/2/3/4/8/16/32/720-row
finite chains with PCNT counts, descriptor boundary checks, checked
inactive bias/OE, terminal Faulted shutdown and an operator scope plan
including route-release behavior. It also records the ED052TC4 v2.0
XSTL/SPH hold-time discrepancy rather than assuming the validated
336/320/1 pulse counts are electrically equivalent. In PR #71 the routed
explicit 16-bit profile originally set CONF1 `0x189` (`TX_STOP_EN` set);
a diagnostic/control build showed that with multiple descriptors and
`TX_STOP_EN` set the parallel output froze after row 0 while the DMA
still consumed the chain. Clearing `TX_STOP_EN` (`EXPLICIT_CONF1 = 0x89`)
restored exact counts for staged instrument-free 1–720-row chains. The
native 8-bit profile retains auto-stop. All explicit 16-bit builds,
including the detached frame/stream benchmarks, now use CONF1 `0x89`;
earlier detached timings above were measured with `0x189` and are not
re-measured here. Detached timing-only logs do not establish row output.
The XSTL hold discrepancy, physical timing and powered stages remain
open. A bounded 2/8/49-chain uniform session sequence, EOF-descriptor
readback, exact bounded PCNT accumulation and operator procedure are
documented in the qualification document; operator-authorized
instrument-free logic-only sessions passed exact totals on 2026-12-18
(no powered/scope/optical qualification). Detached `0x89` benchmark logs
(`f216b5e`), profile rationale and termination audit are also recorded
there.

## TX_IDLE resolution, detached completion and stack budget

On 2026-12-18 the routed logic-only uniform probe on `417be7c` (ELF
`331720c8…`) recorded 1/2/32/720-row passes with exact non-wrapping PCNT
totals. All 16 in-flight 720-row samples had STATE=1 (TX_IDLE) and
INT_RAW=0x82a (total EOF clear) while CL, gated CL, LE, data and
OUTLINK_DSCR advanced at the expected cadence; INT_RAW became 0x1182a
only at linked-list completion. Source comparison (TRM v5.9, pinned HAL
`7d89def` PR #6641, Espressif I80 LCD over I2S, LovyanGFX and the vendor
Inkplate references) and residual `OUT_TOTAL_EOF`/descriptor behaviour
are recorded in [the transport contract](i2s-transport.md#tx_idle-semantics-and-explicit-progress-contract-2026-12-18).
The early-TX_IDLE fault guard was replaced by an OUTLINK_DSCR progress
watchdog that accepts any descriptor transition (including clearing to
0 near list exhaustion) and faults only after 500 µs unchanged while
total EOF is clear; existing producer, chain and session deadlines were
unchanged. The fixed 2120 µs slot takes the documented 20 µs launch
lateness through a pure host-tested wait contract, and only the detached
cycle path uses synchronous cycle-count nominal 1 µs guards.

After operator-authorized isolated attempts (recorded in the
[evidence README](evidence/explicit-cycle/README.md#detached-cycle-after-the-progress-contract))
the full 58-frame detached cycle passed on `b4d437a` (ELF `b2982a40…`):
frames 58, blocks 319, max_refill_us 1790, max_late_us 11, min_margin_us
41, max_handoff_us 168, uniform range 18075–18365 µs, image range
66071–66525 µs, elapsed 1,570,818 µs, final Faulted, no panel power or
routing. Main-stack high-water measured 6,444 / 47,344 bytes (40,900
free). One-shot explicit reports and benchmark tables were moved to
static storage; the outer wrapper frame fell from 18,816 to 1,520 bytes,
`main` from 4,912 to 1,040 bytes and `.stack` from 53,584 to 47,344
bytes. Physical timing, scope, rails and optical behavior remain open.


## Powered explicit optical proof of concept (2026-12-19)

The [optical PoC evidence record](evidence/explicit-optical-poc/README.md)
tracks the first powered integration of this engine. Source `4a75318`
(feature `explicit-optical-demo`, Normal single-core 40 MHz PSRAM,
`WordKernel::Positioned4` LUT4, archived lock `9acbab…`, release ELF
`b2caa394…`) composed the existing power supervisor, checked SPV
vertical sequencing, the fixed 58-frame plan (49 uniform + 9 image
frames), per-frame live rail verification and verified shutdown with the
explicit 16-bit transport.

The minimum additions were: a session-scoped internal DMA arena/descriptor
session with validated idle/pre-roll words (`0x0100` before power and
`0x0500` for each frame); a checked CKV GPIO/I2S route handover while
software output enable remains active (GPIO preloaded low before vertical
start, I2S DATA18 held high before the handover); the same finite-chain
completion, EOF-descriptor, progress/refill and producer-margin checks in
the powered row runner; and a routed logic-only self-check that samples
pad levels without requesting bias, OE, GMODE or SPV. The engine keeps the
existing 2120 us slot schedule, 1911 us paced blocks, 15 s scan budget,
50 ms chain deadline, PMIC/expander checks and 500 ms shutdown dwell.

Non-powered device regressions passed on `4a75318` with fresh boots:
normal and inverted `DETACHED CYCLE` (58 frames / 319 blocks, max refill
1838/1830 us, min margin 47/55 us, elapsed 1,564,919/1,564,895 us) and
normal/inverted routed `ARM EXPLICIT LOGIC` (pad masks `idle=0x02`,
`begin=0x02`, `vertical=0x0a`, `handover=0x0a`, `rows=0x02`,
`second_begin=0x02`, 30 image blocks, max refill 1809 us, min margin
19 us, max late 1 us, max handoff 160 us). Both logic checks left the
controller Faulted with verified cleanup; no bias/OE/SPV was requested.
Host formatting, Clippy, 189 default / 194 profiled tests and the target
feature matrix passed. The chart now includes three lines of fine text and
distinct single-pixel edge patterns on all four sides, with exact
inversion and updated independent lane-histogram coverage.

The ED052TC4 XSTL hold discrepancy is recorded as a functional-equivalence
contract in [panel timing](panel-timing.md#xstl-hold-contract-for-the-optical-proof-of-concept-2026-12-19);
electrical compliance remains unresolved without a scope/vendor
clarification. **No powered visual test has been run or authorized yet.**


On 2026-12-19 the operator authorized and confirmed fresh isolation for
one powered normal refresh of the reviewed exact ELF (`c69be52` /
`b2caa394…`). It returned Ok in 2,795,910 us with verified digital
shutdown and Idle: profile total 2,795,834 us (power-up 85,653; scan
2,008,351; shutdown 701,830; valid), 49 uniform frames (rows 851,635 us)
and 9 image frames (rows 572,372 us); explicit cycle frames 58, blocks
319, max refill 1681 us, max late 1 us, min margin 142 us, max handoff
162 us. No retry or fault occurred. See
[evidence](evidence/explicit-optical-poc/README.md). Operator visual
assessment and a separately authorized inverted refresh remain pending.


The separately authorized inverted refresh on the same reviewed ELF
returned Ok in 2,795,898 us with verified digital shutdown and Idle:
profile total 2,795,822 us (power-up 85,654; scan 2,008,338; shutdown
701,830; valid); 49 uniform frames (rows 851,638 us) and 9 image frames
(rows 572,371 us); explicit cycle frames 58, blocks 319, max refill 1681
us, max late 1 us, min margin 142 us, max handoff 163 us. No retry or
fault occurred. See
[evidence](evidence/explicit-optical-poc/README.md). The operator
inspected both physical images and reported that they look acceptable
("I think it looks ok"); formal optical/electrical measurement remains
open. See [RESULT.md](evidence/explicit-optical-poc/RESULT.md).

