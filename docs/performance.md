# Performance measurements

Measured/observed on one Inkplate 5 Gen 2 (classic ESP32, ED052TC4,
240 MHz CPU, 16 MHz CL nominal, 400 kHz I2C, Normal single-core 40 MHz
PSRAM, LUT4 explicit engine) unless marked historical. BSP/EPDPi full refresh
times include power-up, scan and shutdown; the Soldered reference is scan
only with different pulse timing and checks. CPU/digital timings are not
analog rail or pulse measurements.

## Current consolidated baseline

Source `a7e70e3` (`integration/merge-ready-bsp`), diagnostics ELF
`c8abecdb9d12d5d294af6ac70f267c79874f840d9c738c36aa7b830940d2db15`,
ordinary demo ELF `65903e4e0ed5c29d4e843ab0d66434acb34164a8050def85fb74cbcf875238e9`,
archived lock `dfc1ea574a14384e0f3f0f3e222c94f8dc1e5e4c0d1851850429794eae7ada63`.

| Path | Full refresh (ms) | Scan (ms) | Notes |
| --- | ---: | ---: | --- |
| Diagnostics, normal (first) | 2513.064 | 1727.816 | Profile total 2512.976; verified shutdown, Idle |
| Diagnostics, inverted | 2513.044 | 1727.834 | Profile total 2512.957; same boot, no reset |
| Diagnostics, normal (repeat) | 2513.046 | 1727.834 | Same boot, no reset |
| Ordinary demo, normal / inverted | 2509.276 / 2509.221 | not profiled | Same-boot repeat, verified shutdown/Idle |
| Previous consolidated `df29cc5` | 2507.167 / 2507.144 / 2507.144 | 1721.945 / 1721.961 / 1721.962 | Prior base; max refill 1683/1701 us, min margin 160/141 us |
| Previous `66e058b` | 2519.920 / 2519.876 | 1734.538 / 1734.543 | Repeatable build before consolidation |
| First powered optical PoC `c69be52` | 2795.910 / 2795.898 | 2008.351 / 2008.338 | Pre-optimization explicit build |
| Historical EPDPi fork | 2923.7 | 2070.4 | Separate driver; comparison baseline only |
| Soldered Arduino reference | not measured | ~1430–1440 | Scan only; different checks/timing |

Final diagnostics normal profile groups (us): power-up 85,462; scan 1,727,816;
shutdown 699,698. Uniform 49 frames: rail_before 2,407 (frame 0 only),
setup 97,949 (SPV subset 80,742), rows 852,257, settle 12,043, rail_after
120,587. Image 9 frames: rail_before 0, setup 41,739 (SPV subset 16,002),
rows 572,448, settle 2,614, rail_after 24,885. Explicit cycle: 58 frames,
319 blocks, elapsed 1,727,813 us, max refill 1,597 us, max late 1 us, min
margin 248 us, max handoff 180 us. `rail_before` is zero after frame 0
because the preceding frame's fresh post-frame check is also the next
pre-frame check (no expander/PMIC write intervenes); shared checks count in
`rail_after`.

Row streams are at vendor cadence (49 uniform + 9 image ≈ 1,424.2 ms); the
remaining gap to the vendor scan-only reference (~298 ms) is retained
digital safety/setup overhead (frame-boundary rails ~146 ms, SPV ~96.7 ms,
other setup, settle, bookkeeping). The final full refresh is ~14.0% faster
than the historical EPDPi full refresh and scan ~16.5% faster, with
different safety/check boundaries. Current app size is 163,664 B diagnostics
(ordinary 150,736 B) and `.text` is 98,053 B. Timings increased ~6.1 ms
diagnostics / ~1.1 ms ordinary over `df29cc5`: the first image phase now
pre-fills the second DMA slot before vertical start (image setup +~1.8 ms)
and skips block-0 refill, moving post-draw cache writebacks out of the
1911 us producer budget; min refill margin improved from 40 us to 248 us.
The remaining group differences are run/layout variance.

[Final integration evidence](evidence/integration/README.md) has complete
profiles and logs. Review-fix `cea7751` was superseded by `a7e70e3` after its
exact-ELF logic check exposed the producer-late layout regression; both
review fixes remain included.

## PGOOD IRQ shadow (issue #87)

Device verification on exact `b4c27ce` (`feature/87-pcal6416a-owner-pgood-irq`)
with the IRQ shadow selected (`mode_irq: true`) measured:

| Path | `a7e70e3` baseline | `b4c27ce` | Delta |
| --- | ---: | ---: | ---: |
| Diagnostics full refresh | 2,513,064 us | 2,635,576 us | +122,512 us (+4.87%) |
| Diagnostics scan | 1,727,816 us | 1,840,448 us | +112,632 us (+6.52%) |
| Diagnostics power-up | 85,462 us | 92,541 us | +7,079 us (+8.28%) |
| Diagnostics shutdown | 699,698 us | 702,478 us | +2,780 us (+0.40%) |
| Ordinary full refresh | 2,509,276 us | 2,640,882 us | +131,606 us (+5.25%) |

