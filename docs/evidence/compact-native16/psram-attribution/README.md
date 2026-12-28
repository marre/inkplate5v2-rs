# Follow-up: focused PSRAM bottleneck attribution

Source `7dace114e471c096f70f54a02d86a36e2cfe897b`, ELF
`fc52f35d632127d792efebf730fa329cc76c7e4c65aefad3bceea9d91fa546c5`,
feature `compact-native16`, single-core 240 MHz, Wi-Fi off, 40 MHz Normal
PSRAM baseline. Three fresh-boot rotated-order runs (`BENCH PSRAM 0/1/2`):
[rotation 0](../logs/final/final-psram-0.log),
[rotation 1](../logs/final/final-psram-1.log),
[rotation 2](../logs/final/final-psram-2.log),
[identity](../logs/final/identity.txt).

This closes the missing attribution point from the final review: the earlier
encoder comparison established that 672 B native16 output is not a material
CPU win, but did not separate source/cache misses from LUT/store work.

**Follow-up (source `7a65419`):** a separately authorized 80 MHz Normal
diagnostic A/B repeated these controls on matched exact 40/80 ELFs. The 40 MHz
results below remain valid for this source/ELF; the 80 MHz results (changing
checksum 30.98 µs/row, copy 31.77, direct 42.20, warm/SRAM ~20.0, staged
51.75 = still a net loss, cold-after-draw retained) are in the
[80 MHz follow-up](../psram80/README.md).

## Reused evidence vs genuinely missing work

Reused, not repeated:

- #70/#72 `normal-lut4-baseline` and `pr70` established the 40 MHz Normal vs
  opt-in 80 MHz (separately labeled historical diagnostic) and the
  32-row PSRAM-window vs SRAM-window/repeat controls; 80 MHz full-changing
  LUT4 was 46.5 µs/row vs 66.3 µs/row at 40 MHz, and copying a 32-row PSRAM
  window into SRAM cost 1,936 µs (40 MHz) / 1,041 µs (80 MHz) on top of
  769 µs encoding. [normal baseline](../normal-lut4-baseline/README.md) and
  [PR70 controls](../pr70/README.md).
- #123 forward aligned u32 source loads and the current production explicit
  fill are already the baseline here; #124/#103 multicore coexistence and #91
  qualified PSRAM profiles remain separate work.

Still missing before this run: a same-build, same-source, same-phase A/B of
changing PSRAM rows vs changing internal-SRAM tile/rows vs repeated warm-cache
rows; forward aligned read-only checksum and copy controls with consumed
results; compute/LUT/store controls; retained cold-after-draw dirty-cache
results; rotated order; staging accounted in end-to-end timing; current active
explicit-DMA comparison; and per-row CCOUNT distributions. All are below.

## Implementation and controls

All controls use the same `FusedPhase`/`WordTables`/`WordKernel::Positioned4`
explicit LUT4 kernel and the same immutable chart source across all nine
phases (6,480 changing rows, 4,147,200 source bytes), unless stated. Bounded
internal-SRAM scratch is `ATTR_SCRATCH` = 3,840 B (4-row 2,560 B tile +
1,280 B store-control word array), no full SRAM framebuffer and no third DMA
slot. The cold phase-0 pass runs immediately after chart draw before any
warm-up; a full-frame read then precedes the rotated steady-state controls.
Aligned read-only checksum and copy helpers are in IRAM
(`attribution_checksum_aligned` 0x22 B, `attribution_copy_aligned` 0x26 B);
objdump shows a 160-iteration `l32i.n` loop for checksum and
`l32i.n`/`s32i` loop for copy, with consumed checksums, so loads/stores are
not optimized away. Host tests compare aligned helpers to a safe reference
and verify the store helper/tail preservation.

