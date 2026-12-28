# Performance measurements

Measured/observed on one Inkplate 5 Gen 2 (classic ESP32, ED052TC4,
240 MHz CPU, 16 MHz CL nominal, 400 kHz I2C, Normal single-core PSRAM,
LUT4 explicit engine), with 40 MHz as the historical baseline and 80 MHz as
the typed default candidate in draft PR #140 unless marked historical. BSP/EPDPi full refresh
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

## Typed 80 MHz default / 40 MHz explicit profile (issue #138, PR #140)

Source `7a30495a7db94a0869b0e4b3caf0edc948d75a1f` on
`feature/138-psram80-profile` (based on current main `ee503d4`), built from
fresh target directories with the pinned toolchain/lock recorded in
[profile evidence](evidence/psram80-profile/logs/identity.txt). Exact
blocking diagnostics ELFs: 80 MHz `a8305f59…55d06`, 40 MHz rollback
`cf219faf…6cdd0`; ordinary and Embassy variants and hashes are in
[the evidence record](evidence/psram80-profile/README.md). Panel-off and
operator-authorized powered tests ran; the operator visually confirmed
normal/invert representative grayscale output at 80/40 MHz. No scope/LA,
analog rail or energy measurement is claimed; #91 unrelated configuration
work remains open.

| Profile / schedule | `ExplicitLogicReport` (counted normal/invert) | Refill distribution µs (28 samples) | Counts (all 8 runs) |
| --- | --- | --- | --- |
| 80 MHz default / 60 us in-block, 1440 us block, 1649 us slot | 30 blocks, max refill 1,023, min margin 333–334, late 1, handoff 165, diagnostic elapsed 797,362–797,385 us | min 1,017 / mean 1,020 / p50 1,021 / p95 1,023 / p99 1,023 / max 1,023 | blocks=30, rows=720, CL=241920, SPH-low=230400, LE=720, D0-high=17280, D1-high=0, mismatches=0 |
| 40 MHz rollback / 79.625 us in-block, 1911 us block, 2120 us slot | 30 blocks, max refill 1,497, min margin 324–325, late 1, handoff 162–163, diagnostic elapsed 826,907–826,914 us | min 1,491 / mean 1,493–1,494 / p50 1,494 / p95 1,497 / p99 1,497 / max 1,497 | same exact expected totals, mismatches=0 |

The 80 MHz schedule is the measured conservative candidate from the
archived experiment (60 us target, 337 us experimental minimum margin,
443.5 ms experiment nine-phase duration); the production candidate's counted
diagnostic includes expected-row precomputation and PCNT reads, so its
elapsed (~797 ms) is instrumentation-inflated and not a production scan
time. Its refill distribution and unchanged production guards (margin
333–334 us, late 1 us) match the expected conservative headroom. The 40 MHz
rollback uses the unchanged 1911/2120 schedule and shows the expected
~1.5 ms refill / ~324 us margin. Three cold boots per profile passed full
4,194,304 B masks 0x55/0xaa plus 4 address-sensitive rounds and readback
verification; exact ordinary and Embassy diagnostics ELFs booted both
profiles; an Embassy 80 MHz counted logic run passed (margin 328 us, late
15 us).

Powered normal/invert refreshes were separately authorized and run with the
operator monitoring the screen; the operator reported all normal/inverted
images correct. Every diagnostic/ordinary/Embassy/async refresh returned
verified shutdown and Idle with zero supervision events. Measured powered
refresh boundaries (exact ELFs; 40 → 80 MHz): blocking diagnostics total
2,289,635–2,289,640 → 2,157,064–2,157,095 µs (-~132.5 ms, -5.8%);
scan 1,490,072 → 1,358,323 µs; image rows 571,807 → 444,666 µs
(-127,141 µs, -22.2%); uniform rows 850,563 → 850,585 (unchanged);
shutdown 706,395 → 706,408; margin 323–325 → 333 µs; max refill
1,499 → 1,027 µs; late 1 µs; events 0. Ordinary blocking totals
2,296,835–2,296,840 → 2,164,530–2,164,541 µs. Embassy compatibility
totals 2,286,013–2,293,189 → 2,161,017–2,161,022 µs (margin 310 → 319 µs,
late 5 → 3 µs, events 0). Async Embassy worker totals
2,295,903–2,295,916 → 2,163,239–2,163,242 µs (scan 1,499,058–1,499,065 →
1,367,029–1,367,030; margin 301 → 304 µs; late 1 µs; handoff 193–194 µs;
all Ready/Idle/verified shutdown). `RECOVER` after an already-cleaned
terminal logic check remains fail-closed (`digital_shutdown_verified=false`,
no rearm); active-fault first-recovery remains existing host/earlier
fault-path coverage. See [profile evidence](evidence/psram80-profile/README.md)
and raw [powered logs](evidence/psram80-profile/logs/powered/).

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

