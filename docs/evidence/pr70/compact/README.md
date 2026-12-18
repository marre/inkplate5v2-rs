# Compact expansion versus fused Gray4

On 2026-12-18, commit `77bb8cc04bdeba862f17f8c98cc8cdcea53f095e`
passed [CI](https://github.com/marre/inkplate5v2-rs/actions/runs/50264934439)
and independent Codex review. The board, toolchain, lockfile, release
flags and flash commands match the [earlier controls](../README.md).
The [compact procedure](../../../explicit-frame-engine.md#compact-phase-expansion-control)
uses 204,800 PSRAM bytes for 640 rows of one phase. Both releases use
`explicit-input-controls`. Only the 80 MHz profile adds `explicit-psram-80`.

| Evenodd HAL request | ELF SHA-256 |
| --- | --- |
| F80mS80m | `5c38cc0f5a8fa811c0875b08767a150d12f1456e294b039445fcc094c0ea2c8d` |
| F80mS40m | `58dffeb5ee12f453136c917dccb29dc467df435a30d1328842442c04ae69698b` |

Tested 80 first, then 40. Each profile ran the six commands below in
table order, once per boot. All 12 boots detected 4 MiB and verified
both generations over 2,109,440 bytes on both cores. All 252 cases
returned Ok with terminal Faulted as intended. No watchdog reset during
a command. Across boots the 720-row uniform trial took 17,344–17,345 µs.
I2S readbacks were clkm_conf 1081602, sample_rate_conf 4259905 and
fifo_conf 1652768. No physical clock measurements or panel power.

## Full 640-row phase

Dual production with DMA, 32 rows per block, in µs. The total adds
the separately measured preparation to the timed stream. It excludes
test-only validation and reference construction. No work was hidden
under uniform DMA.

| Profile | Fused | Compact preparation | Expansion + DMA | Compact total | Extra time |
| --- | ---: | ---: | ---: | ---: | ---: |
| 80 | 32439 | 41914 | 24213 | 66127 | 33688 |
| 40 | 45614 | 66805 | 30782 | 97587 | 51973 |

Keep fused conversion as the baseline. At 80 MHz, a pipeline would
have to hide at least 33,688 µs of the 41,914 µs preparation just to
break even before scheduling overhead. Even if fully hidden, the
1,095 µs maximum expansion refill exceeds 768 µs before handoff.
These are phase-zero detached results, not full refresh timings.

## Locality and refill observations

Each cell links to its full serial log and gives stream elapsed /
maximum refill / maximum handoff in µs, then the number of refills
where EOF and TX idle were already observed out of 19. See the
[CSV](timings.csv) for every size and kind. Preparation and staging
are per boot and repeated in the CSV for lookup.

| Input | 80 MHz | 40 MHz |
| --- | --- | --- |
| Full Gray4 | [32439 / 1470 / 65 · 19](80-stream-all.log) | [45614 / 2132 / 58 · 19](40-stream-all.log) |
| Full compact | [24213 / 1095 / 53 · 19](80-compact-full.log) | [30782 / 1427 / 47 · 19](40-compact-full.log) |
| PSRAM Gray4 window | [18580 / 782 / 32 · 19](80-psram-window.log) | [19519 / 796 / 29 · 19](40-psram-window.log) |
| PSRAM compact window | [17409 / 742 / 32 · 0](80-compact-psram.log) | [17868 / 752 / 27 · 0](40-compact-psram.log) |
| SRAM Gray4 window | [16859 / 754 / 15 · 1](80-sram-window.log) | [16844 / 754 / 14 · 1](40-sram-window.log) |
| SRAM compact window | [16788 / 712 / 14 · 0](80-compact-sram.log) | [16790 / 712 / 14 · 0](40-compact-sram.log) |

At 80/40 MHz the one-time SRAM copies cost 1056/1971 µs for Gray4
and 536/1001 µs for compact. Validation precedes timing. The 32-row
windows reuse the same data 20 times and do not model changing blocks.
Zero idle observations cannot prove a gapless handoff. Each block
still stops and restarts. One run per condition gives no bound on
worst-case jitter. Longer stress and WDT-3.15 mitigation remain open.
