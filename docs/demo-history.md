> **Archived demo experiments.** This document records historical experiments and commands retired in the consolidated driver. See [HISTORY.md](../HISTORY.md), [archive.md](archive.md) and [current testing](testing.md)/[current demo](demo.md).

# On-device demo target

The dedicated Cargo example `demo` uses the public board and framebuffer API, with one 460800-byte packed Gray4 image in PSRAM and one internal SRAM DMA row buffer. There is no separate display driver or extra image allocation.

Build:

```sh
cargo +esp build --release --example demo --features demo --target xtensa-esp32-none-elf -Zbuild-std=core
```

The example is checked by target CI. Confirm the original full-flash backup and ROM recovery before flashing. This is bring-up firmware with initial functional hardware evidence, not a qualified release. Perform the logic-only transport check and verify physical timing before first authorized powered testing.

UART0, 115200 baud. Boot performs digital standby and detached transport preparation before PSRAM setup. No refresh at boot. Commands are exact complete lines:

- `STATUS`: print board state.
- `ARM TIMING CHECK`: one-shot logic-only characterization, 32 rows at eight nominal guard settings; never qualifies powered demo.
- `ARM LOGIC CHECK`: run 32 fixed rows with only panel logic enabled; required before bias check.
- `ARM BIAS CHECK`: separately authorized one-shot bias ramp with OE low and no scan, immediately followed by checked shutdown; requires a successful logic check and Idle.
- `ARM DEMO NORMAL`: draw the native chart and refresh, only when Idle and both logic and bias checks have passed in this boot.
- `ARM DEMO INVERT`: draw its inverse and refresh under the same prerequisites.
- `RECOVER`: explicit containment attempt; does not rearm.

The chart has a white margin, black border, four distinct corner markers, eight native physical shade patches, one-pixel vertical and horizontal patterns, an 8-pixel checkerboard and black/striped bars. The host test checks shade values, orientation markers, native detail and exact bytewise inversion.

After refresh, serial reports elapsed microseconds, result and board state. Success requires verified digital shutdown, not measured physical rail voltage. Faults retain the board and prevent retries. The first two powered refreshes succeeded on the operator's device; see the [hardware evidence](testing.md#first-powered-hardware-result) and remaining validation gaps. The demo configures an independent 30-second system-reset watchdog; its actual timeout and retained-power recovery behavior still require hardware validation. No external images or assets are used.

## First hardware session

1. Build and flash the example after local review and checks of the exact commit, stage authorization and confirmation of flash backup/recovery. Record the commit SHA and boot output. No automatic powered refresh.
2. Send `ARM LOGIC CHECK`. The diagnostic uses the production DMA and GPIO path with WAKEUP and logic supply on, but leaves OE, GMODE, SPV, PWRUP and VCOM low. It sends 32 rows in adjacent pairs of AA, 55, 00 and FF (16 freshly staged and 16 repeated rows) and verifies the logic-only state around every row. Five exclusively owned PCNT units count CL rising edges, CL rising edges while SPH is low, LE rising edges, and CL rising edges while D0 or D1 is high at the ESP32 pads. Each row must match 336/320/1 and the expected 0 or 320 data-high counts; a mismatch reports the zero-based row index and measured counts, attempts containment and latches the fault. The counters are disconnected afterwards and are not used in ordinary refresh. It requires verified digital shutdown before reporting success. On error, stop and retain the complete serial log; no retries.
3. Compare CL, SPH and LE at the pads using suitable measurement equipment (expected 336 CL cycles per row, 320 while SPH low, one LE pulse). Check actual rail voltages and timing against the validated board baseline. The PCNT results measure edge counts, not pulse width, setup/hold, rail voltage or signal integrity. Use external measurements as needed; a successful count check alone is not authorization for bias testing.
4. Only after independent logic-only validation, physical timing verification, safety-relevant MMIO and watchdog/panic behavior review, and explicit operator authorization, send `ARM BIAS CHECK`. The shared production ramp establishes the checked bias state with OE low; it verifies PGOOD, PMIC PG and enable bits, relevant fault indicators and control readback, then immediately attempts ordinary ordered shutdown. No row, vertical scan, waveform, VCOM calibration or EEPROM write is issued. Capture rail conditions with suitable equipment during this transient operation where available; do not hold rails on while waiting for input. A successful result is digital evidence only. Stop and document the result; do not proceed automatically.
5. Only after separate bias-stage acceptance and explicit operator authorization, send `ARM DEMO NORMAL`, followed by `ARM DEMO INVERT` if successful and separately authorized. Record appearance, timings and digital shutdown evidence. A failed operation requires containment and investigation, not automatic retry.