### Earlier 40 MHz comparative decision table (source `7dace11`, measured and derived)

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

### 80 MHz Normal single-core PSRAM diagnostic follow-up (source `7a65419`)

This was a separately authorized, opt-in diagnostic (`compact-psram80` on
`compact_probe` only) using HAL `PsramCacheF80mS80m`; `PsramCacheF80mS40m`
remained the matched 40 MHz control and production default. Normal mode,
AutoDetect size, 240 MHz CPU, single core, Wi-Fi off, same chart/kernels and
opt-level 2 were held constant; no raw clock/size writes, runtime clock switch
or production change was made. Preflight on ESP32 rev v3.1 / 4 MB flash
verified full 4,194,304 B mapped capacity, two full-capacity masks 0x55/0xaa,
stable readbacks over 3 cold boots per profile and all performance boots, and
7.28% app/partition fit. The 40/80 readback distinction was repeatable:
40 MHz `SPI0.date=0x81604270`, `SPI0.clock=0x1001`,
`SPI0.cache_sctrl=0x15c18834`; 80 MHz `SPI0.date=0x01604270`,
`SPI0.clock=0x80000000`, `SPI0.cache_sctrl=0x15c1c834`; DPORT Normal controls
were `0x28/0x20` in both. HAL F80m family keeps flash at 80 MHz in both
(`F80mS40m` vs `F80mS80m`); boot-banner `SPI Speed 40MHz` is the pre-HAL
bootloader stage. No PSRAM physical ID is read by pinned HAL; #91 owns any
production profile qualification. The device was restored to the verified
40 MHz default ELF after the runs. Exact ELFs: 40 MHz `2abd9c09…defbbb`
(`compact-native16`); 80 MHz `1ae58209…d4ebaf`
(`compact-native16,compact-psram80`); identity/logs:
[80 MHz evidence](evidence/compact-native16/psram80/README.md).

#### 40/80 MHz comparative decision table (measured, derived and unqualified)

All entries are single-core, logic-only/CPU-only or panel-off; 80 MHz is a
diagnostic profile, not a supported production change. Explicit reduced-filler
rows include the two 24-row slots, 209 µs nominal gap and unchanged
guards/deadlines; refill percentiles are over 260 real 24-row refills
(phase-0/block-0 no-fill sample excluded); max late was 0 µs and max handoff
187–191 µs in all filler runs. Memory footprint is common to both profiles:
explicit arena 73,728 B and native arena 1,368 B remain linked, attribution
scratch 3,840 B and sample buffer 25,920 B remain, `.bss=121,184 B` unchanged;
`compact-psram80` adds no SRAM, and no hybrid switching is implemented.
Derived full-refresh projections (~2.508 s reference) assume the 49
uniform/clean/park frames and setup/shutdown are unchanged and are not
measured.

