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

## Headroom finding

APP-off single-core LUT4 does not sustain the 16 MHz-class explicit
row cadence with real changing input:

- Full changing PSRAM source needs 67.4 µs/row at 40 MHz and 47.7
  µs/row at 80 MHz, roughly 2.8x and 2.0x the 24.1 µs row period.
  `already_idle_after_refill` was 19/19 at both profiles: DMA finishes
  before the next block is encoded, leaving an idle gap between finite
  chains.
- Even with the source staged and repeated in internal SRAM and tables
  prepared once, LUT4 needs 769 µs per 32 rows, 24.0 µs/row — essentially
  100% of the ~771 µs nominal budget and ~97% of the measured 791 µs
  window. That best case is repeated rows, not changing blocks, and has
  no margin for staging, per-phase table preparation, start/stop,
  handoff or supervision.
- Copying a 32-row PSRAM window into SRAM once costs 1,936 µs at 40 MHz
  and 1,041 µs at 80 MHz, already above the 32-row budget. Fresh
  staging for every changing block cannot fit.
- 80 MHz improves PSRAM read time but does not change the SRAM-resident
  CPU floor (769 µs per 32 rows), so it still lacks cadence margin.

This closes the assumption that current APP-off Normal single-core LUT4
meets the projected explicit image cadence. Reducing encoder cost or
changing the cadence/staging architecture (and separately resolving
supervision costs) is required before any powered explicit refresh.
No production refresh path was changed and no optimization is claimed.
