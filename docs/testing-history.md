> **Archived testing history.** This document records historical experiments and commands retired in the consolidated driver. See [HISTORY.md](../HISTORY.md), [archive.md](archive.md) and [current testing](testing.md)/[current demo](demo.md).

# Testing and hardware validation

[AGENTS.md](../AGENTS.md) governs safety and merge requirements. See [development](development.md) for setup and CI commands, [API](api.md), [panel timing](panel-timing.md) and [I2S transport](i2s-transport.md) for the contracts under test.

## Verification levels

| Level | Evidence | Does not establish |
| --- | --- | --- |
| Host tests | Image layout, waveform encoding, frame plans, pure timing calculations, state transitions and injected errors | Real GPIO timing, DMA, rail voltage or optical output |
| ESP32 library check | Target-specific types, feature gating and HAL compatibility | Firmware linking, booting or electrical correctness |
| Linked demo and boot, no panel power | Actual build/boot and explicitly observed safe initialization | Successful scan or optical result |
| Logic-only instrumented checks | Measured clocks, data ordering, latch and routing where observed | Bias rail safety or optical quality |
| Authorized powered test | Observed operation on a specific device and revision | All devices, environments or temperatures |

## Automated testing

Run the exact CI checks documented in [development.md](development.md). Keep host tests deterministic; use controlled time and narrow mock interfaces for hardware interactions. Test success, boundary values, repeated use, and failure before and after each relevant state transition. For I2C, include failures where a write may already have reached the device. For DMA, cover bounded wait, descriptor errors, stop failure, and ownership retention. For cleanup, verify attempts continue where required, original and secondary errors remain visible, and uncertain state does not authorize another scan. Check unrelated expander bits are preserved.

Use independent expected values, protocol traces or documented reference vectors with compatible provenance; don't derive every expected result from the production algorithm. Cover image size, edge clipping, nibble ordering, every shade and phase, physical packing/padding and frame ordering. Add regression tests for concrete bugs before or with the fix. Never weaken a test to hide a failure. Host mocks are intentionally limited models, not electrical simulations.

## Device validation gates

The separate [explicit uniform logic-only qualification](uniform-logic-qualification.md)
separates instrument-free 1/2/3/4/8/16/32/720-row functional checks from
physical scope qualification. Each requires explicit authorization. A
functional pass leaves the physical gate open. On 2026-12-18 the final
PR #71 candidate passed staged instrument-free 1–720-row counts after
clearing the explicit 16-bit profile's `TX_STOP_EN`; this does not
authorize bias/powered testing or establish physical timing. The
experiment remains logic-only; bias, OE, SPV and refresh are not
authorized there.

Local builds and supervised device tests may proceed after local review
and relevant local checks. CI and independent Codex review are merge
requirements. Each hardware stage still requires its own authorization,
preflight, recovery plan and stop conditions.

Current development is staged; this document does not authorize energizing hardware. Do not flash unreviewed firmware, bypass power checks or perform VCOM calibration/EEPROM writes. Establish exact board revision and jumper configuration, recovery capability (known-good full-flash backup and ROM recovery), a reviewed build and a safe test procedure before device work.

Advance only with explicit operator authorization for the relevant stage, successful earlier gates and documented acceptance criteria:

1. Build and link the intended diagnostic firmware; check serial recovery and boot behavior with panel drive and bias disabled.
2. Verify retained-state containment, digital standby, detached pads and bounded I2C/transport operations using the reviewed logic-only path. Check measured timing and physical pad behavior against the documented sequence where instruments are available. Digital PGOOD is not a rail measurement.
3. Use a separately reviewed staged bias/power procedure, only when authorized. Verify required logic and bias checks, rail conditions with appropriate measurement where available, and shutdown. If necessary evidence is unavailable, stop and document the gap.
4. Only after the preceding gates, authorize a full refresh. Verify native and inverse test charts, black/white and eight physical gray shades, edge/row alignment, repeated updates and shutdown. Compare against the observed EPDPi baseline, not its implementation. Check timing, interrupt/Wi-Fi coexistence, and reboot/deep-sleep recovery as separate tests.
5. Stop on unexpected signals, timing, optical artifacts, faults or uncertain power. Use the reviewed recovery procedure; never automatically retry an uncertain powered operation. Do not claim that a reset or successful host test made the hardware safe.

## Permanent demo target

