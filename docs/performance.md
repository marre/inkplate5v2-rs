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

## PGOOD IRQ-shadow qualification (issue #87, historical)

Device verification on exact `b4c27ce` (`feature/87-pcal6416a-owner-pgood-irq`)
with the IRQ shadow selected (`mode_irq: true`) measured (historical
qualification stage; superseded for the normal path by the simple IRQ policy
above):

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

## Controlled same-ELF POLLED vs IRQ A/B (`8f74f1a`)

The focused follow-up experiment branch added a panel-off P1.7/GPIO34 safe
fixture, boot-time mode selection before initialization, and phase I2C
transaction counters. Exact diagnostics ELF
`7c621c098e61bdaca143673763612f4df930a49bfd2fc4901fda465d444be8bf`
(212,992 B app), lock `dfc1ea57…`, flash backup `3362e683…`; identical ELF,
board, clocks, PSRAM, chart and toolchain for both modes, fresh boot each,
no live mode switching.

| Path | POLLED | IRQ | Delta |
| --- | ---: | ---: | ---: |
| Full refresh repeat runs (us) | 2,517,769 / 2,517,757 | 2,657,614 / 2,657,600 | +139,843 (+5.55%) |
| Scan (us) | 1,735,509 | 1,865,895 | +130,386 (+7.51%) |
| Power-up (us) | 87,823 | 94,777 | +6,954 (+7.92%) |
| Shutdown (us) | 694,425 | 696,928 | +2,503 (+0.36%) |
| I2C transactions | 2,626 | 3,507 | +881 |
| Max refill / max late / max handoff (us) | 1,588 / 1 / 190–191 | 1,588 / 1 / 191 | unchanged |
| Min producer margin (us) | 255 | 253 | -2 |

IRQ transaction deltas: +464 SPV/setup (8/frame), +348 post-frame rail
checks (6/frame), +27 arm (4.29 ms), +15 disarm (2.13 ms), +6 frame-0 check
and +21 other power-up/shutdown. These extra I2C reads account for ~96% of
the 139.8 ms delta; the 48,355 line checks and ISR add only ~35 us of row
time. The same-ELF rows use the current full frame audits, monitored SPV
reads and six-transaction polled baseline; no check was reduced.

Historical reference columns remain separate builds/runs (this ELF includes
fixture/A-B instrumentation and code layout): `a7e70e3` #84
2,513,064 us full / 1,727,816 scan; `b4c27ce` #95 2,635,576 / 1,840,448;
this ELF POLLED 2,517,757 / 1,735,509 and IRQ 2,657,600 / 1,865,895. The
proposed simplified hybrid policy (not implemented or promoted) and
detection-gap analysis are in [PGOOD supervision](pgood-supervision.md).
Complete logs and profiles: [fixture/A-B evidence](evidence/pgood-fixture-ab/README.md).

## Supported simple IRQ scan path (normal IRQ tokens, device-verified)

Maintainer decision after the `8f74f1a` A/B selected the simpler policy and
consolidated it as the normal `Inkplate5V2::initialize()` path when the
application supplies optional IRQ tokens: verified startup/OE/final audit
with one cached SPV write per transition, IRQ line/sticky checkpoints and no
intermediate frame audits. Omitting IRQ tokens retains validated polling; the
recorded shadow is diagnostics-only. Optical-accepted tested source
`590b88d`, diagnostics ELF
`8fb2a97cfbf113c7f7bca456dcd9cdd5b6ef27087e71538f5a568397e0ecd39f`
(212,880 B app), lock `dfc1ea57…`, pre-flash backup `113fd479…`; same ELF,
board, clocks, PSRAM, chart and toolchain for POLLED and SIMPLE; fresh boot
each; `INIT POLLED` (control) vs `INIT SIMPLE` selected before initialization.

| Path (repeat runs) | POLLED | SIMPLE | Delta |
| --- | ---: | ---: | ---: |
| Serial full refresh (us) | 2,514,341 / 2,514,340 | 2,296,485 / 2,296,480 | -217,860 (-8.66%) |
| Profile total (us) | 2,514,220 / 2,514,219 | 2,296,361 / 2,296,356 | -217,863 |
| Scan (us) | 1,728,457 | 1,497,639–1,497,642 | -230,818 (-13.35%) |
| Power-up (us) | 85,821–85,822 | 92,742–92,744 | +6,921 (+8.06%) |
| Shutdown (us) | 699,941 | 705,975 | +6,034 (+0.86%) |
| I2C transactions | 2,642 | 1,087 | -1,555 |
| Max refill / max late (us) | 1,625 / 1 | 1,590 / 1 | -35 / 0 |
| Min producer margin (us) | 251 | 253 | +2 |
| Max handoff (us) | 188 | 184 | -4 |