Rotation order: each command ran on a fresh boot after redrawing the chart;
the cold phase-0 control is always first to retain dirty-cache writeback
cost; the other nine controls are rotated 0/3/6 in order 0/1/2. All controls
validated exact output/copy/checksum equivalence (`validated=true` on every
line). One measurement overhead caveat: per-row CCOUNT calls and host-style
consumption (black-box results) are included in every timed kernel; setup
and staging are reported separately and are included in `wall_us`, and no
unrelated timing is subtracted as an exact decomposition.

## Final results (rotation 0; rotations 1/2 match within 1–42 cycles per control)

Rows 6,480 except Cold 720. `p50/p95/p99/max` are row CCOUNT; `row_us` is
the sum of row CCOUNT / 240 MHz; `wall_us` includes phase LUT setup and
staging; `setup` is cumulative `lut_setup_cycles`; `stage` is cumulative
staging cycles.

| Control | Mean cycles (µs) | p50 / p95 / p99 / max cycles | row_us | wall_us | setup / stage cycles | source throughput |
| --- | ---: | --- | ---: | ---: | ---: | ---: |
| ExplicitPsramColdPhase0 | 15,496 (64.57) | 14,838 / 23,961 / 24,441 / 26,345 | 46,489 | 47,072 | 41,590 / 0 | 9.79 MB/s (cold) |
| ExplicitPsramChanging | 14,885 (62.02) | 14,840 / 15,328 / 15,814 / 15,814 | 401,917 | 408,304 | 291,614 / 0 | 10.16 MB/s |
| ExplicitPsramWarmRepeated | 4,813 (20.05) | 4,812 / 4,812 / 4,812 / 16,312 | 129,971 | 133,317 | 224,930 / 0 | 31.12 MB/s cached | 
| ChecksumPsramChanging | 12,165 (50.69) | 12,148 / 12,148 / 13,121 / 13,121 | 328,466 | 333,062 | 0 / 0 | 12.45 MB/s |
| CopyPsramToSramChanging | 12,364 (51.52) | 12,336 / 12,336 / 13,794 / 13,794 | 333,840 | 338,459 | 0 / 0 | 12.25 MB/s |
| ExplicitSramStagedEndToEnd | 17,168 (71.53) | 17,121 / 17,121 / 19,068 / 19,554 | 463,551 | 469,519 | 293,607 / 0 | 8.83 MB/s |
| ExplicitSramTileEncodeOnly | 4,874 (20.31) | 4,797 / 5,286 / 6,259 / 6,259 | 131,624 | 474,837 | 293,580 / 80,265,767 | 8.74 MB/s incl. staging |
| ExplicitSramRepeated | 4,808 (20.03) | 4,808 / 4,808 / 4,808 / 6,271 | 129,822 | 133,386 | 223,955 / 12,815 | 31.09 MB/s cached |
| ChecksumSramRepeated | 2,113 (8.80) | 2,113 / 2,113 / 2,113 / 3,087 | 57,055 | 59,437 | 0 / 3,241 | 69.78 MB/s cached |
| StoreOnlySram | 848 (3.53) | 848 / 848 / 848 / 1,822 | 22,900 | 24,511 | 0 / 0 | n/a (1,280 B output/row) |

Rotation stability: all three rotations produced identical means (except
`ExplicitPsramChanging` 14,887/14,885/14,885 cycles and the cold pass
15,497/15,496/15,496 cycles); no order effect was detectable after the
untimed full-frame read. Cold after draw was retained and shows the dirty-cache
writeback cost: mean 64.57 vs 62.02 µs (+2.55 µs/row, +4.1%), p95 99.84 vs
63.87 µs, p99 101.84 vs 65.89 µs, wall 47,072 vs 408,304/9=45,367 µs per
720 rows. This cold cost is not hidden.

## Active explicit-DMA comparison

- Same-build CPU-only changing explicit: mean 62.02 µs/row, 9-phase wall
  408,304 µs, 10.16 MB/s source throughput.
