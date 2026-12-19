# Performance experiment wrap-up

2026-12-16. Inkplate 5 Gen 2, ED052TC4, classic ESP32 at nominal 240 MHz,
I2S CL nominal 16 MHz, 400 kHz I2C. Historical operator reports; build
identities inferred from the corresponding test instructions, not embedded
ELF hashes. Digital checks and optical reports are not measured analog rails
or physical pulse widths. No release qualification is implied.

## Full-refresh comparisons

All BSP and EPDPi times below include power-up, scan and shutdown. Pre-encoded
image times exclude drawing, encoding, loading and reference validation before
refresh; they are not end-to-end framebuffer timings. The Soldered reference
reports scan only and uses different pulse timing and checks. Do not equate
these boundaries or assume equivalent electrical safety.

| Implementation / test | Full refresh (ms) | Scan (ms) | Notes |
| --- | ---: | ---: | --- |
| BSP #44 baseline | 4721.0 | 3922.8 | Ordinary Gray4, 49 uniform + 9 image frames |
| BSP #45 paired I2C | 4480.7 | 3702.1 | Mean of four refreshes |
| BSP #46 repeat-stop | 4389.1 | 3607.2 | Ordinary Gray4 |
| BSP #49 unrolled encoder | 4230.8 | 3448.8 | Best observed ordinary Gray4 in this sequence |
| BSP #50 comparison Gray4 | 4300.2 | 3518.8 | Same benchmark build as following encoded tests |
| BSP #50 pre-encoded flash | 3774.3 | 2993.8 | A/B/C comparison |
| BSP #50 pre-encoded PSRAM | 3776.8 | 2996.3 | Similar to flash |
| BSP #51 instrumented encoded | 4180.6 | 3400.0 | Profiling overhead; not an optimization result |
| BSP #52 IRAM, corrected guard | 3652.2 | 2871.7 | Encoded flash; strict digital checks pass |
| BSP #53 lean transport | 3541.7 | 2761.2 | Encoded flash; operator visually accepted |
| Previous EPDPi fork, best historical | 2923.7 | 2070.4 | Ordinary grayscale native chart; separate driver |
| Soldered Arduino reference | Not measured | ~1430–1440 | 49 uniform ~853.8 ms + 9 image ~575–584 ms; scan only |