SIMPLE healthy phase counts: power_up 536 (arm 27), setup/SPV 116/116 (one
write per transition, 2/frame), rail_before 0, rows/settle 0, rail_after 24
(one final audit), shutdown 411 (disarm 15); polled has setup/SPV 696/696,
rail_before 18 and rail_after 1,044. Each SIMPLE refresh returned Ok,
verified shutdown/Idle, `events: 0`, `SupervisionReport { mode_irq: true,
simple_scan: true, checkpoints: 9, input_checks: 0, line_checks: 48120 }`;
polled reported zero counts. The ~230 ms scan / ~218 ms full gain met the
maintainer direction target (~1.50 s scan / ~2.29 s full) on this unit; it is
one-unit evidence, not a safety acceptance criterion. The operator visually
accepted this exact tested source `590b88d` (normal-path optical acceptance
only, not analog/powered-fault qualification). The final consolidated source
`3e5b475` changed normal API selection and produced a different ELF
`0904f22e…` (213,072 B app, backup `a42561de…`), staged and powered-verified
separately: normal-API IRQ repeat 2,297,286 us serial / 1,498,281 scan with
1,087 I2C vs POLLED 2,514,479 / 1,728,421 and 2,642 I2C (delta -217,193 full
/-230,140 scan; max refill 1,591 vs 1,622 us, min margin 255 vs 254 us, max
late 1 us, max handoff 188 us); no new visual observation recorded for that
ELF. The accepted coverage trade-off (deferred expander POR/IRQ-loss and
non-PGOOD PMIC faults to final audit; no heartbeat or further routine scan
reads) is documented in [PGOOD supervision](pgood-supervision.md). Staged
panel-off/logic-only evidence, logs and remaining limits:
[simple-IRQ evidence](evidence/simple-irq-scan/README.md).

## Power supervision audit (carried forward)

The #65/#66 records are archived on `main` under
[docs/archive](archive/README.md): the
[power lifecycle and performance audit](archive/power-performance-audit.md)
recovers the 1566 ms vendor white-update return, its unrecorded shutdown
boundary, the #65 theoretical scan floor and the ED052TC4 Ted constraint.
The vendor number must not be interpreted as verified-off latency. The
500 ms dwell and all supported checks remain, with the simple IRQ policy's
accepted deferred-fault bounds and no-heartbeat decision documented in
[PGOOD supervision](pgood-supervision.md). The original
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

## Issue #138 experimental producer-only comparison (2026-12-27)

Panel-off, CPU-only, single-core 240 MHz, Wi-Fi off, 40 MHz Normal PSRAM;
exact ELF `ea7b0f94…216b87` for `compact_probe` (`compact-native16`), two
fresh boots with identical results. Each encoder converted the same immutable
720-row Gray4 chart for all 9 phases (6,480 changing rows); an untimed
full-frame read warm-up removed chart-draw dirty-cache order bias. Values
are per-row CCOUNT; elapsed excludes unrelated validation/serial output.

| Encoder (row size) | CCOUNT mean / p50 / p95 / p99 / max | Mean row | 9×720 row sum / wall |
| --- | --- | ---: | ---: |
| Explicit (1536 B) | 14,877 / 14,849 / 14,849 / 16,311 / 16,311 | 61.990 µs | 401,694 / 407,416 µs |
| Native8 (336 B) | 15,096 / 15,076 / 15,077 / 15,564 / 16,051 | 62.941 µs | 407,602 / 413,530 µs |
| Native16/SPH (672 B) | 14,793 / 14,774 / 14,774 / 15,261 / 15,749 | 61.639 µs | 399,419 / 405,780 µs |

PSRAM row reads dominate the producer: compact native16 is only 0.57% faster
than explicit and native8 is 1.47% slower, despite 56.25% less DMA payload
(672 B vs 1,536 B) and half the output stores. LUT setup (native16 25,471
cycles/phase, 512 B tables vs explicit 34,761 cycles + 2,560 B) and tail
init are separate small costs. This is a negative *producer* result for
compact encoding, not a transport verdict; it does not establish sustained
native row cadence, DMA overlap, guards or optical equivalence. Full path,
error-injection/host checks, ELF/IRAM audit and raw logs:
[producer evidence](evidence/compact-native16/producer/README.md).

### Final exact-HEAD #138 measurements (source `7dace11`, ELF `fc52f35d…546c5`)

Final rerun with `compact_probe` (`compact-native16`) on the exact branch HEAD:
producer 9×720 row sums were explicit 401,693 µs, native8 407,621 µs,
native16 399,402 µs (code-layout shift only; conclusion unchanged). Detached
native16 finite-row transport (16 MHz, two 672 B slots, full checked
reset/stop/start per row) measured 712,487 µs for 6,480 overlapped-changing
rows (~109.7 µs/row mean, p99 157.1 µs, max 168.4 µs), 801,880 µs sequential
(~123.5 µs/row), and 39,338 µs for 720 overlapped-prefilled rows (~54.4 µs
floor). Clock sweep readbacks were 16 MHz `CLKM_CONF=0x104005`, 13.33 MHz
`0x104006`, 8 MHz `0x10400a`; overlapped-changing 6,480 rows stayed ~712.5 ms
at all three clocks while the prefilled floor scaled 54.43→56.30→70.77 µs.
Routed logic-only qualification passed 1/2/32/720/6,480 changing rows in
normal and inverted modes with exact per-row CL 336, SPH-low 320, LE 1,
expected D0/D1 gates, CL counter kept running across the selector handover and
verified release; its diagnostic instrumentation (PCNT + per-row
reference/slot checks) expanded 6,480 rows to 2,438,640 µs (3.42× detached,
corrected from an earlier arithmetic slip) and is not a production timing
result.

