# Encoder close-out: LUT4 locality and compact expansion

On 2026-12-18, source commit
`1f98ce4263aeb47e1015dccb5228d736e19bb861` adds LUT4 window
locality controls and the compact timing-pair candidate. Local fmt,
Clippy and host tests passed; both target release builds linked.
The board, toolchain, lockfile and flash procedure match the
[earlier controls](../README.md). Both releases use
`explicit-input-controls`; only the 80 MHz profile adds
`explicit-psram-80`.

| Evenodd HAL request | Features | ELF SHA-256 |
| --- | --- | --- |
| F80mS80m | `explicit-input-controls,explicit-psram-80` | `f473fbddc69028117eec6f27d41eefbf58af7027b7aac55b5c22777ecb9bbeef` |
| F80mS40m | `explicit-input-controls` | `c51ee5d73037fd1f2363be59475bf98bfed01f2c4484ea36350bd7e4ee39f4be` |

Tested 80 first, then the 40 MHz control. Both profiles ran
`BENCH STREAM ALL`, `BENCH WORD LUT4`,
`BENCH WORD LUT4 PSRAM WINDOW`, `BENCH WORD LUT4 SRAM WINDOW`,
`BENCH WORD LUT4 SRAM REPEAT`, `BENCH COMPACT FULL` and
`BENCH COMPACT LUT4`, once per fresh boot. All 14 boots detected
4,194,304 bytes with Evenodd, verified both 2,109,440-byte probe
generations on both cores, passed all 21 cases and ended terminal
Faulted without a watchdog reset. The 720-row uniform trial took
17,344–17,345 µs; readbacks were clkm_conf 1081602,
sample_rate_conf 4259905 and fifo_conf 1652768 throughout. No panel
power, routing, scope or analog rail test was performed.

## LUT4 locality controls

640 rows, 32 rows per block, µs. `Stage` is the one-time copy for the
SRAM window outside timing; `Single + DMA` is `SingleOverlap`. Idle
counts refills ending with EOF and TX idle already observed. See the
[CSV](timings.csv) for every 8/16/32-row case and validation/handoff
fields. The full LUT4 CPU-only medians were 297,139 µs (80 MHz) and
410,663 µs (40 MHz) versus same-boot fused direct 379,594 and
493,358 µs.

| Profile | Input | Stage | Single CPU | Single + DMA | Dual CPU | Dual + DMA | Max refill | Max barrier | Max handoff | Idle/refills | MB/s |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 80 | Full PSRAM | 0 | 33716 | 36674 | 24618 | 27615 | 1217 | 17 | 55 | 19/19 | 35.60 |
| 80 | PSRAM window | 0 | 21592 | 24620 | 12473 | 18177 | 590 | 18 | 40 | 0/19 | 54.08 |
| 80 | SRAM window | 1041 | 18834 | 20544 | 9238 | 16661 | 487 | 16 | 16 | 0/19 | 59.00 |
| 80 | SRAM repeated | 1042 | 18830 | 20547 | 9239 | 16660 | 487 | 15 | 16 | 0/19 | 59.01 |
| 40 | Full PSRAM | 0 | 46283 | 49268 | 37822 | 40795 | 1876 | 18 | 55 | 19/19 | 24.10 |
| 40 | PSRAM window | 0 | 22970 | 26433 | 13997 | 18808 | 660 | 18 | 41 | 0/19 | 52.27 |
| 40 | SRAM window | 1942 | 18831 | 20543 | 9235 | 16659 | 487 | 16 | 16 | 0/19 | 59.01 |
| 40 | SRAM repeated | 1944 | 18832 | 20543 | 9236 | 16659 | 487 | 16 | 16 | 0/19 | 59.01 |

The full changing-PSRAM producer still exceeds the 768 µs nominal
32-row budget at both profiles and was always late. Warm PSRAM and
SRAM windows fall below the nominal budget at 80 MHz, and the SRAM
window establishes a ~16.66 ms/640-row compute ceiling (26.0 µs/row
dual + DMA, 29.4 µs/row single CPU) independent of PSRAM clock. The
two SRAM controls differ by at most 2 µs for the 32-row cases.
Repeated windows reuse one staged 32-row window 20 times; the
20,480-byte copy costs 1,041 µs at 80 MHz and 1,942 µs at 40 MHz once.
A naive fresh copy for every changing block would exceed the nominal
budget by itself, and repetitive windows do not establish changing
data or sustained cadence. The staged cost is kept separate from all
timed rows.