See [testing history](testing.md), [demo experiments](demo.md),
[#50](https://github.com/marre/inkplate5v2-rs/pull/50),
[#52](https://github.com/marre/inkplate5v2-rs/pull/52),
[#53](https://github.com/marre/inkplate5v2-rs/pull/53) and the historical
[EPDPi fork](https://github.com/marre/epdpi). Soldered comparison source:
[Inkplate5V2Driver.cpp](https://github.com/SolderedElectronics/Inkplate-Arduino-library/blob/6bdf5d5c6d74c2d12e2390a5273e3371407a0f61/src/boards/Inkplate5V2/Inkplate5V2Driver.cpp).
Reference timings are operator observations from the earlier bring-up, not
new measurements of the linked source revisions.

## Latest measured lean transport

On intended 05b7ec6a, visual appearance accepted; strict 32-row test
CL=336, SPH-low=320, LE=1; bias and encoded refresh complete with verified
digital shutdown. Guard 2 for IRAM/lean builds, guard 1 otherwise.
This evidence predates the shared row-attempt test seam; do not attach it
to a later ELF without repeating device validation.

| Phase | Time (ms) |
| --- | ---: |
| Power-up | 78.613 |
| Uniform rows (49 x 720) | 1755.128 |
| Image rows (9 x 720) | 470.018 |
| All rail-before checks | 138.599 |
| All rail-after checks | 141.733 |
| SPV transitions (subset of setup) | 231.737 |
| Full scan | 2761.229 |
| Shutdown | 701.888 |
| Total | 3541.730 |

25.0% elapsed reduction relative to the 4721 ms baseline. Same-build
Gray4-to-encoded improvement on #50: 525.876 ms (12.2%); IRAM then saved
122.105 ms and lean transport another 110.500 ms. Latest scan is 33.4%
longer than historical EPDPi scan and ~1.9x the vendor scan. Latest full
refresh is 21.1% longer than historical EPDPi. The gap is predominantly
uniform frame transmission and frame verification/setup, not image
encoding alone. Uniform sustained row time 49.75 us, compared with about
31.93 us in the earlier EPDPi uniform sender (different measurement
boundary) and ~24.2 us per row-equivalent of vendor uniform frame time.
Nominal raw clocks take 21 us for 336 clocks at 16 MHz; real bus timing
and minimum physical guards must be verified, not inferred.

## Explicit optical PoC optimization (2026-12-19)

Source `1128ac1`, released ELF `c2e9af2c…` (`explicit-optical-demo`,
Normal single-core 40 MHz PSRAM, LUT4). Powered normal and inverted
fresh-boot commands returned Ok/verified digital shutdown; operator visual
confirmation of these new outputs is pending. The change is opt-in and
retains the native path unchanged.

| Phase | c69be52 normal (ms) | 1128ac1 normal (ms) | Delta (ms) |
| --- | ---: | ---: | ---: |
| Power-up | 85.653 | 85.665 | +0.012 |
| Uniform rows (49 x 720) | 851.635 | 851.548 | -0.087 |
| Image rows (9 x 720) | 572.372 | 572.392 | +0.020 |
| Frame-boundary rail checks | 282.675 | 146.992 | -135.683 |
| SPV transitions (subset of setup) | 234.914 | 96.420 | -138.494 |
| Full scan | 2008.351 | 1734.411 | -273.940 |
| Shutdown | 701.830 | 699.676 | -2.154 |
| Profile total | 2795.834 | 2519.752 | -276.082 (-9.9%) |
| Serial full refresh | 2795.910 | 2519.834 | -276.076 (-9.9%) |

Inverted on the same new ELF measured 2,519,840 us serial, 2,519,758 us
profile total, 1,734,418 us scan, and 699,676 us shutdown, with identical
SPV 96,420 us and rail-check total 146,993 us. Row streams were already at
vendor cadence (1,423,940 us versus vendor 49 uniform ~853.8 ms + 9 image
~575–584 ms); the remaining ~294–304 ms gap to the vendor scan-only
reference is retained safety/setup overhead: ~147 ms frame-boundary rail
verification, ~96 ms SPV transitions, ~51.7 ms other setup, ~14.1 ms
settle and scan bookkeeping. The vendor reference uses different pulse
timing and checks and omits power-up/shutdown, so boundaries are not
equivalent. Versus historical EPDPi best (full 2923.7 ms, scan 2070.4 ms),
this explicit full refresh is ~13.8% faster and scan ~16.2% faster, with
different checks/timing. The optimization removed duplicate back-to-back
frame checks, shortened only the explicit scan-only SPV transition (full
frame-boundary configuration checks retained, detection interval up to
the next boundary; independent review required), and reused the fresh
inactive discharge sample before the 500 ms dwell. No waveform, row
timing, frame plan, DMA deadline or shutdown dwell changed. See
[result](evidence/explicit-optical-poc/RESULT.md#follow-up-optimization-2026-12-19-source-1128ac1).

Final repeatable build `66e058b` (ELF `60a0456d…`) on the same hardware
measured serial 2,519,920 us normal and 2,519,876 us inverted in one
powered boot without reset; profile totals 2,519,837 / 2,519,793 us
(power-up 85,596 / 85,547; scan 1,734,538 / 1,734,543; shutdown 699,703;
valid=true). Uniform rows 851,383 / 851,385 us and image rows 572,455 us
remain at vendor cadence; SPV 96,532 / 96,533 us and frame-boundary rail
checks 147,197 / 147,214 us. The explicit-build microsecond helper moved
to IRAM to remove flash-cache spin timing sensitivity; no timing bounds,
waveform, frame plan or dwell changed. The HAL static DMA storage is
initialised once per boot and reused across verified sessions. Operator
visual confirmation of these final outputs, independent SPV review and
physical/XSTL measurements remain open; see
[repeat result](evidence/explicit-optical-poc/RESULT.md#repeatable-powered-refreshes-in-one-boot-2026-12-19-source-66e058b).

## Consolidation decisions

- Retain the ordinary Gray4 path and its validated encoder; encoded image
  experiments, profiling and IRAM/lean transport remain opt-in. The current
  measurements do not authorize a new production default or arbitrary
  raw waveform data. CPU-only winners are candidates, not proven production
  optimizations.
- Park grouped I2C transaction experiment #54, unmerged: device timeout
  and incomplete standby recovery evidence, incremental follow-up not
  validated. Sleeping PMIC is not a cause of expander communication failure.
  Preserve normal paired reads and all live checks.
- No removal of 500 ms shutdown dwell; digital PG does not measure VGL
  discharge. Separate electrical validation is required.
- Do not introduce a custom I2C driver, new waveform or partial refresh in
  this series. Revisit configuration-read frequency, timing-aware transport
  optimizations and production encoded API independently if needed.
- PR #53 needs green CI, independent review and renewed strict logic-only
  validation on its final code; separately authorize bias and normal/inverted
  optical regression only after appropriate physical checks. No automatic
  flash or panel power. Merge in dependency order. A successful old device
  run is not proof of edge timing after a refactor.
