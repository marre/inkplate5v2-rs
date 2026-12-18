# APP-off Normal LUT4 baseline

**2026-12-18 · Detached logic-only baseline on one ESP32 v3.1 board.
No routed, powered, scope, analog or optical evidence.**

Source tree committed as `ecc0afc` on `experiment/normal-lut4-baseline`
(stacked on PR #71). The release demo was built with
`explicit-input-controls,explicit-normal-control` (40 MHz) and
`explicit-input-controls,explicit-normal-control,explicit-psram-80`
(80 MHz opt-in). Verified ELF SHA-256:

- 40 MHz (`F80mS40m`): `4c3050d47c76b63956a878fbb260d976b28d0e48362e31a8349f90c4e97d60b4`
- 80 MHz (`F80mS80m`): `2f72bfea0204988235bf2aeac6d914d0ddf9ea7ece466a8000654e357ff69b60b`

Cargo.lock SHA-256 `dfc1ea574a14384e0f3f0f3e222c94f8dc1e5e4c0d1851850429794eae7ada63`.
Same board, toolchain (`rustc +esp` 1.100.0-nightly 860c29730
2026-11-16, esp-hal `7d89def`), espflash 4.7.0 and jumpers as the PR #71
session runs. Each command ran on a fresh boot with
`Initialize: Ok(()); state=Idle`, both Normal PSRAM probe generations
passed (2,109,440 bytes, masks 0x55/0xaa, `APP=false`), and every run
ended `Explicit frame: Ok(...); state=Faulted` with verified digital
shutdown and no APP core. No refresh or panel power was requested. The
device was left Faulted after the final 40 MHz SRAM-window run.

## All-eight-phase CPU comparison

`BENCH WORD LUT4` times three rotated trials of each encoder over all
eight variable phases (5,760 rows of changing chart input from PSRAM).
Medians in µs:

| Profile | Two-stage | Fused direct | Fused cached | Word LUT4 |
| --- | ---: | ---: | ---: | ---: |
| 40 MHz PSRAM | 636827 | 498282 | 501024 | 381831 |
| 80 MHz PSRAM | 523061 | 384520 | 387263 | 268072 |

LUT4 is 23.4% below fused direct at 40 MHz and 30.3% below at 80 MHz,
but still costs 66.3 µs/row at 40 MHz and 46.5 µs/row at 80 MHz for
the variable phases. Independent validation took 4.86 s and 4.74 s and
is excluded from the timing totals.

## Phase-zero 640-row streaming matrix

Each `BENCH WORD LUT4` command ran the 15 single-core cases (six dual
cases were absent) with 8/16/32 rows per block. The 32-row figures are
below (8/16-row values are in the logs). The nominal row period from
the 720-row uniform chain is about 24.1 µs, so a 32-row block budget is
about 771 µs (prefilled 32-row observed DMA window 791 µs including
start/stop).

| Profile / input | Command | Stage copy µs | Max refill µs | SingleOverlap elapsed µs | Max handoff µs | Idle after refills |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| 40 full PSRAM | BENCH WORD LUT4 | 0 | 2157 | 48806 | 103 | 19/19 |
| 80 full PSRAM | BENCH WORD LUT4 | 0 | 1525 | 36172 | 103 | 19/19 |
| 80 32-row PSRAM window | LUT4 PSRAM WINDOW | 0 | 973 | 24707 | 64 | 19/19 |
| 40 32-row SRAM window | LUT4 SRAM WINDOW | 1936 | 769 | 17804 | 29 | 19/19 |
| 40 32-row SRAM repeated | LUT4 SRAM REPEAT | 1936 | 769 | 17808 | 29 | 19/19 |
| 80 32-row SRAM window | LUT4 SRAM WINDOW | 1041 | 769 | 17806 | 28 | 19/19 |
| 80 32-row SRAM repeated | LUT4 SRAM REPEAT | 1041 | 769 | 17805 | 29 | 19/19 |

Other matrix controls at 32 rows:

- `Prefilled` (already encoded): 18,674 µs (40) / 18,044 µs (80)
  elapsed, max handoff 28 µs; DMA itself observes 15,814 µs for 20
  blocks.
- `PsramCopy` (expanded copy, no encoding): max refill 3,379 µs (40) /
  1,863 µs (80); `SramWrite` constant writes: 66 µs both.
- Logs: [40 full](4c3050d-normal40-lut4.log),
  [80 full](2f72bfe-normal80-lut4.log),
  [80 PSRAM window](2f72bfe-normal80-lut4-psram-window.log),
  [40 SRAM window](4c3050d-normal40-lut4-sram-window.log),
  [40 SRAM repeat](4c3050d-normal40-lut4-sram-repeat.log),
  [80 SRAM window](2f72bfe-normal80-lut4-sram-window.log),
  [80 SRAM repeat](2f72bfe-normal80-lut4-sram-repeat.log).

## Image-cadence headroom

Uniform frames use a prefilled 720-row descriptor chain (17,345 µs
measured; near the 18–20 ms uniform target) and do not need LUT4
encoding. The image schedule is the relevant target: the existing
explicit-frame target is initially near 60–65 ms per image frame,
or about 83–90 µs/row (64 ms comparison = 88.9 µs/row), so a 32-row
block has roughly 2,667–2,889 µs. The earlier 24 µs row cadence is the
back-to-back uniform-chain clock, not the image exposure target.

Against the ~2.84 ms 32-row image budget:

| Profile / input | Max refill µs | Share of 32-row budget | Headroom |
| --- | ---: | ---: | ---: |
| 40 full changing PSRAM | 2157 | ~76% | ~24% |
| 80 full changing PSRAM | 1525 | ~54% | ~46% |
| 80 PSRAM window | 973 | ~34% | ~66% |
| 40/80 SRAM window/repeat | 769 | ~27% | ~73% |

For all block sizes the full-PSRAM 40 MHz case stays near 76–79% of
the 83–90 µs/row budget (8 rows: 563 µs; 16: 1099 µs; 32: 2157 µs).
`already_idle_after_refill` was 19/19 because the benchmark blocks are
finite 32-row chains and the producer is slower than the back-to-back
row clock; with an explicit deterministic image cadence this means the
producer must be paced by a longer row schedule, not by accidental DMA
idle gaps. Scaling the measured phase-zero 640-row `SingleOverlap`
elapsed to 720 rows projects ~54.9 ms/frame at 40 MHz and ~40.7 ms at
80 MHz, inside 60–65 ms but with only ~5–10 ms whole-frame margin at
40 MHz before frame setup/settle and supervision. The eight-phase CPU
comparison is ~47.7 ms per 720-row phase at 40 MHz and ~33.5 ms at
80 MHz (from 381,831/268,072 µs for 5,760 rows), consistent with that
margin.

Copying a 32-row PSRAM window into SRAM once costs 1,936 µs at 40 MHz
and 1,041 µs at 80 MHz in addition to the 769 µs encoding; doing that
for every changing block would consume ~95% of the 40 MHz budget and
is unnecessary when direct full-PSRAM encoding already fits. The SRAM
window/repeated controls are best-case bounds, not a proposed staging
pipeline.

## Full 720-row eight-phase image block

The new detached `BENCH WORD LUT4 IMAGE` path (source commit `486e5c4`)
streams all eight variable phases over the full 720 changing chart rows in 45 blocks of 16 rows,
using the same finite-chain start/stop owner and LUT4 kernel. Each
phase's encoded blocks are independently checked against the scalar
Gray4 reference before timing and again at the end. Timed elapsed
excludes that separate validation pass. Results (all eight phases
were within the shown ranges):

| Profile | ELF SHA-256 | elapsed/phase µs | refill sum/phase µs | max refill µs | start / max-start / wait / max-wait / max-handoff µs | validation/phase µs | Idle after refills |
| --- | --- | ---: | ---: | ---: | --- | ---: | ---: |
| 40 MHz | `bdb7c942ed9e1185d533834678fa7ed28fe52078fb4f05b3b2d52aa63c04a7c8` | 56156–56195 | 47618–47659 | 1107–1108 | 4378–4430 / 184–185 / 1824–1851 / 378 / 114–115 | 188103–188132 | 44/44 |
| 80 MHz | `143f2ae5d04684c598f51065bdd1c1851350b8a184bb15619afaee78692d9a45` | 41950–41958 | 33718–33755 | 791–792 | 4382–4424 / 183–186 / 1830–1844 / 378–381 / 114–115 | 173814–173846 | 44/44 |

The worst 16-row refill is 69.3 µs/row at 40 MHz and 49.5 µs/row at
80 MHz. Against a 60–65 ms/720-row image target (83.3–90.3 µs/row,
1333–1444 µs per 16 rows), 40 MHz uses ~77–83% of the block budget
and 80 MHz ~55–59%. Elapsed excludes frame setup/settle, SPV/vertical
start and PGOOD/PMIC supervision; no supervision cost is included yet.
Both profiles leave DMA idle after all 44 refills because the producer
is paced by the finite 24 µs-clock blocks rather than a deterministic
60–65 ms row schedule. Logs:
[40 MHz image](bdb7c94-normal40-lut4-image.log),
[80 MHz image](143f2ae-normal80-lut4-image.log).

## Remaining baseline gaps

The baseline confirms 40 MHz APP-off single-core LUT4 has positive
per-block margin for the image target; 40 MHz should remain the
conservative baseline and 80 MHz the opt-in comparison. The full
720-row eight-phase stream still uses 16-row blocks and does not yet
include PGOOD/PMIC supervision, frame setup/settle or vertical start,
exact stack/SRAM budget, or a deterministic explicit timing-word row
cadence. Those must be measured with the focused integration work
before any powered explicit refresh. No production refresh path was
changed and no powered, routed, scope, analog or optical test was
performed.