Maintain a reproducible demo/test firmware once the reviewed board API and hardware path exist. The demo is an application of the BSP, not a second driver; it should use public APIs, provide clear serial diagnostics and require explicit arming before powered tests. Keep normal boot non-energizing and preserve application ownership of unused resources. Provide native 1280 × 720 patterns with labeled gray steps, alignment marks, thin lines, black/white areas, inversion and repeated refresh. Record build/flash commands and expected output in this document when the target is implemented. The implemented demo, build instructions and explicit serial commands are documented in [demo.md](demo.md).

## Classic ESP32 evidence

Follow [ESP32 engineering guidelines](esp32-guidelines.md) for silicon revision, register ordering, DMA memory, cache and multicore constraints. Resolve safety-relevant MMIO uncertainties before powered validation; record actual chip and clock evidence and application coexistence limits. Do not exercise unsupported concurrent flash/cache-off or sleep operations during powered scans.

## Evidence record

For each hardware test record date/operator, exact commit and build configuration, toolchain/dependency versions, board/panel revision and jumper state, test stage/authorization, test pattern, observed digital states, measurements with units and measurement method, errors and cleanup result, and photo/trace references where available. Explicitly label missing measurements and untested behavior. Report actual refresh and scan timings separately where instrumented. Keep evidence tied to the tested revision; the separate EPDPi results are comparison data only.

## First strict logic-only hardware result