- Same-build active explicit production cadence (from the final reduced-filler
  baseline on this ELF): 9 phases / 270 blocks, row wall 571,045 µs
  (effective 88.12 µs/row including slot gaps), max 24-row refill 1,501 µs
  (62.54 µs/row max block-fill bound), minimum margin 335 µs, max late 1 µs,
  max handoff 188 µs. The active DMA reads internal SRAM slots, not PSRAM, so
  the 1,501 µs max refill is consistent with the CPU-only 24-row mean
  (~1,489 µs) plus measurement/loop/active-bus variation; it is not an exact
  decomposition and no active per-refill percentile distribution is exposed
  by the production report. With comparable changing PSRAM rows the active
  baseline remains positive at the 1,911/1,728 µs block budgets.
- Native16 detached active-DMA control on this ELF: producer mean 14,828
  cycles (61.78 µs) vs CPU-only compact mean 14,792 cycles (61.63 µs), a
  ~0.15 µs mean difference; max active 16,248 cycles (67.7 µs) vs CPU-only
  max 15,750 (65.6 µs). This confirms active native16 DMA does not remove the
  PSRAM-bound producer; it is retained only as a contention control, not a
  transport revival.

## Bottleneck conclusion and narrow optimization assessment

- Changing PSRAM row access dominates the direct explicit producer. The
  read-only aligned checksum over the same changing PSRAM rows costs 50.69
  µs/row (12.45 MB/s); a full copy to SRAM costs 51.52 µs; the whole direct
  encode costs 62.02 µs. Reading one repeated warm row costs 20.05 µs, and a
  repeated SRAM row costs 20.03 µs, nearly identical to a cached PSRAM row.
  The SRAM read-only checksum is 8.80 µs and store-only active-row writes are
  3.53 µs. Thus the largest actionable cost is PSRAM/cache-line source fetch
  (roughly ~80% of row time by direct ratio; the controls overlap, so these
  are bounding measurements rather than an exact subtraction), while
  LUT/compute/store plus SRAM access is around ~20 µs/row.
- Staging is a net loss: copying each changing row into the bounded 4-row
  SRAM tile costs 12,364 cycles/row (51.52 µs) plus ~334,440 µs total
  staging, and the tile encode-only path is 20.31 µs/row (wall 474,837 µs
  with staging vs direct 408,304 µs, +16.3%), while per-row staged end-to-end
  is 71.53 µs/row (469,519 µs, +15.0%). A full-SRAM framebuffer/third slot is
  explicitly out of scope and would not remove the copy cost.
- No safe narrow code optimization was identified: forward aligned u32 loads
  and traversal are already in place (#123); the direct path is already
  ~4–10 µs/row faster than copied/tiled variants and still has ~17 µs/row
  headroom against the 79.625 µs baseline explicit cadence and >150 µs block
  margin at the 72 µs target. The remaining source cost would require a
  different PSRAM/cache operating profile (historical #70/#72 80 MHz opt-in
  diagnostic showed 46.5 µs/row; not re-run here because production clock is
  unchanged and a separately supported/authorized profile is required per
  #91), hardware prefetch, or a larger scratch/staging architecture outside
  this ticket. **No-op/no-go on encoder changes**; keep the reduced explicit
  filler candidate for separate physical/optical qualification.
- 80 MHz distinction: baseline here is 40 MHz Normal. Historical 80 MHz
  controls from #70/#72 are cited only as historical diagnostic context, not
  as a same-build result and not as a production change. At the time of this
  40 MHz follow-up no new 80 MHz device run had been made; the subsequent
  separately authorized matched 40/80 same-build diagnostic is in the
  [80 MHz follow-up](../psram80/README.md), and still makes no production
  profile claim (issue #91 owns qualification).

## Limits

Single-core, Wi-Fi off, 40 MHz Normal PSRAM (plus the separately archived
80 MHz diagnostic follow-up), no DMA/SRAM attribution matrix
besides the active explicit baseline and native16 detached control; no
analog/optical/power or multicore qualification; no scope/logic analyzer;
CCOUNT instrumentation overhead is included in timed values and not claimed
as an exact decomposition; control source rows are the same immutable chart
for all nine phases. The result does not reopen native16 transport or justify
a hybrid powered mode switch.