## Compact expansion candidate

`BENCH COMPACT LUT4` uses a 256-entry internal-DRAM table of
precomputed u32 timing pairs and four-way unrolling over the same
1,280 active bytes and fixed tail. The compact rows are prepared by
the existing timed `compact_prepare_us` path; table preparation is
included in that measurement. Both compact commands validate all 21
blocks against the independent fused reference. Phase-zero, 640 rows,
32 rows per block, µs:

| Profile | Command | Prepare | Single CPU | Single + DMA | Dual CPU | Dual + DMA | Max refill | Max barrier | Max handoff | Idle/refills | MB/s |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 80 | Compact full | 41901 | 36378 | 38786 | 22033 | 24444 | 1091 | 16 | 61 | 19/19 | 40.22 |
| 80 | Compact LUT4 | 41934 | 17651 | 20024 | 12825 | 17603 | 633 | 16 | 62 | 0/19 | 55.85 |
| 40 | Compact full | 66756 | 42697 | 45113 | 28633 | 31045 | 1421 | 16 | 63 | 19/19 | 31.67 |
| 40 | Compact LUT4 | 66789 | 24020 | 26414 | 19415 | 21830 | 962 | 16 | 62 | 19/19 | 45.03 |

Compact LUT4 is 28.0% / 29.7% faster in phase-zero expansion at
80 / 40 MHz and meets the 768 µs nominal refill at 80 MHz, but adds
no reduction in preparation. Adding the measured preparation to
expansion gives 59,537 µs (80) and 88,619 µs (40) per phase, still
well above full fused LUT4 at 27,615 / 40,795 µs (phase-zero
dual + DMA).

## Decision table

Projection scales the 640-row phase-zero numbers by 9 to eight
720-row variable phases; those are arithmetic projections, not
measured full-frame durations. Memory is incremental candidate
storage; the diagnostic probe remains 2,109,440 bytes.

| Candidate | 80 dual + DMA / phase | 80 eight-phase projected | Projected vs LUT4 raw | Extra memory | Decision |
| --- | ---: | ---: | ---: | --- | --- |
| Original fused | 33401 | 300609 | +20.9% | no positioned table | reference/control |
| LUT4 | 27615 | 248535 | baseline | 2,048 B DRAM tables | leading candidate |
| Compact scalar | 24444 + 41901 prep | 597105 | +140.2% | 1,843,200 B PSRAM full image | experiment |
| Compact LUT4 | 17603 + 41934 prep | 535833 | +115.6% | 1,843,200 B PSRAM + 1,024 B DRAM table | keep experiment |

At 80 MHz, prep is 377,406 µs of the compact LUT4 projection. To
match LUT4 raw dual + DMA stream time, 76% of that preparation must be
hidden; 63% must be hidden to match LUT4's 297,139 µs eight-phase CPU
time. Full image compact storage is 1,843,200 bytes (1.76 MiB), and
40 MHz still misses nominal refill even before preparation. Under the
stated stop criterion, prefer LUT4, keep compact as an experiment and
do not add a 1.76 MiB compact pipeline or concurrent-preparation
complexity.

ELF `size` results (`text/data/bss`): 80 MHz
`110833/1968/194624`, 40 MHz `110837/1968/194624`; the earlier
`e0b5ed0` input-control ELF was `107733/1896/194688`. `nm` shows
`WordTables` 2,048 B at `0x3ffb8200` and `CompactTables` 1,024 B at
`0x3ffb2de4` in internal DRAM, `STAGED` 20,480 B and the 8 KiB APP
stack unchanged. Host tests exhaust every Gray4 quad and phase,
every compact byte in all four unrolled lanes, tails, wire ordering,
adjacent rows and misaligned rejection; the device validates all 21
blocks per boot against the independent reference. CI and independent
review on this new source commit remain pending. No routed or powered
qualification is claimed.