Counter implementation uses only the pinned esp-hal PCNT Unit and frozen GPIO input-route APIs. No additional pins, raw register writes, or changes to the normal display resource bundle. Counter input routing occurs only after checked logic activation; pad detachment and power containment remain the responsibility of the production lifecycle. The expected counts matched the strict 32-row BSP hardware test recorded in [PR #40](https://github.com/marre/inkplate5v2-rs/pull/40#issuecomment-7716452230); rerun the strict test on each new firmware build because compiler layout can affect timing.

## Watchdog and reset behavior

At the pinned revision, [esp-hal init](https://github.com/esp-rs/esp-hal/blob/7d89defe15b838fd0171f168c84c5d684748b65a/esp-hal/src/lib.rs#L770) disables the RTC and both timer-group watchdogs. The demo explicitly enables TIMG1's main watchdog (Stage0 system reset, 30 seconds). TIMG0 is reserved for HAL's LACT monotonic clock. The watchdog is fed only at idle command boundaries and immediately before a bounded operation; not from a timer ISR, a row loop or a panic handler. Normal driver deadlines remain the primary containment mechanism. Thirty seconds is a conservative outer bring-up deadline, not a measured safe exposure time.

A panic or hang after watchdog setup will trigger a reset, not a guaranteed rail shutdown. The external expander and PMIC can retain state across MCU reset, and reset may disturb scan pads while rails are active. On every boot the demo performs board preflight and attempts retained-power containment before PSRAM initialization. A failed initialization cannot arm a refresh, and serial authorization is not retained across reset. No reset path is treated as verified off. The demo is for supervised bring-up only; if shutdown cannot be verified or the device stops responding, remove board power and investigate before trying again. Do not deliberately induce a panic or watchdog reset with high-voltage bias active. Validate watchdog/reset behavior with bias disabled first. The production library does not own application watchdog resources.

## Logic-only timing characterization

After local checks and review, boot and explicitly send `ARM TIMING CHECK` instead of `ARM LOGIC CHECK`. The same bounded logic-only lifecycle sends the four AA/55/00/FF rows at each of eight nominal post-EOF guards (0, 1, 2, 3, 4, 6, 8, 12 source periods; one period is 62.5 ns at the intended 16 MHz). All samples use the same compiled transport. No timing values can be supplied through the serial interface. Only SPH-low counts may vary; all 336 CL, one LE, D0/D1-high counts and logic checks must pass. Any impossible count, data mismatch, DMA or logic fault stops the sweep and attempts containment. Serial samples are printed only after verified digital shutdown; a failure reports the first hard failure and cleanup status. The completed sweep deliberately leaves the controller Faulted as a one-shot diagnostic lockout, even with verified shutdown. It never sets the powered demo prerequisite, never adjusts the normal guard or changes the exact acceptance criterion, and is not a successful ordinary logic check. Do not retry or arm the powered demo. The additional PCNT inputs are owned only by the demo and use frozen pad routes. Data-high counts do not prove ordering, physical setup/hold or all eight data lines.

## Bias-only diagnostic limits

The new command is not permission to energize the panel. It uses the same internal ramp helper as normal refresh, without calling output activation or the frame scanner. On success it reports `Bias check: Ok(()); <elapsed> us; state=Idle` and verifies digital shutdown. No deliberate extra dwell is added. A failure retains the primary and cleanup error and faults the board; remove power if shutdown is uncertain or the device becomes unresponsive. The demo invalidates bias acceptance whenever the logic check is rerun, and cannot arm either refresh without both successful stages. A successful bias check does not establish physical voltages, panel-side timing or authorization to refresh.

## Frame-boundary performance profile

The demo uses the demo-only `refresh_profiled` entry point, which shares the normal refresh implementation and reports timing only after successful verified shutdown. The production `refresh` entry point supplies a statically dispatched no-op observer. No additional per-row time samples, logs while powered, DMA register changes, I2C changes or shortened timing guards. After `Refresh: Ok(())` and `Digital shutdown verified`, expect `Profile (us): total=... power_up=... scan=... shutdown=... valid=true` and separate `Uniform: FrameProfile {...}` (49 frames) and `Image: FrameProfile {...}` (9 frames). Each group gives summed pre-rail, setup (includes row/table preparation before scan, vertical start and SPV), rows (includes encoding, staging, transfers and latches), settle and post-rail elapsed microseconds. In the optimized explicit path only frame 0 has a separate `rail_before` check (the fresh `enable_output`/first-frame check); each later frame's post-frame check is also its next frame's pre-check because no expander or PMIC write intervenes, so those boundary checks are counted in `rail_after` and `rail_before` is 0. SPV time is a subset of setup; do not add it again. Whole-scan time also includes frame-loop bookkeeping. These are elapsed CPU-observed phase durations, not physical pulse measurements. A regressing diagnostic clock marks the profile invalid without changing driver deadlines. No profile is returned on failed refresh. Compiler layout and timestamp overhead can change timing: rerun strict logic/bias and compare optical output under the existing authorization gates. Compare to the unprofiled 4.646743 s baseline; do not assume timing equality.

## CPU-only row benchmark

After local checks and review, boot the demo and use `BENCH ROWS` from Idle. Do not send any ARM commands. The existing command clears both authorization flags and fills the existing PSRAM framebuffer. No panel logic, bias, OE or DMA is requested by the benchmark. Boot preflight still applies.

Three rotated trials report eight columns, in microseconds:

1. Current direct-unrolled encoder plus bitwise pack.
2. Current encoder plus reversal LUT pack.
3. Fused scalar encoder.
4. Fused unrolled encoder.
5. Fused unrolled encoder with sequential output stores.
6. Variant 5 with constant final phase reuse.
7. Variant 1 plus simulated staging copy.
8. Variant 6 plus simulated staging copy.

All include phase setup and nine phases of 720 rows. Constant reuse prepares one zero row for the final phase and retains 720 iterations. Staging is a CPU memory copy into a separate local array, not actual DMA ownership or transfer. All candidates must match the existing encoder and packer for every row and phase before timing; None means equivalence failed. Host tests also exercise every four-pixel combination. No automatic selection, production changes, timing guard changes or powered test. Compiler layout, memory placement and transport overhead may affect live results. The 30-second watchdog remains unchanged. Record the exact commit, toolchain and complete serial result.

## Encoded image diagnostic (experimental)

Build with `--features encoded-demo` instead of `--features demo`. The host build script generates the normal chart using the same Rust pattern and encoding code. It embeds 1,935,360 bytes of phase-major DMA-ready rows (eight phases, 720 rows of 336 bytes per phase). Verify actual flash and application partition capacity before flashing. The ninth constant phase, cleaning and parking are generated by the driver, not stored in the image. PSRAM needs 2,396,160 bytes for the chart reference plus encoded scratch storage.

- `BENCH ENCODED`: CPU-only, Idle, clears both authorization flags. Reports Gray4 drawing and encoding times separately; compares all bytes to the flash image; measures three alternating flash/PSRAM row-copy trials; then draws the same chart directly into the encoded buffer and compares all bytes. Direct drawing includes initialization. No DMA or panel power requested.
- `ARM ENCODED FLASH` and `ARM ENCODED PSRAM`: after successful separate logic and bias checks and physical acceptance, explicitly authorize one complete refresh of the normal chart from the specified storage. Both check every encoded byte against the reference before power-up, consume the authorization flags, use the existing complete waveform and shutdown, and report frame-boundary profiles. PSRAM copy and verification are outside the timed refresh. Compare optical output against the normal chart. Re-run the staged checks before each encoded refresh. No automatic retry.
- `ARM DEMO NORMAL`: existing reference refresh with ordinary Gray4 encoding.

This is not yet a portable serialized file format or an API for arbitrary downloaded waveform data. The diagnostic only accepts bytes equivalent to the supplied Gray4 reference. No direct DMA access to flash or PSRAM is attempted. Actual DMA overlap, compiler variants, Wi-Fi coexistence and additional transport profiling are separate experiments. The strict logic check already exercises actual staged and repeated DMA transfers without bias; it is not an end-to-end rendering benchmark. The outer watchdog and all driver timeouts remain unchanged.

The strict `ARM LOGIC CHECK` also reports 16 staged and 16 repeated row durations (count, sum, min, max). Timestamps surround the actual stage/send/latch operation, excluding the PCNT setup, I2C checks and shutdown. Timing is CPU-observed, at microsecond resolution, not physical pulse-width measurement. The timing sweep remains a separate one-shot diagnostic and is not comparable to the strict check. No extra rows or changed guard values.

## LUT and DMA buffer comparisons

The additional commands run from Idle, clear both authorization flags, use the same repeating 16-bit Gray4 input as BENCH ROWS, and do not request panel logic or bias. Run each separately (the watchdog remains 30 seconds). All candidates process nine phases of 720 rows and must match the established logical encoder and physical packer, including zero padding. Three rotated trials report elapsed microseconds. The final zero phase is deliberately not skipped in these comparisons.

`BENCH LUTS` columns:

1. Generate one 8-bit table pair per phase in internal stack RAM; execute from flash (setup included).
2. Precomputed 8-bit tables in flash; execute from flash.
3. Precomputed 8-bit tables in internal DRAM; execute from flash.
4. Precomputed 32-bit tables in flash; execute from flash.
5. Precomputed 32-bit tables in internal DRAM; execute from flash.
6. Precomputed 8-bit DRAM tables; row kernel in IRAM.
7. Precomputed 32-bit DRAM tables; row kernel in IRAM.
8. Precomputed 32-bit DRAM tables; explicit little-endian u32 output into an aligned word array (flash kernel).

The table banks are 4608 and 18432 bytes each, with both DRAM banks present in this diagnostic build. Report includes eight addresses (flash8 bank, flash32 bank, DRAM8 bank, DRAM32 bank, flash8 function, flash32 function, IRAM8 function, IRAM32 function) to verify actual placement in the linked image. Compare emitted instructions to establish actual load/store widths. An IRAM annotation does not imply cache-off safety; PSRAM remains in use. These are row kernels, not the complete scan path.

`BENCH DMA` columns:

1. Fused encoder into a temporary row, HAL fill (includes length setup), per-row burst configuration, HAL descriptor prepare.
2. Same, but burst configured only once before timing.
3. Fused encoder directly into a dedicated DMA-capable buffer; fixed length and burst configuration before timing; HAL prepare each row.
4. Same direct encoder but omit prepare, purely to measure its CPU cost with no live DMA.

The diagnostic buffer is separate from the board's production buffer, is never published to any peripheral, and cannot start DMA. It adds 336 bytes of internal buffer storage plus descriptor/alignment overhead. Validate bytes and configured length before timing. No skipped prepare is permitted in the real transfer path based on this experiment. Differences measure CPU buffer work only; actual transport, register operations, FIFO drain and physical pulse timing are excluded. Compare against staged/repeated timing from the existing strict logic check.

The added table and code placement experiments increase RAM and firmware size. Record addresses, ELF section sizes, toolchain, exact SHA, serial results and actual flash partition capacity. No change to production transfer, waveform, guards or power sequencing is intended.

## Encoded traversal and streaming comparisons

With the encoded-demo feature, run `BENCH LOCALITY` separately from the other CPU-only commands. It uses the normal chart and reports the number of identical adjacent logical rows, out of 719 comparisons. Three rotated trials report four elapsed microsecond values:

1. Phase-major baseline (ordinary encoder and packer).
2. Row-major traversal, encoding all eight phases before advancing to the next source row.
3. Same, but explicitly copy the source row to a 640-byte internal scratch buffer first.
4. Phase-major traversal with exact adjacent-row equality checks and reuse of the previous encoded row.

All produce the identical phase-major encoded output and compare every result to the build-time chart outside the timed interval. The row-major methods trade sequential output writes for better input locality. The streaming measurement includes drawing one Gray4 row into internal scratch and encoding it into all eight output phases; it does not read or write the full Gray4 framebuffer. Compare streaming time to gray_draw_us + encode_us from BENCH ENCODED. The overall diagnostic firmware still reserves the full reference framebuffer for other tests. Row-major and streaming methods currently use eight phase table pairs (4096 bytes) plus row scratch on the stack; validate stack headroom on target. No new flash assets or additional PSRAM allocation. This is not a generic embedded-graphics tile renderer or compressed format. Host tests check normal/inverted equivalence and reject a wrong-sized output. The outer watchdog and all panel authorization requirements remain unchanged.

## Live transport profiling (opt-in)

Build with `--features transport-profile` (includes encoded-demo). This adds
CPU timestamps to the actual row sender, not to the CPU-only DMA benchmark.
Run the strict logic check first. Exact pad counts, all existing deadlines,
DMA ownership rules, guards, frame plan and power sequencing remain mandatory.
No extra clock edges, no timestamp between EOF observation and SPH release,
no serial output while powered. The profiling build changes timing and code
layout: do not infer physical equivalence from host tests or assume an
instrumented duration is the uninstrumented duration. Stop on any mismatch.

After successful checked shutdown the demo prints a TransportBreakdown with
staged/repeated counts and eight cumulative phase durations in microseconds:
pre-stop/check, reset, descriptor/link setup, FIFO readiness plus pre-TX guard,
TX start through SPH release, drain plus post-release guard, stop/fence, latch.
The staging copy and encoder are outside these buckets. Divide by the relevant
row count, not total rows. The strict check expects 16 staged and 16 repeated;
ordinary refresh expects 6529 staged and 35231 repeated; encoded refresh
expects 5810 staged and 35950 repeated. Compare the sustained rows with the
logic-only result, which has I2C checks and PCNT operations between rows.
Clock regression invalidates the profile; only completed rows are counted.
The non-profiling build has no added row timestamp calls or storage.

Do not flash before local checks and review of the exact revision. Run
separate logic/bias gates and explicitly authorize each powered comparison
only after confirming physical timing and rails. Existing A/B/C results
serve as uninstrumented baselines; no need to rerun CPU benchmarks.

## IRAM transport placement experiment

Build with `--features encoded-demo,iram-transport` (without transport-profile
for the initial comparison). The opt-in feature places the owned row transfer,
stop/check, reset, link-stop and latch functions in IRAM using the pinned HAL
ram attribute, and requests inlining of the small polling helpers. No change
to register operations, delays, timeout values, GPIO routes, buffer ownership,
waveform, PMIC checks or shutdown dwell. The original timing-sensitive
start_and_release function remains in IRAM unchanged. HAL calls may still
execute from flash; this does not establish cache-off safety.

Compare ordinary and encoded flash refreshes with the uninstrumented A/B
baseline on e790f524. Verify linked addresses and IRAM/DRAM section sizes with
the Xtensa ELF tools; record toolchain and exact SHA. Rerun the strict logic
check and verify physical timing before independently authorizing bias/refresh.
No assumption that faster code preserves SPH placement or optical response.
If a mismatch occurs stop, record the error and do not proceed. No new
production default selected until device evidence and review. For a secondary
diagnostic only, combine iram-transport with transport-profile; the resulting
timestamps perturb the row timing and are not directly comparable with the
uninstrumented run.

### IRAM guard characterization

On intended revision 5747d2db (ELF identity not supplied), the operator
reported a strict logic failure at guard 1: CL=336, SPH-low=319, LE=1,
verified digital cleanup and Faulted. The subsequent logic-only sweep
reported the following counts, identical for patterns AA,55,00,FF:

| Guard | SPH-low |
| --- | ---: |
| 0 | 317 |
| 1 | 319 |
| 2 | 320 |
| 3 | 321 |
| 4 | 322 |
| 6 | 324 |
| 8 | 326 |
| 12 | 330 |

All 32 rows had CL=336, LE=1 and expected D0/D1 counts; digital shutdown
verified, state Faulted. Select guard 2 as the IRAM-only candidate. Both
normal row paths and the strict diagnostic use the same constant; the
original build retains guard 1 and the sweep retains its explicit guards.
This intentionally supersedes the earlier unchanged-guard experiment.
The correction itself changes the binary, so rerun strict checks on the
new exact build. No bias or powered refresh on a count mismatch. Combined
profiling/IRAM builds also require independent timing validation. The
sweep does not prove physical timing or qualify powered operation.

## Lean transport experiment

Build with `--features encoded-demo,lean-transport` (includes iram-transport,
not transport-profile). Compare with the corrected IRAM baseline 99a50ff7:
3652230 us total, 2871727 us scan, 1843317 us uniform rows, 492414 us image rows.
This feature omits duplicate explicit pre-row stop commands for staged rows
but retains the full stopped predicate, fence, and explicit post-row stop.
The previous stop is established by routing or successful finite completion;
staging changes only buffer contents and cannot start DMA. Errors continue
to request explicit stop, retain ownership and fault the owner.

Ordinary bounded polls use the initial timestamp as the initial deadline
check rather than immediately sampling the timer again. Fresh completion
time checks, periodic checks (256 polls), finite poll cap and zero-timeout
rejection remain. A status error on the initial sample may now be reported
before a clock error; it is still a failure, never permission to proceed.
The separate EOF-to-SPH edge wait, all physical guards (including IRAM
candidate guard 2), reset, descriptor checks, FIFO/drain predicates and
power lifecycle remain unchanged. Host tests check immediate-success
clock read count, timeout on late completion, periodic expiry, zero timeout,
clock regression and stalled clock. No claim of cache-off safety.

The previous IRAM strict check passed 32 rows 336/320/1 and the encoded
refresh completed digitally. Optical confirmation, exact ELF identity
and physical timing/rail measurements remain outstanding. New build
layout may shift SPH timing: after local checks and review of the exact revision, perform
the strict logic-only check first, stop on any mismatch, use the separate
timing sweep if needed, and independently authorize each powered stage.
Do not enable additional instrumentation for the first comparison.

The operator's lean-transport comparison on intended 05b7ec6a succeeded:
32 strict logic rows at 336/320/1, staged 16 rows in 867 us, repeated 16
in 778 us, bias check 773017 us, encoded refresh 3541730 us (scan 2761229,
uniform rows 1755128, image rows 470018, shutdown 701888). Visual appearance
accepted. Exact ELF identity and physical rail/pad measurements not supplied.
Compared with IRAM-only, 110500 us (3.03%) elapsed reduction.

The shared row-attempt sequencing now has host operation-trace tests for
first/subsequent staged rows, repeated rows, preflight failure, explicit stop
failure, invalid ownership/guard and transfer failure. The target adapter
uses that same sequencing, with unchanged low-level reset, descriptor,
DMA and pin operations. This is a timing-sensitive refactor; repeat strict
logic checks and optical validation after local checks and review of the exact revision.

See [performance wrap-up](performance.md) for historical comparisons and consolidation decisions.

## Explicit optical proof-of-concept demo (feature `explicit-optical-demo`)

Build the standalone optical PoC firmware (single-core Normal 40 MHz PSRAM,
LUT4 explicit DMA, native waveform and power lifecycle):

```sh
cargo +esp build --release --example demo \
  --features explicit-optical-demo \
  --target xtensa-esp32-none-elf -Zbuild-std=core --locked
```

Enabling `explicit-optical-demo` together with `explicit-psram-80` is a
compile error; the feature implies `explicit-input-controls`,
`explicit-normal-control` and `explicit-uniform-logic` and keeps APP off.
The example still boots inert, performs checked standby/PSRAM probes and
never refreshes automatically. Its menu adds:

- `ARM EXPLICIT LOGIC NORMAL` / `ARM EXPLICIT LOGIC INVERT`: one-shot
  routed logic-only check (3.3 V logic + clock gate, twelve explicit lanes
  driven, bias/OE/GMODE/SPV inactive). It reports pad masks, a complete
  30-block LUT4 image frame, scheduling margins and terminal Faulted
  cleanup. Reset is required afterwards.
- `ARM EXPLICIT NORMAL` / `ARM EXPLICIT INVERT`: powered refresh of the
  native grayscale chart using the explicit engine. These are
  independently armed commands, not boot behavior; each requires explicit
  operator authorization after prior staged validation and an independent
  30 s watchdog. After a successful refresh, verified shutdown plus
  confirmed DMA stop/pad detach ends the active session and returns the
  board to Idle, so another explicit refresh can run during the same boot
  without a reset, reusing the persistent DMA storage initialized once per
  boot. A failure remains Faulted and requires reset. A successful result reports `Explicit refresh: Ok`, the
  refresher profile, uniform/image frame groups, explicit cycle metrics
  (frames, blocks, elapsed, max refill, max lateness, minimum producer
  margin, max handoff and per-frame ranges), `Digital shutdown verified`
  and `state=Idle`. Failures retain primary and cleanup evidence and never
  retry.
- After a terminal logic check or fault, `STATUS`/`RECOVER` remain
  available and reset is required; completed powered refreshes remain
  repeatable while Idle.

The native chart now adds three lines of fine text near the bottom and
distinct single-pixel features along all four inner edges in addition to
the white margin, black border, eight grayscale patches, one-pixel stripes,
8-pixel checkerboard, bars and corner markers. `ARM ... INVERT` produces
its exact complement. `DETACHED CYCLE INVERT` and `DETACHED PREFILL
INVERT` provide the corresponding detached changed-content controls.

Before the first powered visual test: run the detached normal/inverted and
routed logic normal/inverted checks on the exact build, record the ELF
SHA-256, then obtain explicit operator authorization (normal and inverted
are separate stages). Do not send a powered command while the board is
Faulted or without the reviewed authorization. See the
[optical evidence record](evidence/explicit-optical-poc/README.md) for the
recorded non-powered results and remaining XSTL/measurement limitations.


### 2026-12-19 powered normal run

On exact reviewed ELF `b2caa394…` (`c69be52`) the operator authorized one
`ARM EXPLICIT NORMAL` after fresh isolation. It reported
`Explicit refresh: Ok(()); 2795910 us; state=Idle`,
`Digital shutdown verified`, profile total 2,795,834 us (scan 2,008,351,
shutdown 701,830, valid) and cycle frames 58 / blocks 319 with max
refill 1681 us, max late 1 us, min margin 142 us and max handoff 162 us.
The operator separately authorized the inverted refresh, which returned
the same Ok/verified-shutdown result, and judged both physical images
acceptable. See [result](evidence/explicit-optical-poc/RESULT.md).


The separately authorized inverted run on the same ELF returned
`Explicit refresh: Ok(()); 2795898 us; state=Idle`, `Digital shutdown
verified`, profile total 2,795,822 us (scan 2,008,338, shutdown 701,830,
valid) and cycle frames 58 / blocks 319 with max refill 1681 us, max late
1 us, min margin 142 us, max handoff 163 us. See
[evidence](evidence/explicit-optical-poc/README.md).

### 2026-12-19 optimized explicit path run

On exact source `1128ac1` / ELF `c2e9af2c…`, fresh-boot non-powered
detached/routed checks passed and separately booted powered
`ARM EXPLICIT NORMAL`/`ARM EXPLICIT INVERT` returned Ok with verified
digital shutdown and Idle. Normal: serial 2,519,834 us, profile total
2,519,752 us (power-up 85,665; scan 1,734,411; shutdown 699,676; valid),
SPV 96,420 us and frame-boundary rail checks 146,992 us; inverted:
2,519,840 us, profile total 2,519,758 us (scan 1,734,418; shutdown
699,676), same cycle maxima (58 frames / 319 blocks, max refill 1,677 us,
max late 4 us, min margin 147 us, max handoff 162 us). This is 276,076 us
(9.87%) faster than `c69be52` with unchanged rows/waveform/timing guards.
The SPV transition now uses the documented six-transaction check-frequency
reduction and requires independent review; operator visual confirmation
of the new panel outputs is pending. See
[optimized evidence](evidence/explicit-optical-poc/README.md#optimized-explicit-refresh-results-1128ac1-2026-12-19).

### 2026-12-19 repeatable same-boot explicit runs

Final exact source `66e058b` / ELF `60a0456d…` (`explicit-optical-demo`,
normal/40 MHz single-core/LUT4) passed fresh-boot non-powered detached and
routed logic normal/inverted checks and then two powered refreshes on one
flash/boot with no reset between them: `ARM EXPLICIT NORMAL` returned Ok
2,519,920 us and `ARM EXPLICIT INVERT` returned Ok 2,519,876 us, both with
verified digital shutdown, Idle before/after (`STATUS`) and the completion
message `Explicit refresh complete; board Idle and ready for another
explicit refresh`. Normal profile total 2,519,837 us (scan 1,734,538;
shutdown 699,703); inverted 2,519,793 us (scan 1,734,543; shutdown
699,703); cycle maxima 58 frames / 319 blocks, max refill 1,681/1,693 us,
max late 0 us, min margin 154/133 us, max handoff 175 us. The HAL static
DMA storage is initialised once per boot and reused after verified
stop/detach/shutdown; the explicit microsecond helper is in IRAM to avoid
flash-cache timing sensitivity; no waveform, row timing, guard, frame
plan, DMA deadline or dwell changed. Operator visual confirmation of the
final outputs, independent review of the SPV relaxation and XSTL/physical
limits remain open. See
[repeat evidence](evidence/explicit-optical-poc/README.md#repeatable-explicit-refreshes-66e058b-2026-12-19).
