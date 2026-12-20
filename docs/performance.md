# Performance measurements

Measured/observed on one Inkplate 5 Gen 2 (classic ESP32, ED052TC4,
240 MHz CPU, 16 MHz CL nominal, 400 kHz I2C, Normal single-core 40 MHz
PSRAM, LUT4 explicit engine) unless marked historical. BSP/EPDPi full refresh
times include power-up, scan and shutdown; the Soldered reference is scan
only with different pulse timing and checks. CPU/digital timings are not
analog rail or pulse measurements.

## Current consolidated baseline

Source `df29cc5` (`integration/merge-ready-bsp`), diagnostics ELF
`5ab826c5f4ce5094e41d38211ba7ac0e6e026966a14426dfb0692154a5c4079d`,
ordinary demo ELF `1a9650c789baf142a2add1e877f00e23641604042c51ed49c1203b23cdef9f9d`,
archived lock `dfc1ea574a14384e0f3f0f3e222c94f8dc1e5e4c0d1851850429794eae7ada63`.

| Path | Full refresh (ms) | Scan (ms) | Notes |
| --- | ---: | ---: | --- |
| Diagnostics, normal (first) | 2507.167 | 1721.945 | Profile total 2507.079; verified shutdown, Idle |
| Diagnostics, inverted | 2507.144 | 1721.961 | Profile total 2507.056 |
| Diagnostics, normal (repeat, same boot) | 2507.144 | 1721.962 | No reset between the three powered commands |
| Ordinary demo, normal / inverted | 2508.190 / 2508.147 | not profiled | Same-boot repeat, verified shutdown/Idle |
| Previous `66e058b` | 2519.920 / 2519.876 | 1734.538 / 1734.543 | Repeatable build before consolidation |
| First powered optical PoC `c69be52` | 2795.910 / 2795.898 | 2008.351 / 2008.338 | Pre-optimization explicit build |
| Historical EPDPi fork | 2923.7 | 2070.4 | Separate driver; comparison baseline only |
| Soldered Arduino reference | not measured | ~1430–1440 | Scan only; different checks/timing |

Final diagnostics normal profile groups (us): power-up 85,442; scan 1,721,945;
shutdown 699,692. Uniform 49 frames: rail_before 2,400 (frame 0 only),
setup 94,595 (SPV subset 79,913), rows 851,841, settle 11,672, rail_after
120,762. Image 9 frames: rail_before 0, setup 39,978 (SPV subset 15,895),
rows 572,359, settle 2,570, rail_after 24,901. Explicit cycle: 58 frames,
319 blocks, elapsed 1,721,941 us, max refill 1,683 us, max late 1 us, min
margin 160 us, max handoff 177 us. `rail_before` is zero after frame 0
because the preceding frame's fresh post-frame check is also the next
pre-frame check (no expander/PMIC write intervenes); shared checks count in
`rail_after`.

Row streams are at vendor cadence (49 uniform + 9 image ≈ 1,424.2 ms); the
remaining gap to the vendor scan-only reference (~292 ms) is retained
digital safety/setup overhead (frame-boundary rails ~147 ms, SPV ~95.8 ms,
other setup, settle, bookkeeping). The final full refresh is ~14.3% faster
than the historical EPDPi full refresh and scan ~16.8% faster, with
different safety/check boundaries. Consolidation reduced diagnostics app
size to 164,400 B (ordinary 151,584 B) and `.text` to 98,785 B; final
timings improved ~12.6 ms over `66e058b` without removing checks.

[Final integration evidence](evidence/integration/README.md) has complete
profiles and logs. Review-fix `cea7751` passes host/target builds but its
exact-ELF device timing was not revalidated (board connection failure).

## Historical progression

| Implementation/test | Full (ms) | Scan (ms) | Notes |
| --- | ---: | ---: | --- |
| BSP #44 baseline | 4721.0 | 3922.8 | Native 8-bit ordinary Gray4 |
| BSP #45 paired I2C | 4480.7 | 3702.1 | Mean of four refreshes |
| BSP #46 repeat-stop | 4389.1 | 3607.2 | Ordinary Gray4 |
| BSP #49 unrolled encoder | 4230.8 | 3448.8 | Best ordinary Gray4 sequence |
| BSP #50 pre-encoded flash/PSRAM | 3774.3 / 3776.8 | 2993.8 / 2996.3 | A/B/C experiment |
| BSP #51 instrumented encoded | 4180.6 | 3400.0 | Profiling overhead |
| BSP #52 IRAM | 3652.2 | 2871.7 | Encoded experiment |
| BSP #53 lean transport | 3541.7 | 2761.2 | Encoded experiment; visually accepted |
| Explicit PoC `c69be52` | 2795.9 | 2008.4 | First visible grayscale image |
| Optimized `1128ac1` | 2519.8 | 1734.4 | Shared rails/six-tx SPV/discharge sample reuse |
| Repeatable `66e058b` | 2519.9 | 1734.5 | Persistent DMA sessions; IRAM timer helper |
| Consolidated `df29cc5` | 2507.1 | 1721.9 | Explicit-only production driver |

The native 8-bit transport was improved through paired expander reads,
repeat-stop avoidance, encoder tuning, IRAM placement and lean polling, but
was retired from the production path after the explicit 16-bit finite-chain
engine proved faster and simpler to maintain. Encoder/CPU benchmark surfaces
were also retired. Detailed older measurements and failed experiments are
preserved in [testing-history.md](testing-history.md),
[demo-history.md](demo-history.md), [evidence](evidence/README.md) and
[HISTORY.md](../HISTORY.md).