Operator report, 2026-12-14, [PR #40](https://github.com/marre/inkplate5v2-rs/pull/40#issuecomment-7716452230), inferred build revision 4b78753460306d99dc14e94445411d8b4fcd5f51 (serial log has no embedded build hash), merged as 07052f4bcd4980422d5c61953e347e3ea97a8e04 after green CI #120 and independent Codex review. The strict check completed 32/32 rows with CL=336, SPH-low=320, LE=1 and D0/D1-high counts matching the four patterns on every row; 756716 us elapsed; Idle, bias never requested, verified digital shutdown. The characterization in the same PR identified one nominal source-period guard as the matching setting. Exact running ELF hash, full toolchain/dependency resolution, board/jumper confirmation and physical timing/rail measurements remain to be recorded. At this milestone no powered test had been performed. The subsequent bias and refresh results are recorded below. No timing or transport modifications are implied by this evidence.

## First powered hardware result

Operator report on 2026-12-14, [PR #41](https://github.com/marre/inkplate5v2-rs/pull/41#issuecomment-7716801463). Inferred tested head 6206ad4c2a40b3043b08450a7cd8013197d1d6bf, merged as c008677a5958a1dc9646fc721d59490083a24843 after green CI #123 and independent Codex review. The log does not embed a commit or ELF hash.

| Operation | Reported duration | Result |
| --- | ---: | --- |
| Initialization | Not reported | Idle, 4194304 bytes PSRAM |
| Strict logic check | 752007 us | 32 rows, 336/320/1, expected data counts, Idle |
| Bias check | 786791 us | Verified digital indicators and shutdown, OE never requested, no scan, Idle |
| Full refresh 1 | 4769854 us | Ok, digital shutdown verified, Idle |
| Full refresh 2 | 4769852 us | Ok, digital shutdown verified, Idle |

An earlier rejected command demonstrates rejection in this session, but its exact text was not reported. The operator described the optical result as looking good. The specific refresh commands, individual shade/alignment observations, photographs, measured rail voltages and physical pulse timing were not supplied. Full-refresh timings include power cycling and are not scan-only measurements. This is initial functional evidence on one device, not release qualification. Board/jumper confirmation, toolchain/dependency evidence, scope/rail measurements, watchdog/reset behavior, explicit stage authorization records, temperature range and application coexistence remain open. No change to the tested firmware is implied. Preserve the staged gates and do not optimize before establishing a stable baseline.

## Uniform-row reuse benchmark

[PR #43](https://github.com/marre/inkplate5v2-rs/pull/43#issuecomment-7716998524), inferred tested head b028286e5e7cdbe3182a02a37b5bd20d394fb029, merged as 21f4973c32ef79a98feb9b32dfcddb823e99b393 after green CI #126 and independent Codex review. Logic check 751708 us (32 rows, 336/320/1, including repeat path), bias check 786839 us, refresh 4646747 and 4646739 us, both verified digital shutdown and Idle. [Operator confirmed optical appearance](https://github.com/marre/inkplate5v2-rs/pull/43#issuecomment-7717018330). Mean full refresh 4.646743 s versus 4.769853 s, 123110 us saved (2.58% elapsed time reduction). Exact running ELF hash, physical measurements and stage authorization record remain unverified. Next measurement: frame-boundary profile, before changing I2C or transport further.

## Profiled refresh baseline

[PR #44 hardware report](https://github.com/marre/inkplate5v2-rs/pull/44#issuecomment-7717539757), inferred tested head e452336744c080ac0cf96b0ac5afb6b3e77ac6de, merged as 44e893fb5e6a1ca562b2832fc70ff171bc21f214 after green CI run 49418502017 and independent Codex review. Operator reported 32/32 strict logic rows (751497 us), bias check (786851 us), two successful refreshes (4721008/4721016 us), all Idle with verified digital shutdown, and good optical appearance. Exact running ELF hash, physical rails and pulse-width evidence, command/authorization record and toolchain/board details remain unverified.

| Mean phase (us) | Measured |
| --- | ---: |
| Full refresh (outer timer) | 4721012 |
| Power-up | 96539 |
| Panel scan | 3922769 |
| Uniform frames (49) | 2536763.5 |
| Uniform pre/post rail checks | 328686.5 |
| Uniform setup (includes SPV) | 299474.5 |
| Uniform SPV (subset of setup) | 290173 |
| Uniform rows | 1896500.5 |
| Image frames (9) | 1385138 |
| Image pre/post rail checks | 63193 |
| Image setup (includes SPV) | 55689 |
| Image SPV (subset of setup) | 53364 |
| Image rows | 1263660 |
| Shutdown | 701608 |

Outer elapsed is 74269 us (+1.60%) above the unprofiled #43 benchmark; timestamp and compiler-layout effects are not isolated. The separate EPDPi baseline has different measurement boundaries and verification semantics. Prioritize a narrow paired-read experiment: repeated fresh snapshots dominate the rail checks and SPV operations; preserve all checked values and their order. Compare against this profiled revision before touching DMA descriptor handling or encoding.

## Paired expander reads benchmark

[PR #45 first hardware report](https://github.com/marre/inkplate5v2-rs/pull/45#issuecomment-7717643422) and [repeat report](https://github.com/marre/inkplate5v2-rs/pull/45#issuecomment-7717727580), inferred heads 0eacb7f295f0d68451ec6b66cde033b575b540cd and c201b93194c5add3b98609309c9fcf4bba9bb8d6 (the latter only reformats a test helper). Merged as bf476c1b3236ad3fc70c1608dd4fcfac6c61e23b after green CI run 49421418631 and independent Codex review. Both logic checks passed in 691576 us, bias checks in 773552/773549 us; four refreshes succeeded with verified digital shutdown and Idle. Operator confirmed good appearance in the first session. Mean outer elapsed 4480681.75 us, 240330.25 us (5.09%) below #44; both sessions have the same mean scan time, 3702128 us. Exact running ELF hash, physical measurements, explicit command/authorization record and toolchain/board details remain unverified.

| Mean phase (us) | Measured |
| --- | ---: |
| Full refresh (outer timer) | 4480681.75 |
| Panel scan | 3702128 |
| All pre/post rail checks | 282324 |
| All SPV (subset of setup) | 233652 |
| Uniform rows | 1896545 |
| Image rows | 1262946.5 |

The rail and SPV savings account for 219440.5 us of the 220641 us scan reduction. Row processing is essentially unchanged. Use this baseline for the next narrow transport experiment; do not treat the separate historical sender timings as identical measurement boundaries.

## Rejected encoder experiment (#47)

[Hardware report](https://github.com/marre/inkplate5v2-rs/pull/47#issuecomment-7718161667), inferred head 84e1ffdcf829c4a2e37dbe96aaa53c88929edf31. Strict logic check 691554 us, bias check 773397 us and two successful refreshes 4801734/4801730 us; verified digital shutdown, Idle. Exact ELF identity, optical result for this revision and physical measurements unverified. Mean full refresh 4801732 us (+412608 us, 9.40% regression from #46), image row loop 1593706 us (+411329 us, 34.79%), uniform row loop 1882524.5 us (+368.5 us). CI green but PR rejected and closed without merge; no review needed for rejected candidate. Whole-build profile does not isolate encoder execution from other image-row processing. Benchmark candidates in one CPU-only build before changing production again. #46 remains the baseline (4389124 us outer; 1182377 us image rows). No powered test requested for CPU benchmark.

## CPU-only row benchmark (#48)

Operator reported `CPU-only row benchmark (us): Some([[524008, 515968, 718218, 428623, 354547, 321579], [524007, 515967, 718216, 428623, 354547, 321578], [524006, 515968, 718219, 428623, 354547, 321578]]); state=Idle` on inferred head 40b7996a6938651c33d7bd21e2d820a083e5de7a. No powered operation was reported. Candidate equivalence passed before timing. Exact running ELF hash and toolchain details remain unverified.

| Variant | Mean (us) |
| --- | ---: |
| Production encoder | 524007.0 |
| Split scalar | 515967.7 |
| Grouped unroll (#47) | 718217.7 |
| Direct unroll | 428623.0 |
| Bitwise pack | 354547.0 |
| Reversal LUT pack | 321578.3 |

Direct unrolling saves 95384 us (18.20%) in the setup-inclusive encoder workload; grouped unrolling instead costs 194210.7 us (37.06%). Reversal LUT saves 32968.7 us (9.30%) in the separate packing workload. The exact instruction-level reason for grouped regression is not established. Prefer direct unrolling, then separate LUT packing evaluation in production. CPU-only results do not establish live refresh savings or optical/physical equivalence. No automatic selection or production change in this benchmark.

## Partial power and long uptime

[Soldered #297](https://github.com/SolderedElectronics/Inkplate-Arduino-library/issues/297)
reports a 5 V2 partial state and a later **10 V2** reproduction requiring
VIN removal. Different recovery outcomes preclude diagnosing a permanent
wedge from a single sample. Treat 0xa0 as raw PG, including when ENABLE
is zero and the pin low. Never accept it as ready or discharged. Keep
polling only inside the existing ramp/discharge budgets. Startup timeout
retains the last sampled PG, discharge timeout retains PG, ENABLE and
combined pin state. None means no complete sample. INT1/2 fault reads
can acknowledge status. Do not retry reads for logging after a bus error
or wake a sleeping device for diagnostics.

After a fault keep the controller latched. Verified digital containment
permits operator assessment for explicit recovery and fresh initialization.
Persistent partial power through discharge timeout or uncertain shutdown
requires operator isolation of all supplies including USB and battery
before further attempts. A reset or later low PGOOD cannot clear that gate.

[Soldered ESPHome #5](https://github.com/SolderedElectronics/Soldered-Inkplate-ESPHome/pull/5)
reports a truncated microsecond deadline. Exercise the shared DMA wait
across 2^32 µs, above it and near u64 exhaustion. Regression fails closed.
Require separate authorized soak evidence across 71.6 minutes and beyond
the reported failure window. These are behavioral regression inputs only.

## Explicit optical proof-of-concept non-powered evidence (2026-12-19)

Source `4a7531834b6be6120d3fe61d4536eb95e85d8371`, archived lock
`9acbab9a…`, release ELF `b2caa394…` (`explicit-optical-demo`, Normal
single-core 40 MHz PSRAM, LUT4) booted with `Initialize: Ok(()); state=Idle`
and both 4 MiB PSRAM probes on the ESP32 v3.1 board. One command per fresh
reset boot:

- `DETACHED CYCLE` (normal) and `DETACHED CYCLE INVERT`: Ok/Faulted,
  58 frames / 319 blocks. Normal: max refill 1838 us, max late 10 us, min
  margin 47 us, max handoff 191 us, uniform 18,004–18,350 us, image
  66,029–66,394 us, elapsed 1,564,919 us; inverted: 1830/10/55/191 us,
  18,004–18,344 / 66,029–66,376 us, 1,564,895 us. No panel power or pad
  routing.
- `ARM EXPLICIT LOGIC NORMAL` and `... INVERT`: Ok/Faulted; pad masks
  `idle=0x02`, `begin=0x02`, `vertical=0x0a`, `handover=0x0a`, `rows=0x02`,
  `second_begin=0x02`; 30 LUT4 image blocks, max refill 1809 us, min margin
  19 us, max late 1 us, max handoff 160 us; 677,913/677,915 us whole
  operation including logic cleanup. Bias, OE, GMODE and SPV were never
  requested; both normal/inverted chart frames exercised the changed image
  path. Logs and details: [explicit optical PoC evidence](evidence/explicit-optical-poc/README.md).

Host checks: fmt, Clippy, 189 default and 194 profiled tests, plus the
ESP32 library/examples feature matrix passed. The chart's fine text/four
edge features, bytewise inversion and independent lane histogram are
host-tested. **No powered refresh, visual observation, rail-voltage or
physical timing measurement has been performed or authorized.** The XSTL
240-period datasheet bound remains unresolved; see the functional
equivalence contract in [panel timing](panel-timing.md#xstl-hold-contract-for-the-optical-proof-of-concept-2026-12-19).


## First powered explicit normal and inverted refreshes (2026-12-19, operator visual acceptance)

Operator confirmed fresh isolation/power cycle and authorized exactly one
`ARM EXPLICIT NORMAL` on exact source `c69be52` / ELF `b2caa394…` after
green CI and independent Codex review (no findings). Boot was Idle with
Normal 40 MHz PSRAM and both probes passed. The refresh returned
`Ok(()); 2795910 us; state=Idle`, `Digital shutdown verified`, profile
total 2,795,834 us (power-up 85,653; scan 2,008,351; shutdown 701,830;
valid=true), 49 uniform frames (rows 851,635 us; SPV 197,341 us;
rail-before/after 117,194/118,693 us) and 9 image frames (rows 572,372 us;
SPV 37,573 us; rail-before/after 21,719/25,069 us). Explicit cycle:
frames 58, blocks 319, elapsed 2,008,359 us, max refill 1681 us, max late
1 us, min margin 142 us, max handoff 162 us. One-shot notice printed; no
retry, reset or fault occurred. Log:
[powered normal](evidence/explicit-optical-poc/c69be52-powered-normal40.log).
Operator visual assessment and the separately authorized inverted refresh
remain pending; physical pulse/rail measurements and XSTL datasheet
compliance remain open.


The separately authorized inverted refresh on the same exact ELF
(`b2caa394…`, source `c69be52`, fresh boot after the operator powered the
board) returned `Ok(()); 2795898 us; state=Idle`, `Digital shutdown
verified`, profile total 2,795,822 us (power-up 85,654; scan 2,008,338;
shutdown 701,830; valid=true), 49 uniform frames (rows 851,638 us; SPV
197,337 us; rail-before/after 117,200/118,694 us) and 9 image frames
(rows 572,371 us; SPV 37,576 us; rail-before/after 21,717/25,069 us).
Explicit cycle: frames 58, blocks 319, elapsed 2,008,346 us, max refill
1681 us, max late 1 us, min margin 142 us, max handoff 163 us. One-shot
notice printed; no reset, fault or retry occurred. Log:
[powered inverted](evidence/explicit-optical-poc/c69be52-powered-invert40.log).
Two pre-command espflash connection attempts failed while the board was
powered off and sent nothing; after power-up the fresh run proceeded.
The operator inspected both physical images and reported that they look
acceptable ("I think it looks ok"). Physical pulse/rail measurements,
formal optical/grayscale scoring and XSTL datasheet compliance remain
open; see the [result summary](evidence/explicit-optical-poc/RESULT.md).

## Explicit optical optimization checks (2026-12-19)

Source `1128ac1cc63da48f7811afea2aa0b12129347e4d`, archived ELF
`c2e9af2c…`, archived lock `dfc1ea57…`, built with
`explicit-optical-demo` (Normal 40 MHz single-core, LUT4) after format,
Clippy, 194 default and 199 feature-matrix host tests passed. The explicit
path now shares one full frame-boundary rail verification (fresh before
frame 0 and after each frame), uses the six-transaction scan-only SPV
transition with full configuration checks retained at frame boundaries,
and reuses the fresh inactive discharge sample before the 500 ms settle.
The SPV check-frequency reduction requires independent review; no
waveform, row cadence, timing guard, frame plan, DMA deadline or dwell
changed.

Fresh-boot non-powered stages passed: `DETACHED CYCLE` normal/inverted
(58 frames / 319 blocks; max refill 1845/1831 us, max late 19 us, min
margin 26/40 us, max handoff 163/162 us; elapsed 1,567,525/1,567,501 us),
`ARM EXPLICIT LOGIC` normal/inverted (masks
`0x02/0x02/0x0a/0x0a/0x02/0x02`; 30 blocks; max refill 1811/1812 us, min
margin 18 us, max late 1 us, max handoff 162/164 us; 675,775/675,770 us).
Logs: [evidence README](evidence/explicit-optical-poc/README.md#optimized-explicit-refresh-results-1128ac1-2026-12-19).

Separate fresh-boot powered refreshes also passed with verified digital
shutdown and Idle:

- `ARM EXPLICIT NORMAL`: serial Ok 2,519,834 us; profile total 2,519,752
  (power-up 85,665; scan 1,734,411; shutdown 699,676; valid=true); 49
  uniform + 9 image frames; cycle 58 frames / 319 blocks, max refill 1,677
  us, max late 4 us, min margin 147 us, max handoff 162 us. Log:
  [normal](evidence/explicit-optical-poc/1128ac1-powered-normal40.log).
- `ARM EXPLICIT INVERT`: serial Ok 2,519,840 us; profile total 2,519,758
  (power-up 85,664; scan 1,734,418; shutdown 699,676; valid=true); same
  cycle maxima. Log:
  [invert](evidence/explicit-optical-poc/1128ac1-powered-invert40.log).

Against `c69be52`, full refresh fell 276,076 us (9.87%), scan 273,940 us
(13.6%), SPV 138,494 us, frame-boundary rail checks 135,683 us, shutdown
2,154 us; rows were unchanged (1,423,940 us total). Operator visual
confirmation of these optimized outputs, physical pulse/rail measurements,
independent review and XSTL datasheet compliance remain open; see
[result](evidence/explicit-optical-poc/RESULT.md#follow-up-optimization-2026-12-19-source-1128ac1).

## Repeatable explicit refreshes in one boot (2026-12-19)

Final source `66e058b319e4081b50a33dfc0d332b4b0d0362cb`, archived ELF
`60a0456d…`, archived lock `dfc1ea57…`, built with
`explicit-optical-demo` (Normal 40 MHz single-core, LUT4); app/part
220,048 / 4,128,768 bytes, `.text` 154,433 B, `.rwtext` 8,852 B, stack
45,104 B. Host checks passed: fmt, Clippy, 195 default and explicit-feature
tests, 200 transport-feature tests, ESP32 library check and release build.
The HAL static-cell DMA storage is initialised once per boot and reused
behind an active-session flag only after verified stop/detach and shutdown;
the explicit-build microsecond helper is in IRAM (same pinned HAL LACT
clock) after detached cycle layout sensitivity was resolved without
loosening any timing bound.

Fresh-boot non-powered stages:

- `DETACHED CYCLE` / `INVERT`: Ok/Faulted; 58 frames / 319 blocks; normal
  max refill 1825 us, max late 16 us, min margin 53 us, max handoff 169 us,
  uniform 18,017–18,335 us, image 66,049–66,399 us, elapsed 1,566,501 us,
  stack 7,676/37,428/45,104 B; inverted 1821/16/57/169 us,
  18,017–18,348 / 66,049–66,378 us, 1,566,502 us.
- `ARM EXPLICIT LOGIC NORMAL` / `INVERT`: Ok/Faulted; masks
  `0x02/0x02/0x0a/0x0a/0x02/0x02`; 30 blocks; max refill 1800 us, min
  margin 35 us, max late 0 us, max handoff 173 us; 675,737 us both.
  Logs: [evidence README](evidence/explicit-optical-poc/README.md#repeatable-explicit-refreshes-66e058b-2026-12-19).

Powered same-boot sequence: one flash/boot, no reset between commands,
`STATUS` Idle before and after each:

- `ARM EXPLICIT NORMAL`: Ok 2,519,920 us; profile total 2,519,837
  (power-up 85,596; scan 1,734,538; shutdown 699,703; valid=true);
  58 frames / 319 blocks, max refill 1,681 us, max late 0 us, min margin
  154 us, max handoff 175 us.
- `ARM EXPLICIT INVERT`: Ok 2,519,876 us; profile total 2,519,793
  (power-up 85,547; scan 1,734,543; shutdown 699,703; valid=true);
  max refill 1,693 us, max late 0 us, min margin 133 us, max handoff
  175 us. Both printed `Explicit refresh complete; board Idle and ready for
  another explicit refresh` and verified digital shutdown. Combined log:
  [repeat](evidence/explicit-optical-poc/66e058b-powered-repeat-normal-invert40.log).

Intermediate issues retained: `5ac98a1` layout drift made detached frame 48
block 20 fault deterministically at 42,411 us (Handoff) and was fixed by
IRAM clock placement, not a deadline change; an intermediate `55fce80`
release/reclaim design panicked in `static_cell` on the second session and
tripped the watchdog, leading to persistent storage reuse; no retry was
sent. Operator visual confirmation of the final outputs, physical
pulse/rail measurements, independent review and XSTL compliance remain
open; see
[result](evidence/explicit-optical-poc/RESULT.md#repeatable-powered-refreshes-in-one-boot-2026-12-19-source-66e058b).
