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

## Uniform-frame batch experiment

Opt-in uniform-frame (lean-transport, size-optimized release) dispatches
one immutable 720-row group after the existing vertical start. Stage and
validate the HAL finite descriptor once, keep the same buffer until the
group finishes, and preflight once instead of every row. Each row still
resets, clears/checks status, waits for FIFO readiness, releases SPH,
requires fresh EOF and TX idle, explicitly stops and fences before latch.
The private sender stays faulted throughout the group, becomes Completed
only after a final verified stop, and retains ownership on uncertain DMA.
The same outer monotonic frame timestamp bounds each row and the final
check; frame-level rail checks, guards, settle and waveform are unchanged.
No continuous-clock mode or clock-rate change yet. The instrumentation
feature retains row stamps if combined, but compare without it.

ARM LOGIC CHECK first checks the ordinary 32 rows, then four 720-row
uniform groups (AA/55/00/FF) using the same batch sender with per-row PCNT
callbacks, no vertical start, bias or OE. Abort on the first mismatch
including CL=336, SPH-low=320, LE=1 and D0/D1 counts. Full group and
shutdown must succeed before the command qualifies the digital gate.
Callback instrumentation may perturb timing and is not a full vertical
scan or physical timing qualification. ARM TIMING CHECK stays unchanged.
The printed ordinary row profile excludes these groups.

Compare against lean-transport main, not other pending experiments.
Follow the [device validation gates](testing.md#device-validation-gates) before flashing.
Require physical timing and rail measurements before separately authorized bias
and normal/inverted refresh. No measured improvement yet.

## Automatic-stop uniform sender, 2026-12-16

The opt-in `uniform-auto-stop` feature extends #62. Both builds use
automatic TX stop. The candidate specializes the immutable batch transfer,
reset and latch in IRAM. Only batch rows use the cycle-counted guards
from this project's #58. At fixed CPU frequency, round up to one us of
cycles at each of TX reset, FIFO ready, post-SPH release and the three
latch guards. The pinned HAL's Xtensa delay uses wrapping cycle subtraction.
Clock changes and sleep remain excluded. The shared monotonic timestamp
helper also moves to IRAM. The ordinary rows retain HAL delays. No change
to register order, DMA ownership, polling deadlines, edge guard, waveform,
power checks or defaults. No third-party code or data added.

For a matched logic-only comparison, build the release demo with
`encoded-demo,uniform-frame` for the control or
`encoded-demo,uniform-auto-stop` for the candidate. Follow the
[device gates](testing.md#device-validation-gates) and run
`ARM LOGIC CHECK` from verified Idle. The PCNT checks cover every row.
Read the timing report only on success. Divide uniform_samples.total_us
by 180 (indices 0, 16, …, 704 in each of four patterns). These timestamps
bracket transfer and latch inside the counter callbacks. Divide
uniform_batches.total_us by 2880 for whole groups including descriptor
preparation, deadlines, PCNT callbacks and sampling overhead. Neither
measurement includes panel drive or establishes full-refresh performance.

Attached Inkplate 5 Gen 2, ESP32 v3.1, 40 MHz crystal, 4 MB flash,
espflash 4.7.0, Xtensa rustc 1.100.0-nightly (860c29730), pinned esp-hal
7d89defe, size-optimized release with build-std=core. Three fresh boots
per build. Means in us/row, including ordinary 16-row controls.

| Revision | Uniform sample | Whole batch / row | Staged | Repeated |
| --- | ---: | ---: | ---: | ---: |
| 7e3a1a7 control | 45.31 | 55.61 | 59.23 | 49.83 |
| 68ffc9c cycle guards | 39.59 | 47.30 | 73.52 | 64.65 |
| a7e276d cycle guards and IRAM timer | 39.57 | 47.31 | 58.15 | 48.71 |

Each of these nine runs passed 32 ordinary and 2880 uniform rows at
336 CL, 320 SPH-low and one LE, with expected D0/D1 counts, digital
shutdown and Idle. The final candidate cut sampled time by 12.7% and
instrumented batch time by 14.9%. It missed the 35 us sample target.
The ordinary-row slowdown seen in the intermediate ELF disappeared
with timer relocation. Layout sensitivity prevents isolating the cause.
No bias or refresh was requested. Pulse widths, rail voltages, optics,
interrupt coexistence and sustained powered performance remain unverified.

ELF SHA-256 values in table order:

- `a19d2da87a73b18ce94848e524c6ffa71ab8ec886ef2043d4b8f0a25e5a0f876`
- `fb9ecc1c32cb7b703eead14de9464f2f63482814adbeeab74a2f24d9773142d9`
- `8f24b39914c8a83cbc6e8015858d9cc67cfa182608d1f9e903c74aee3bb8904c`

A subsequent local shared-deadline trial based on a7e276d and #60
(ELF `324f6b4eaccf40c62699d541dcfc4ee8b594aaac70dd13acf44cbf39b70c341c`)
failed ordinary row zero at 336/321/1 before any batch. Suppression,
transport and power cleanup reported success, state Faulted. Testing
stopped without retry. This variant was discarded. Rebuilding the retained
source reproduced the a7e276d ELF hash. Keep the candidate opt-in.