Three same-boot diagnostics refreshes returned Ok/verified shutdown/Idle
(2,635,576 / 2,635,561 / 2,635,560 us; scan 1,840,448 / 1,840,485 /
1,840,484 us; max refill 1,587 us, min margin 253 us, max late 1 us, max
handoff 193/192/192 us), each with `SupervisionReport { mode_irq: true,
arm_successes: 1, disarms: 1, checkpoints: 125, input_checks: 232,
line_checks: 48354, events: 0 }`; ordinary normal/invert returned
2,640,882 / 2,640,870 us. The deltas versus `a7e70e3` are separate
builds/runs and include the IRQ shadow plus code changes; they are observed
overhead, not a pure A/B study. All existing checks and the 500 ms dwell
remain. See [device evidence](evidence/pgood-irq/README.md). No event
pulse/latency measurement or check reduction has been performed; do not
claim a speedup from host tests.

## Controlled same-ELF POLLED vs IRQ A/B (`5ba48f7`)

The focused follow-up experiment branch added a panel-off P1.7/GPIO34 safe
fixture, boot-time mode selection before initialization, and phase I2C
transaction counters. Exact diagnostics ELF
`b8b29af601c9544dbbb2b394eef51ce1b08f93f724298543fb2ffd691f4ed004`
(213,392 B app), lock `dfc1ea57…`, flash backup `17f94e23…`; identical ELF,
board, clocks, PSRAM, chart and toolchain for both modes, fresh boot each,
no live mode switching.

| Path | POLLED | IRQ | Delta |
| --- | ---: | ---: | ---: |
| Full refresh repeat runs (us) | 2,519,708 / 2,519,710 | 2,659,045 / 2,659,047 | +139,337 (+5.53%) |
| Scan (us) | 1,736,238 | 1,866,062 | +129,824 (+7.48%) |
| Power-up (us) | 88,430 / 88,432 | 95,422 / 95,425 | +6,993 (+7.91%) |
| Shutdown (us) | 695,040 | 697,560 | +2,520 (+0.36%) |
| I2C transactions | 2,626 | 3,507 | +881 |
| Max refill / max late / max handoff (us) | 1,590 / 1 / 190 | 1,590 / 1 / 190 | unchanged |
| Min producer margin (us) | 255 | 253 | -2 |

IRQ transaction deltas: +464 SPV/setup (8/frame), +348 post-frame rail
checks (6/frame), +27 arm (4.30 ms), +15 disarm (2.15 ms), +6 frame-0 check
and +21 other power-up/shutdown. These extra I2C reads account for ~96% of
the 139.3 ms delta; the 48,355 line checks and ISR add only ~40 us of row
time. The same-ELF rows use the current full frame audits, monitored SPV
reads and six-transaction polled baseline; no check was reduced.

Historical reference columns remain separate builds/runs (this ELF includes
fixture/A-B instrumentation and code layout): `a7e70e3` #84
2,513,064 us full / 1,727,816 scan; `b4c27ce` #95 2,635,576 / 1,840,448;
this ELF POLLED 2,519,710 / 1,736,238 and IRQ 2,659,047 / 1,866,062. The
proposed simplified hybrid policy (not implemented or promoted) and
detection-gap analysis are in [PGOOD supervision](pgood-supervision.md).
Complete logs and profiles: [fixture/A-B evidence](evidence/pgood-fixture-ab/README.md).

## Power supervision audit (carried forward)

The #65/#66 records are archived on `main` under
[docs/archive](archive/README.md): the
[power lifecycle and performance audit](archive/power-performance-audit.md)
recovers the 1566 ms vendor white-update return, its unrecorded shutdown
boundary, the #65 theoretical scan floor and the ED052TC4 Ted constraint.
The vendor number must not be interpreted as verified-off latency. Keep the
500 ms dwell and current checks pending evidence. The original
[interrupt-supervision proposal](archive/pgood-supervision-pr66.md) is
retained as design input; the current #87 contract is in
[PGOOD supervision](pgood-supervision.md).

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
| Hardened consolidated `a7e70e3` | 2513.1 | 1727.8 | IRAM fill wrapper; first image slot prefill; 248 us min margin |

The native 8-bit transport was improved through paired expander reads,
repeat-stop avoidance, encoder tuning, IRAM placement and lean polling, but
was retired from the production path after the explicit 16-bit finite-chain
engine proved faster and simpler to maintain. Encoder/CPU benchmark surfaces
were also retired. Detailed older measurements and failed experiments are
preserved in [testing-history.md](testing-history.md),
[demo-history.md](demo-history.md), [evidence](evidence/README.md) and
[HISTORY.md](../HISTORY.md).