| Candidate / control | Measured 40 MHz | Measured 80 MHz | Margin / jitter, nine-phase duration, memory and decision |
| --- | --- | --- | --- |
| Explicit producer (1536 B), changing PSRAM | 61.99 µs/row; p50/p95/p99/max 14,849/14,849/16,311/16,311 cy; 407,548 µs wall | 42.24 µs/row; 10,109/10,109/11,573/11,573 cy; 279,568 µs wall | 80 MHz 1.47× faster; direct path remains best; source-fetch bound |
| Native16/SPH producer (672 B) | 61.63 µs/row; 14,773/14,774/15,261/15,261 cy; 405,691 µs wall | 41.93 µs/row; 10,033/10,033/11,008/11,009 cy; 277,354 µs wall | Only 0.57%/0.74% faster than explicit; ranking unchanged; no output-store win |
| Native8 producer (336 B) | 62.94 µs/row; 15,078/15,078/16,538/16,538 cy; 413,105 µs wall | 43.19 µs/row; 10,338/10,338/11,800/11,800 cy; 285,472 µs wall | 1.54%/2.26% slower than explicit; encoder-only/negative |
| Explicit PSRAM changing control | 61.99 µs/row; p50/p99 14,840/16,303 cy; 407,360 µs wall; 10.18 MB/s | 42.20 µs/row; 10,100/11,076 cy; 279,142 µs wall; 14.86 MB/s | Direct fetch dominates; 80 MHz reduces fetch time |
| Explicit PSRAM ColdPhase0 after draw | 64.53 µs mean; p99 24,441 cy (101.84 µs); max 103.80 µs; 47,092 µs wall | 43.49 µs mean; p99 14,901 cy (62.09 µs); max 64.11 µs; 31,887 µs wall | Cold dirty-cache cost retained (+2.54/+1.29 µs, +4.1%/+3.1%); not hidden |
| Explicit PSRAM warm repeated | 20.05 µs/row; p99 4,812 cy; 133,315 µs wall | 20.05 µs/row; 4,812 cy; 133,297 µs wall | Cached compute/store floor unchanged by PSRAM clock |
| Explicit SRAM repeated | 20.03 µs/row; 4,808 cy; 133,384 µs wall | 20.03 µs/row; 4,808 cy; 133,367 µs wall | Compute/LUT/store floor unchanged |
| PSRAM read-only aligned checksum | 50.73 µs/row; p50/p99/max 12,148/13,609/13,609 cy; 333,063 µs wall; 12.45 MB/s | 30.98 µs/row; 7,408/8,867/8,868 cy; 204,844 µs wall; 20.25 MB/s | Confirms source fetch cost falls ~39% at 80 MHz |
| PSRAM→SRAM copy control | 51.52 µs/row; p99/max 13,796/13,796 cy; 338,714 µs wall; 12.24 MB/s | 31.77 µs/row; 9,054/9,054 cy; 210,477 µs wall; 19.70 MB/s | Copy adds ~0.8–2.5% over checksum; still source-cost dominated |
| Explicit SRAM staged end-to-end | 71.53 µs/row; p99/max 19,069/19,069 cy; 469,518 µs wall; 8.83 MB/s | 51.75 µs/row; p99/max 13,355/13,842 cy; 341,261 µs wall; 12.15 MB/s | +15.4%/+22.6% vs direct; net loss at both profiles |
| Explicit SRAM tile encode-only (staging separate) | 20.32 µs encode/row + 334.8 ms staging; 475,606 µs wall | 20.32 µs encode/row + 206.9 ms staging; 347,880 µs wall | Encode unchanged; wall +16.8%/+24.6% vs direct; net loss |
| SRAM read-only checksum | 8.80 µs/row; 2,113 cy; 59,441 µs wall | 8.80 µs/row; 2,113 cy; 59,440 µs wall | Compute/SRAM cost independent of PSRAM clock |
| Store-only SRAM | 3.53 µs/row; 848 cy; 24,511 µs wall | 3.53 µs/row; 848 cy; 24,511 µs wall | Store control unchanged |
| Explicit active DMA baseline (79.625 µs in-block / 2120 µs slot) | eff 88.07 µs/row; 9-phase 570,680 µs; refill p50/p95/p99/max 1493/1495/1495/1504 µs; min/mean 1490/1493; margin 333 µs | eff 88.07 µs/row; 570,672 µs; refill 1019/1022/1022/1025 µs; min/mean 1016/1019; margin 807 µs | late 0 µs / handoff 188–190 µs; 80 MHz raises refill headroom; baseline |
| Explicit reduced 77 µs in-block / 2057 µs slot | eff 85.44 µs/row; 553,663–553,671 µs; margin 270–271 µs | eff 85.44 µs/row; 553,656–553,663 µs; margin 744 µs | Normal/invert/repeats; refill max 1504/1025 µs |
| Explicit reduced 75 µs / 2009 µs slot | eff 83.44 µs/row; 540,705–540,706 µs; margin 222 µs | eff 83.44 µs/row; 540,707 µs; margin 696 µs | Normal/invert/repeats |
| Explicit reduced 72 µs / 1937 µs slot | eff 80.44 µs/row; 521,269–521,270 µs; margin 151 µs | eff 80.44 µs/row; 521,266–521,268 µs; margin 625 µs | 40 MHz saves 49.4 ms / derived full ~2.46 s (−2.0%); 80 candidate |
| Explicit reduced 68 µs / 1841 µs slot | not measured | eff 76.44 µs/row; 495,348–495,350 µs; margin 529 µs | 80 saves 75.3 ms; derived full ~2.43 s (−3.0%) |
| Explicit reduced 65 µs / 1769 µs slot | not measured | eff 73.44 µs/row; 475,904–475,905 µs; margin 457 µs | 80 saves 94.8 ms; derived full ~2.41 s (−3.8%) |
| Explicit reduced 62 µs / 1697 µs slot | not measured | eff 70.44 µs/row; 456,466–456,467 µs; margin 386 µs | 80 saves 114.2 ms; derived full ~2.39 s (−4.6%) |
| Explicit reduced 60 µs / 1649 µs slot | not measured | eff 68.44 µs/row; 443,511–443,512 µs; margin 337 µs | 80 saves 127.2 ms (22.3% rows); derived full ~2.38 s (−5.1%); conservative useful candidate if #91 qualifies |
| Explicit reduced 58 µs / 1601 µs slot | not measured | eff 66.44 µs/row; 430,544–430,545 µs; margin 289 µs | 80 saves 140.1 ms; derived full ~2.37 s (−5.6%) |
| Explicit reduced 55 µs / 1529 µs slot | not measured | eff 63.44 µs/row; 411,101–411,102 µs; margin 218 µs | 80 saves 159.6 ms; derived full ~2.35 s (−6.4%) |
| Explicit reduced 52 µs / 1457 µs slot | not measured | eff 60.44 µs/row; 391,669–391,673 µs; margin 146–147 µs | 80 saves 179.0 ms; derived full ~2.33 s (−7.1%); lower margin than 40 MHz 72 µs (151 µs) |
| Explicit reduced 50 µs / 1409 µs slot | not measured | eff 58.44 µs/row; 378,698–378,700 µs; margin 97–98 µs | 80 saves 192.0 ms; derived full ~2.32 s (−7.7%); aggressive, near refill floor, not recommended conservatively |
| Native16 detached prefilled (720 rows, 16 MHz) | 54.62 µs/row mean; p99 13,125 cy; max period 210.45 µs; 39,476 µs wall | 54.62 µs/row mean; p99 13,125 cy; max 212.01 µs; 39,481 µs wall | Transport floor unchanged; producer not involved |
| Native16 detached sequential changing (6480) | 123.52 µs/row; p99 36,945 cy; max 165.69 µs; 801,790 µs wall | 103.86 µs/row; p99 31,935 cy; max 146.25 µs; 674,468 µs wall | Producer improves; sequential reset/handoff still costly |
| Native16 detached overlapped changing (6480) | 109.83 µs/row; p99 41,610 cy (173.4 µs); max 279.82 µs; 713,244 µs wall; handoff mean 19.88 µs | 90.07 µs/row; p99 36,315 cy (151.3 µs); max 262.19 µs; 585,201 µs wall; handoff mean 19.87 µs | Still >70 µs viability threshold and slower than explicit; no-go/marginal-stop unchanged; 8/13.33 native clocks not needed |
| Memory / switching cost (common) | explicit 73,728 B arena + native 1,368 B + attr scratch 3,840 B + samples 25,920 B linked; `.bss` 121,184 B; no switch implementation | same `.rwtext/.bss` size and linked arenas; `compact-psram80` adds no RAM; native16 fill still 16-byte aligned at `0x40084690` | No SRAM reclaim/hybrid mode switching; #91 owns profile qualification; full-refresh values above are derived/unverified |

Conclusions from the 40/80 matrix:

- No formerly rejected alternative becomes competitive at 80 MHz: native16
  remains above the 70 µs threshold and slower than the best explicit
  candidate; native8 remains slower; staged/SRAM-tile paths remain net losses;
  direct explicit remains best. The earlier 40 MHz negative conclusions are
  preserved.
- 80 MHz is stable across repeated cold-boot integrity/readback and timing
  boots with no reset/watchdog/fault, so it merits separate **#91**
  operating-profile qualification on this specified WROVER-E board; it is not
  promoted or production-supported here and no production clock was changed.
- The most conservative useful shorter explicit cadence measured at 80 MHz is
  **60 µs in-block** (1649 µs slot, 337 µs minimum margin, 443.5 ms nine-phase
  scan, derived full refresh ~2.38 s). 52 µs retains 146–147 µs and 50 µs
  retains only 97–98 µs margin; both are retained as measured evidence, not
  conservative recommendations. CKV-low dwell changes so optical equivalence
  is unqualified; no panel bias/OE/GMODE/SPV or powered test was performed.
