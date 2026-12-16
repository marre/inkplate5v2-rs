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

## Speed optimization profile experiment (stacked on #58)

The existing release profile optimizes for size (`opt-level = "s"`).
Try a separate `release-speed` profile inheriting every release setting
except `opt-level = 3`. Both variants use the exact same source revision,
resolved dependencies, toolchain, board and features. No driver logic,
register operations, I2S clock, waveform, guards or power behavior are
intentionally changed. Code layout, inlining, MMIO/edge latency and
IRAM/flash size can change substantially; neither prior strict counts nor
a successful link establish physical timing equivalence.

The comparator is #58's cycle-row-guards release build, not lean-SPV or
shared-transfer-deadline. The operator reported 3885075 us full refresh,
3103677 us scan, 1571362 us uniform rows and 993358 us image rows; the
second logic-only report had 799/692 us staged/repeated totals for 16
each. Running ELF identity and physical pulse/rail measurements remain
unconfirmed. See [#58](https://github.com/marre/inkplate5v2-rs/pull/58).
Fixed-row-layout #59 and shared-transfer-deadline #60 showed marginal
logic-only timing results; neither is included in this experiment.

Build both ELFs from the same commit, recording exact toolchain versions,
dependency resolution and ELF SHA-256. Do not mix builds with other
features or change the source-release guard in the initial comparison.

```sh
cargo +esp build --release --example demo --features encoded-demo,cycle-row-guards --target xtensa-esp32-none-elf -Zbuild-std=core
cargo +esp build --profile release-speed --example demo --features encoded-demo,cycle-row-guards --target xtensa-esp32-none-elf -Zbuild-std=core
sha256sum target/xtensa-esp32-none-elf/{release,release-speed}/examples/demo
```

Record ELF sizes and, where tooling is available, linked IRAM/DRAM/flash
section sizes and the start_and_release symbol/assembly. The raw ELF file
size includes debug information and is not the flashed image size.
CI links both configurations. No startup banner distinguishes profiles:
identify the exact ELF before flashing, not merely the feature banner.

Require green CI and independent Codex review on the exact final commit
before flashing either test build. Start with repeated strict logic-only
checks, including CL=336, SPH-low=320, LE=1 and pattern counts; compare
staged and repeated timing separately, and check physical CL/SPH/CKV/LE
timing. If a count differs, stop rather than adjust guards silently.
Compare CPU-only BENCH ROWS if desired without changing panel state.
Bias and normal/inverted refresh require the existing staged physical
evidence and separate authorization. No powered test is requested here.
Compare scan time, row phases, optical result and code size before
selecting any profile. Keep the default release profile unchanged.
No local compilation or new measured gain is claimed. No external code
imported.