The independent explicit reduced-filler logic-only control (same 24-row slots
and 16 MHz profile, unchanged guards/deadlines, slot gap kept at 209 µs)
measured 9-phase 270-block rows walls / minimum margins of baseline 79.625 µs:
571,045 µs / 335 µs; 77 µs: 554,031 µs / 272 µs; 75 µs: 541,070–541,071 µs /
224 µs; 72 µs: 521,631 µs / 152 µs (max refill 1,501 µs, max late 1 µs, max
handoff 188–191 µs, pads/cleanup pass, repeated boots match within ≤1 µs).
Effective row cadence including the 209 µs slot gap is 88.12 µs/row baseline
and 80.50 µs/row at the 72 µs in-block target; the derived full-refresh
projection (~2.51 s → ~2.46 s, or -1.97%) assumes the 49 uniform/clean/park
frames and setup/shutdown are unchanged and is not a measured full refresh.

Focused PSRAM attribution on the same ELF (rotated fresh-boot
`BENCH PSRAM 0/1/2`): changing-PSRAM explicit encode 62.02 µs/row vs read-only
aligned checksum 50.69 µs, copy 51.52 µs, warm/repeated cached encode
~20.0 µs/row, SRAM checksum 8.80 µs, store-only 3.53 µs; 4-row SRAM staging
end-to-end 71.53 µs/row (+15.0%) and 4-row tile encode-only 20.31 µs/row plus
334.4 ms total staging (474.8 ms wall) are net losses vs direct 408.3 ms.
Cold-after-draw 720-row pass retained: mean 64.57 vs 62.02 µs/row (p99
101.8 µs, dirty-cache writeback cost not hidden). Active explicit production
baseline: max refill 1,501 µs, min margin 335 µs, effective 88.12 µs/row;
native16 active-DMA producer mean 61.78 µs vs CPU-only 61.63 µs. PSRAM/cache
source fetch dominates; no narrow safe code optimization was found (no-op/
no-go; 80 MHz historical #70/#72 context only, no production clock change).
Decision: native16 transport is negative/marginal-stop; reduced explicit
filler at 72 µs is the positive lower-risk candidate for separate waveform/
optical review. No optical, analog or powered-mode-switch claim is made.
Full evidence and logs:
[issue #138 evidence](evidence/compact-native16/README.md) and
[PSRAM attribution](evidence/compact-native16/psram-attribution/README.md).

### Comparative decision table (measured and derived)

| Candidate | Measured 9×720 row walls | Effective cadence | Worst producer/transport margin | SRAM / switching cost | Decision |
| --- | ---: | ---: | ---: | --- | --- |
| Current explicit baseline (logic-only active DMA, 24-row 79.625 µs in-block / 2120 µs slot) | 571,045 µs (270 blocks) | 88.12 µs/row incl. slots | max refill 1,501 µs (62.54 µs/row block bound), min margin 335 µs; max late 1 µs, handoff 188 µs | existing explicit 73,728 B arena + descriptors/tables linked; no new cost | baseline |
| Reduced-filler explicit (72 µs in-block / 1937 µs slot, same guards) | 521,631 µs (270 blocks) | 80.50 µs/row incl. slots | max refill 1,501 µs, min margin 152 µs; max late 1 µs, handoff 189 µs | +0 arena cost; derived full-refresh ~2.46 s (unverified) | positive lower-risk candidate; optical review pending |
| Native16 compact transport (16 MHz, two 672 B slots, full reset/stop/start) | 712,487 µs measured (detached, overlapped changing; p99 157.1 µs, max 168.4 µs) | 109.72 µs/row measured | producer ~61.7 µs/row; no positive cadence margin at ≤70 µs (non-overlapped handoff/guards make sustained >70) | +1,368 B native arena + descriptors/IRAM code; hybrid clock-switch/ownership design not implemented (HAL runtime clock blocker); both arenas remain linked, no 72 KiB reclaim | negative/marginal-stop; do not proceed to powered hybrid |
| PSRAM attribution controls (CPU-only) | direct 408,304 µs; staged 469,519 µs; tile 474,837 µs; checksum 333,062 µs | direct 62.02 µs/row; cached/SRAM ~20.0 µs/row | active native16 producer mean 61.78 vs CPU-only 61.63 µs | `ATTR_SCRATCH` 3,840 B scratch; scratch 25,920 B sample log; no new architecture | no-op/no-go on encoder; source-fetch bound |

Measured entries are explicitly tagged above; derived full-refresh projections
assume unchanged 49 uniform/clean/park passes and shutdown and remain
unverified. All panel-off/logic-only; no analog, optical, powered mode-switch
or multicore claim.
