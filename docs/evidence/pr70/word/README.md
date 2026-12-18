# Aligned fused word control results

On 2026-12-18, commit `e0b5ed0a8fe24501527b293d1622d93bccad1eb6`
passed [CI](https://github.com/marre/inkplate5v2-rs/actions/runs/50271496657)
and independent Codex review. The board, toolchain, lockfile, release
flags and flash commands match the [earlier controls](../README.md).
The [word control procedure](../../../explicit-frame-engine.md#aligned-fused-word-controls)
selects one candidate per boot for all Gray4 producer trials. Both
releases use `explicit-input-controls`; only the 80 MHz profile adds
`explicit-psram-80`.

| Evenodd HAL request | Features | ELF SHA-256 |
| --- | --- | --- |
| F80mS80m | `explicit-input-controls,explicit-psram-80` | `c8c9e805776dc96af6113c9879d1959eaa0c98afda00fc76f87ac77ca35cd212` |
| F80mS40m | `explicit-input-controls` | `3474c22ed8167bfbf36821927290aced1d7b28a71cef93051be07aa45c047f33` |

Tested 80 first, then 40. Each profile ran `BENCH STREAM ALL`,
`BENCH WORD DIRECT`, `BENCH WORD LUT`, `BENCH WORD DIRECT4` and
`BENCH WORD LUT4`, once per fresh boot. All ten boots detected
4,194,304 bytes with Evenodd at the configured profile. PRO and APP
verified both generations over 2,109,440 bytes, and all 21 stream
cases returned Ok with reference equality. Every command ended in
the intended terminal Faulted state. No watchdog reset occurred
during a command. The 720-row uniform trial took 17,343–17,344 µs.
I2S readbacks were clkm_conf 1081602, sample_rate_conf 4259905 and
fifo_conf 1652768 throughout. Validation precedes timing, so these
are warm trials. No panel power, routing, scope or analog rail test
was performed.

## CPU-only comparison

All eight variable phases, 5,760 rows, µs. Each word entry lists all
three rotated samples and includes its own table preparation. The
same-boot fused-direct medians were 379,391 µs at 80 MHz and
493,155 µs at 40 MHz; the `BENCH STREAM ALL` baselines were
379,405 / 379,388 / 379,391 and 493,169 / 493,153 / 493,155 µs.

| Profile | Kernel | Samples µs | Median µs | Change vs fused |
| --- | --- | --- | ---: | ---: |
| 80 | Fused direct | 379405 / 379388 / 379391 | 379391 | — |
| 80 | Direct | 432695 / 432689 / 432689 | 432689 | +14.0% |
| 80 | LUT | 347065 / 347058 / 347059 | 347059 | −8.5% |
| 80 | Direct4 | 335378 / 335371 / 335372 | 335372 | −11.6% |
| 80 | LUT4 | 297160 / 297154 / 297154 | 297154 | −21.7% |
| 40 | Fused direct | 493169 / 493153 / 493155 | 493155 | — |
| 40 | Direct | 547132 / 547125 / 547124 | 547125 | +10.9% |
| 40 | LUT | 462058 / 462052 / 462051 | 462052 | −6.3% |
| 40 | Direct4 | 448685 / 448678 / 448679 | 448679 | −9.0% |
| 40 | LUT4 | 410526 / 410520 / 410520 | 410520 | −16.8% |

Direct and Direct4 were slower than the existing fused kernel. The
positioned-table LUT and LUT4 variants were faster, with LUT4 best
at both profiles. The baseline column median is the middle sample
from that run; percentage changes compare medians.

## Streaming matrix

640 rows, 32 rows per block, µs. Idle after refill counts blocks
whose refill ended with EOF and TX idle already observed. See the
[CSV](timings.csv) for every 8/16/32-row case and all validation,
handoff and DMA fields.

| Profile | Command | Single CPU | Dual CPU | Dual + DMA | Max refill | Max barrier | Idle/refills | Dual + DMA MB/s |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 80 | Stream all | 44679 | 30219 | 32959 | 1506 | 16 | 19/19 | 29.83 |
| 80 | Word direct | 48826 | 32352 | 35069 | 1611 | 17 | 19/19 | 28.03 |
| 80 | Word LUT | 39279 | 27656 | 30374 | 1377 | 16 | 19/19 | 32.36 |
| 80 | Word direct4 | 38026 | 26941 | 29635 | 1342 | 16 | 19/19 | 33.17 |
| 80 | Word LUT4 | 33698 | 24514 | 27263 | 1220 | 16 | 19/19 | 36.06 |
| 40 | Stream all | 57321 | 43415 | 46157 | 2166 | 16 | 19/19 | 21.30 |
| 40 | Word direct | 61578 | 45466 | 48199 | 2267 | 16 | 19/19 | 20.40 |
| 40 | Word LUT | 52065 | 40840 | 43551 | 2035 | 16 | 19/19 | 22.57 |
| 40 | Word direct4 | 50616 | 40123 | 42816 | 2001 | 16 | 19/19 | 22.96 |
| 40 | Word LUT4 | 46343 | 37695 | 40436 | 1879 | 16 | 19/19 | 24.31 |

Equivalent throughput divides 640 × 1536 bytes by elapsed
microseconds. LUT4 reduced dual-overlap elapsed time by 17.3% at
80 MHz and 12.4% at 40 MHz versus the same-build baseline, but its
maximum refill is still 1,220 µs at 80 and 1,879 µs at 40, against
768 µs nominal per 32-row block before handoff. DMA was already idle
after all 19 refills in every case, so no sustained producer cadence
is established. Maximum stopped-to-next-start handoff stayed 54–55 µs
and maximum core barrier 16–17 µs in these 32-row dual cases.
PsramCopy and SramWrite controls were unchanged across kernels
within run repeatability.

Keep the fused direct kernel as the baseline comparison and LUT4 as
the leading measured candidate. Each condition has one boot. Longer
stress, worst-case jitter bounds, WDT-3.15 mitigation, physical timing
and any routed or powered qualification remain open.
