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

## Detached 16-bit DMA benchmark (#65)

[Two runs on c85fcb9](dma-panel-timing.md#detached-device-results) completed 5760 finite transfers across four schedules per run. Both ended in the expected terminal Faulted state and returned to Idle after reset and initialization. Physical timing and powered operation remain unverified for this path.

### Standard logic and bias regression on the combined firmware

On 2026-12-17 Codex ran the operator-authorized checks on the same board
and [c85fcb9 firmware](dma-panel-timing.md#detached-device-results).
After successful initialization, ARM LOGIC CHECK passed all 32 rows in
694073 us. PCNT reported CL 336, SPH-low 320 and LE 1 with matching data
counts. The 16 staged rows took 1563 us total (87–258 us each), the 16
repeated rows 1322 us (81–84 us each). Firmware reported verified digital
shutdown and Idle without bias. This exercises the ordinary 8-bit path.

After confirming Idle, ARM BIAS CHECK passed in 773825 us. UART reported
verified bias indicators and digital shutdown, Idle, no OE request and no
scan. This is separate from the GPIO34 shadow experiment. No physical
edge timing, rail voltages or optical results were recorded.

### Passive GPIO34 observation

On 2026-12-17 Codex used a temporary diagnostic derived from c85fcb9
with the same combined build flags and board as above. ELF SHA-256
`8fcb388cb1d263e14ae17031e52123add7257ff9e43ec5456e24e374e3b67781`.
After successful initialization in Idle, the demo borrowed GPIO34 as a
HAL input with default configuration. UART reported high on 10000/10000
reads spaced by a programmed 100 us delay. No panel logic or bias request.
The original c85fcb9 ELF was restored and initialization returned Idle.

The [V1.1.0 MCU sheet](https://github.com/SolderedElectronics/Soldered-Inkplate-5-Gen2-hardware-design/blob/7450a321c3beac884dd3053d08eb61ed80828e30/CAD/V1.1.0/MCU.kicad_sch)
shows R48 (10 kΩ) from INTB to 3V3 and JP6 selecting the GPIO34 path.
The idle level agrees with that design. It cannot establish installed
resistance, jumper continuity or response to a known interrupt. No
controlled input transition was available on the owned PGOOD input
in verified standby. The active test below resolves the digital connectivity question.

### Functional GPIO34 check and PGOOD shadow

On 2026-12-17 the operator reported a stock board with no known GPB_7
attachment. Codex used a temporary standalone diagnostic based on the
same combined build, ELF SHA-256
`9d72f77db96582a9ec4fbe1c2a1e5e32b364f40e237be558cd45a4bf580d883e`.
Two host tests covered effective write failures, stuck-high GPIO34 and
rejection of an output pin. After checked Idle, the diagnostic temporarily
reserved GPB_7 as an input with no panel logic or bias request. It required
both interrupt masks initially full and the pin unlatched, non-inverted
and pull disabled. Only its pull selection, pull enable and interrupt mask
bits changed. See [PCAL6416A Rev 7.1](https://www.nxp.com/docs/en/data-sheet/PCAL6416A.pdf)
sections 7.4 and 7.8. No expansion pin is reserved by the PR firmware.

Four alternating weak pull changes each produced low GPIO34, status
0x80 on port 1, the expected input level and return to high with clear
status after reading port 1. All five cleanup checks passed, including
readback of the three restored registers, prepared controls and high INT.
This demonstrates interrupt delivery and pull-up function on this unit.
Resistance, voltage and rise time remain unmeasured.

After restoring the original c85fcb9 ELF, a fresh ARM LOGIC CHECK passed
32/32 rows (336/320/1, 694073 us), verified digital shutdown and Idle.
The separately authorized ARM PGOOD CHECK returned Ok with cumulative
falling edges 0 before ramp, 1 biased, 1 before shutdown and 2 after
shutdown. INT was high without pending IRQ at all four observations.
Ramp took 71780 us and shutdown 702159 us. Across eight samples, full
audit took 2446–2479 us, PMIC reads 513–536 us and expander checks
1015–1028 us. UART reported the intended terminal Faulted state after
verified cleanup and mask restoration. Reset and initialization returned
Idle. No OE, scan or refresh during the shadow test. No physical rail
measurements, fault injection or interrupt latency evidence. Retain all
live checks. A successful run cannot rule out missed events.

## Native 16-bit single-row logic attempt (2026-12-17)

Failed. Codex ran the operator-authorized logic-only sequence on the same
ESP32 v3.1 board at 5fa12b1, release demo with only native16-probe,
xtensa-esp32-none-elf, -Zbuild-std=core, same toolchain as the detached
test. ELF SHA-256
`9362d99dfcb35aaa1f09f37b846e13bb7176060635af13f7ce58168e6e7cb146`.
Initialization returned Idle. The 8-bit baseline passed 32 rows
(336/320/1, 692004 us), digital shutdown verified, Idle.

ARM NATIVE16 CHECK returned Err. The host reader closed on the first
error fragment before draining the full UART report. A later fragment
contained d0_high 96 and d1_high 160 and the beginning of cleanup.
Both data counts match the fixed pattern. The code only includes this
sample and cleanup together on count rejection, so at least one of CL,
SPH-low or LE failed. Exact counts and cleanup outcome are unavailable.
STATUS returned Faulted. No retry, reset, bias, OE or refresh command.
Do not infer verified shutdown from this state. Preserve the fault and
use the reviewed recovery procedure before another authorized test.
Capture a full result line including cleanup on every error. Investigate
routing and idle edges separately from payload counts. No electrical
timing, rail or optical measurements were made.

### Explicit recovery after the count failure

On 2026-12-17 the operator authorized recovery. STATUS reported Faulted.
One RECOVER on the same boot returned successful suppression, transport
stop, panel/VCOM/PWRUP deassertion, pull disable, sleep and clock gate
cleanup. Both reported snapshots had port 0 input/output/direction
0x00/0xc0/0xc0 and port 1 0x04/0xfe/0xfe. WAKEUP was already low.
The report contained `rails: Err(UntrustedControl)`, `logic: None` and
`Digital shutdown verified: false`. Recovery does not wake the PMIC to
sample rails. This is consistent with the passing host regression
`sleeping_pmic_is_not_woken_by_recovery`. Neither the snapshots nor
the regression establish discharge or recover the missing original
cleanup evidence. No reset, reflash or second scan was attempted.

### Authorized single-row retry after USB reconnect

On 2026-12-17 the USB adapter re-enumerated from device 029 to 117.
This establishes a reconnect only. After an invalid UART command, a
line-synchronized STATUS returned Idle. Fresh initialization completed
with checked standby and Idle on the unchanged 5fa12b1 firmware. The
strict logic baseline passed all 32 rows in 692011 us with verified
digital shutdown. The operator-authorized native row failed with CL
337 (expected 336), SPH-low 320, LE 1, D0-high 96 and D1-high 160.
The full UART report showed successful suppression and transport stop,
ENABLE 0x20, PG 0 and qualified PGOOD low before successful logic
shutdown, pull disable, sleep, gate release and inactive final controls.
The board remained Faulted. No bias, OE, refresh or further retry.

The aggregate count includes routing through release. It cannot locate
the extra edge. The next diagnostic samples the running CL counter just
before CKV/TX and after latch guards before detachment, without clearing
or pausing it. Require cumulative counts 0, 336 and 336, respectively.
These checkpoints cannot
establish precise edge timing or what the panel received.

### Instrumented native row on a210bcc

On 2026-12-17 Codex ran one operator-authorized logic-only trial on the
same ESP32 v3.1 board with the release native16-probe demo, same flags
and toolchain as 5fa12b1. ELF SHA-256
`e27f7fc2dfee6c68a11f9148cf939c2e7fc109331ea97f18143dcab92eecdcc6`.
Fresh initialization returned Idle. The 8-bit baseline passed all 32 rows
in 692122 us with counts 336/320/1 and verified digital shutdown.

The native check failed. Cumulative PCNT readings were 0 before TX,
336 after the latch guards and 337 after detachment. SPH-low 320, LE 1,
D0-high 96 and D1-high 160 matched. The extra count appeared between
the post-latch and final observations. This does not distinguish an
electrical edge on GPIO0 from an input-path counting artifact or prove
that the panel saw another clock. Do not remove a payload word or
exclude release from counting.

The UART report confirmed suppression, transport stop, qualified PG low,
ENABLE 0x20, successful logic shutdown, pull disable, sleep, clock gate
release and inactive final controls. The board stayed Faulted. No bias,
OE, refresh, automatic retry or physical voltage measurement.

The follow-up probe samples the same running counter after disabling
GPIO0 output and again after disconnecting BCK but before disabling
the input. Both must still read 336. These extra reads can affect timing
and were tested below.

### GPIO0 release checkpoints on 3a1d736

On 2026-12-17 Codex ran one operator-authorized logic-only trial with
the same ESP32 v3.1 board, toolchain and native16-probe release flags.
ELF SHA-256 `1b40831bf464ab81a9d549445269eee3870e20a1101163e8a6fbbc1740ef03d8`.
Initialization returned Idle. The 8-bit baseline passed 32 rows in
693048 us with 336/320/1 and verified digital shutdown.

The native row failed. UART reported cumulative CL counts of 0 before
TX, 336 after latch, 336 immediately after requesting GPIO0 output disable,
337 after BCK disconnect and low latch write with the input still
enabled, and 337 after detachment. SPH-low 320, LE 1, D0-high 96 and
D1-high 160 matched. Suppression and transport stop succeeded. Cleanup
reported ENABLE 0x20, PG 0, qualified PGOOD low, successful logic
shutdown, pull disable, sleep, gate release and inactive final controls.
State remained Faulted. No bias, OE, refresh or further trial.

The [V1.1.0 CTRL & COMS schematic](https://github.com/SolderedElectronics/Soldered-Inkplate-5-Gen2-hardware-design/blob/7450a321c3beac884dd3053d08eb61ed80828e30/CAD/V1.1.0/CTRL%20%26%20COMS.kicad_sch)
shows R20 (1 kΩ to 3V3) and R21 (0 Ω across the unpopulated Q1).
A rising pad level after output release could register after the first
counter read. The observations cannot attribute the count to matrix
disconnect or verify installed parts, analog levels or panel-side timing.

The next diagnostic samples GPIO0 before release and again after a
programmed 2 us with output disabled and BCK still routed. It checks
PCNT again before disconnecting. Either high level or any extra count
fails this conservative probe. No change to the production route.
See the next trial for the result.

### GPIO0 levels on 69a640f

On 2026-12-17 Codex ran one operator-authorized logic-only trial on
the same ESP32 v3.1 board, release native16-probe demo, same flags and
toolchain. The checkout at e755190 differed from 69a640f only in docs.
ELF SHA-256 `12357623d0d03f4a5d4805408b9927fe49b004da52534cb61aa21aebad1daca4`.
Initialization returned Idle. The 8-bit baseline passed all 32 rows
in 692319 us with 336/320/1 and verified digital shutdown.

The native check failed. PCNT read 0 before TX and 336 after latch.
GPIO0 read low before clearing the GPIO output enable. PCNT still
read 336 immediately afterward. After a programmed 2 us with BCK
connected, GPIO0 still read low and PCNT read 336. Following BCK
disconnect and the low latch write, PCNT read 337 before input disable
and 337 after detachment. SPH-low 320, LE 1, D0-high 96 and D1-high
160 matched. UART reported successful suppression, transport stop,
ENABLE 0x20, PG 0, qualified PGOOD low, successful logic shutdown,
pull disable, sleep, gate release and inactive final controls.
State remained Faulted. No bias, OE, refresh or retry.

The pinned HAL [requests peripheral output-enable control](https://github.com/esp-rs/esp-hal/blob/7d89defe15b838fd0171f168c84c5d684748b65a/esp-hal/src/gpio/interconnect.rs#L275-L287)
and [switches the output selector on disconnect](https://github.com/esp-rs/esp-hal/blob/7d89defe15b838fd0171f168c84c5d684748b65a/esp-hal/src/gpio/interconnect.rs#L455-L476).
Clearing GPIO enable alone therefore gives no timestamp for physical
release. The low sample does not exclude a pull-up rise at disconnect.
The follow-up below samples level and PCNT between disconnect and the
latch write. No scope or panel-side measurements were available.

### BCK disconnect checkpoint on 6c6b875

On 2026-12-17 Codex ran one operator-authorized logic-only trial with
the same ESP32 v3.1 board, toolchain and native16-probe release flags.
ELF SHA-256 `49e8aa5207269ccc52766a658e5f1447ee3d8559d8413b55c27046963d8e383d`.
Initialization returned Idle. The 8-bit baseline passed 32 rows in
691944 us with 336/320/1 and verified digital shutdown.

The native check failed. PCNT read 0 before TX, 336 after latch,
336 after the GPIO disable request, 336 before BCK disconnect, and
337 after disconnect before the GPIO latch write. It remained 337
through detachment. GPIO0 read low before release, before disconnect,
and immediately after disconnect. SPH-low 320, LE 1, D0-high 96 and
D1-high 160 matched. The count was visible before the latch write.
Software reads cannot resolve a brief pad transition or establish
whether the panel received another clock.

The UART report confirmed suppression, transport stop, qualified PG
low, ENABLE 0x20, successful logic shutdown, pull disable, sleep, gate
release and inactive final controls. The board stayed Faulted. No bias,
OE, refresh or further trial.


### GPIO0 release cause and hardware validation (2026-12-17)

The extra 337th clock is attributed to the GPIO0 pull-up rather than the
BCK source. The pinned HAL [routes outputs with peripheral output enable](https://github.com/esp-rs/esp-hal/blob/7d89defe15b838fd0171f168c84c5d684748b65a/esp-hal/src/gpio/interconnect.rs#L275-L287)
(`OEN_SEL=0`), and [TRM v5.9](https://documentation.espressif.com/esp32_technical_reference_manual_en.pdf)
Table 6.9-1 lists I2S1O_BCK's output enable as `1'b1`. Clearing
`GPIO_ENABLE` therefore leaves GPIO0 driven while BCK is selected. The
pinned HAL [switches the output selector on disconnect](https://github.com/esp-rs/esp-hal/blob/7d89defe15b838fd0171f168c84c5d684748b65a/esp-hal/src/gpio/interconnect.rs#L455-L476)
to `0x100` (GPIO), which TRM section 6.13.1 says uses `GPIO_ENABLE` as
output enable. Since that bit was cleared, the pad tri-states at
disconnect and the board's 1 kΩ pull-up (R20/R21) raises CL, which PCNT
records as edge 337. The immediate low level read does not contradict a
later rise.

The revised probe preloads the GPIO latch low and keeps `GPIO_ENABLE`
asserted across the selector switch so the pad stays driven low while
counted. It retains the extra 2 us post-latch settle observation, then
pauses PCNT before releasing the output. With the counter paused, it
samples the released pad after 2 us; the pull-up should read high while
the stored count stays 336. Both the handover level and release behavior
are checked.

On 2026-12-17 the operator authorized one logic-only trial on the same
ESP32 v3.1 board. The firmware was the release native16-probe demo built
from HEAD `949e64f9d982528abf326222bff50b1feb6bc67d` plus the working-tree
source diff `1854f181ed472c2470829985741d35296b4b689c12672d221c14369b7052b72b`,
with toolchain `rustc 1.100.0-nightly (860c29730 2026-11-16)` and
`cargo 1.100.0-nightly (3acc79c0c 2026-11-05)`. Its ELF SHA-256 was
`e7f8d534977b38223321d4a75abd32a9d5637aba4e897dee6bb0f5bb93ef3622`;
`Cargo.lock` SHA-256 was
`7a3c8b0a7907c14356f75a0b3494c1ced4f2bda3eac1798a965565c7ca52f2b9`.
espflash 4.7.0 reported chip revision v3.1, 40 MHz crystal, 4 MiB flash and
MAC `d0:ef:76:05:69:98`; app size 2,172,992/4,128,768 bytes (52.63%).
PCB and panel revisions and jumper positions were not independently
re-recorded.

An RTS reset captured boot output reporting `Initialize: Ok(()); state=Idle`
and PSRAM capacity 4194304 bytes. `STATUS` returned Idle. The separate
`ARM LOGIC CHECK` returned `Ok(LogicCheckReport { rows: 32, counts:
PadCounts { cl: 336, sph_low: 320, le: 1 } })` in 692204 us, state Idle,
with 16 staged rows in 1237 us (66–241 us) and 16 repeated rows in
1031 us (64–65 us), digital shutdown verified and no bias request.

`ARM NATIVE16 CHECK` then returned `Ok(TimingSample { pattern: 0,
guard_periods: 0, counts: PadCounts { cl: 336, sph_low: 320, le: 1 },
d0_high: 96, d1_high: 160 })`, followed by `One row; digital shutdown
verified; no refresh authorized`, with `state=Faulted`. A final `STATUS`
also returned Faulted. The success path requires 0 before TX, 336 at the
latch, settle and selector-handover checkpoints, GPIO0 low before and
after handover, 336 before and after the paused release, the released pad
reading high after 2 us, and the count/data checks. The success line does
not print each checkpoint. This is the first native 16-bit row to pass
the logic-only gate. No bias, OE, vertical start, refresh, scope, rail
measurement or optical result was produced. Edge counts still do not
verify word order, setup, hold, edge spacing or optical behavior; the
physical timing and final power gates remain open.

## Native 16-bit multi-row procedure (unvalidated)

No multi-row hardware trial has been run. Host tests cover the fixed
plans, row/release count failures at every field, stage and transfer
failure retention, cleanup verification and terminal lockout. Target
compilation checks the native probe build; neither establishes physical
edge timing or optical behavior.

Build the release demo with `--features native16-probe` only after the
reviewed commit is checked and flash/recovery is available. Boot, confirm
initialization and Idle, then send `ARM LOGIC CHECK`. Stop unless all 32
rows pass and digital shutdown returns Idle. Separately authorize and send
one multi-row command at a time, in the order below, resetting and
reinitializing between commands:

1. `ARM NATIVE16 TWO ROWS` — two asymmetric rows in one routed logic-only
   session. Require `CL=336`, `SPH-low=320`, `LE=1` on both rows;
   `D0-high=96`, `D1-high=0` on row 0 and `D0-high=0`, `D1-high=160` on
   row 1. Verify the second row's SPH falling setup before its first CL
   and absence of CL edges during reset/relink and latch guards with
   suitable measurement equipment where available.
2. `ARM NATIVE16 32 ROWS` — the mixed probe row repeated 32 times; every
   row must match 336/320/1, D0-high 96, D1-high 160.
3. `ARM NATIVE16 720 ROWS` — the uniform 0xaa row repeated 720 times;
   every row must match 336/320/1, D0-high 0, D1-high 320. This is a
   logic-only 720-row sequence without vertical start, SPV, bias or OE,
   not a complete powered frame or waveform qualification.

Each command consumes both benchmark buffers, leaves the board Faulted
even on success, and never arms refresh. On any mismatch, transport
fault or shutdown failure, stop and retain the full serial error with
its row index and cleanup outcome; do not retry or proceed to powered
testing without resolving the failure. Record the exact commit, ELF
identity, toolchain, board/jumper state, command sequence, per-command
result, elapsed time, digital shutdown evidence and any physical
measurements or missing measurements.

## Multi-row native 16-bit hardware result (2026-12-17)

Operator-authorized logic-only staged validation completed on the same
ESP32 v3.1 board (40 MHz crystal, 4 MiB flash, 4 MiB PSRAM, MAC
`d0:ef:76:05:69:98`), espflash 4.7.0, `rustc +esp` 1.100.0-nightly
`(860c29730 2026-11-16)` and `cargo` 1.100.0-nightly
`(3acc79c0c 2026-11-05)`. PCB/panel revision and jumper positions were
not independently re-recorded. Exact tested commit
`91082ef1e175eef8dffd8a1100a11b4ea1fdc6a1`; ELF SHA-256
`d7298d5e26094e66c907517a7d90273f6d6f48122e25d742f9b487cbc4c43e38`;
`Cargo.lock` SHA-256
`7a3c8b0a7907c14356f75a0b3494c1ced4f2bda3eac1798a965565c7ca52f2b9`.
Built with `--release --example demo --features native16-probe`,
`xtensa-esp32-none-elf`, `-Zbuild-std=core`.

Each stage used a fresh boot reporting `Initialize: Ok(()); state=Idle`
and PSRAM 4194304 bytes, followed by `ARM LOGIC CHECK` (32 rows,
336/320/1, elapsed about 692853 us, state Idle, digital shutdown
verified). No bias, OE, vertical start, SPV, refresh, scope, rail or
optical measurement was requested.

| Command | Result | Elapsed | Final state | Per-row observation |
| --- | --- | ---: | --- | --- |
| `ARM NATIVE16 TWO ROWS` | Ok | 603477 us | Faulted | row 0 336/320/1, D0=96, D1=0; row 1 336/320/1, D0=0, D1=160 |
| `ARM NATIVE16 32 ROWS` | Ok | 691484 us | Faulted | all 32 rows 336/320/1, D0=96, D1=160 |
| `ARM NATIVE16 720 ROWS` | Ok | 2708473 us | Faulted | all 720 rows 336/320/1, D0=0, D1=320 |

All three returned `digital shutdown verified; no refresh authorized`.
The elapsed values include logic activation, per-row logic verification,
PCNT handling and verified shutdown, not isolated DMA timing. Counts
cannot verify word order, first-row/later-row SPH setup/hold, CKV/LE
pulse timing, rail discharge or optical quality. The 720-row command is
a logic-only row sequence without vertical start, SPV, bias or OE, not a
complete powered-frame qualification. Stop on any mismatch; no retry or
powered testing was performed.

## Native profiling and explicit-rate DMA experiment result (2026-12-17)

Same ESP32 v3.1 board, toolchain, `Cargo.lock`, espflash 4.7.0 and
logic-only/no-bias restrictions as the multi-row result above. Exact
tested commit `44cc8b0309824bc197295b1829c392872a4e0b92` (instrumentation/benchmark commit; see
repository log for follow-up documentation commits) and clean builds:

- Instrumented native demo: `--features native16-probe,transport-profile`,
  ELF SHA-256
  `8f120b77563f88043bd8532845e4a93135278c6c977720b5ab44933f62116655`.
- Explicit-rate detached demo: `--features explicit32-dma`, ELF SHA-256
  `306546c67f5901cdc0b89f04542e818a127bdb6f54390004cce1728cdd28b832`.
- 16 Mword/s detached baseline: `--features encoded-demo,dma-panel-timing`,
  ELF SHA-256
  `1cd7cf326392229317c0bf5a9db6ef7e452576f25c50a43fe4695e4f39d5c268`.

Each native session booted `Initialize: Ok(()); state=Idle`, passed
`ARM LOGIC CHECK` (32 rows 336/320/1, ~696245 us, Idle, digital
shutdown), and ran one terminal strategy command. Profile columns are
summed CPU-observed microseconds over the named rows: precheck, reset,
descriptor/link preparation, startup, transmit wait, stop/fence and
latch. I2C verification is counted separately:

| Session | Result | Phase sums [precheck, reset, prepare, startup, transmit, stop, latch] us | I2C checks / us | Command us |
| --- | --- | --- | ---: | ---: |
| baseline 32 rows, run 1 | Ok, all rows counts | [217, 761, 193, 258, 642, 305, 244] | 33 / 95605 | 693272 |
| baseline 32 rows, run 2 | Ok, all rows counts | [214, 760, 192, 254, 643, 305, 245] | 33 / 95603 | 693266 |
| descriptor reuse 32 rows, run 1 | Ok, all rows counts | [219, 754, 67, 244, 649, 164, 243] | 33 / 95472 | 692875 |
| descriptor reuse 32 rows, run 2 | Ok, all rows counts | [219, 754, 67, 244, 649, 164, 243] | 33 / 95472 | 692875 |
| baseline 720 rows | Ok, all rows counts | [5615, 17264, 3771, 5208, 14263, 6497, 5339] | 721 / 2087774 | 2750444 |
| reset-skip 32 rows | failed row 1 | CL=0, SPH-low=0, LE=1, D0=0, D1=0 | — | ~600538 |

All successful runs ended `state=Faulted` with verified digital shutdown
and no refresh authorization. The reset-skip error reported cleanup
stages (suppress, transport and recovery report) Ok; no retry or
`ReuseAndSkipReset` run was attempted after that failure.

Descriptor reuse preserved every row's counts in both repeats and cut
the summed preparation phase from 192–193 us to 67 us (~3.9 us/row);
the stop/fence bucket also read lower (305 to 164 us), but that
difference was not isolated. The full per-row reset could not be
removed: row 1 emitted no source clocks after the first row's reset was
skipped, consistent with the pinned HAL's TX reset requirement. The
individual fifo/out reset components were not isolated further.

Detached DMA benchmark at 16 Mword/s versus the explicit 32 Mword/s
profile (720 finite 12,288-byte blocks, 8,847,360 bytes per trial;
`word_rate_mhz` 16 / 32; `clkm_conf` 1064965 / 1081602; same
`sample_rate_conf` 4259905, `fifo_conf` 1652768, `conf2` 32, `conf1`
393):

| Schedule | 16 Mword/s total us / MB/s | 32 Mword/s total us / MB/s |
| --- | ---: | ---: |
| Prefilled | 293116 / 30.18 | 157833 / 56.06 |
| Sequential | 632643 / 13.98 | 498427 / 17.75 |
| Overlap direct | 362905 / 24.38 | 369359 / 23.95 |
| Overlap cached | 360790 / 24.52 | 367085 / 24.10 |

At 32 Mword/s prefilled `start_total_us` was 14381 and `wait_total_us`
137089 (190.4 us per block, 23.8 us per 1536-byte explicit row);
maximum simultaneous transfer-and-refill was 262 us. Max refill stayed
~469–474 us in all runs. The 32 Mword/s build booted Idle and left the
controller Faulted with controls inactive; no logic, pads, bias or
refresh were requested. CPU-only expansion on the same 32 Mword/s build
was 194648–194696 us native direct, 197083–197184 us native cached,
328447–328482 us explicit direct and 326910–326994 us explicit cached
across three trials. Exact running ELF hashes above bind these results;
they are not hardware timing or optical qualification.
