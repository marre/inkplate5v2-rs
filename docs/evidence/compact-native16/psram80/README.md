# Follow-up: 80 MHz Normal single-core PSRAM diagnostic A/B

Status: **controlled single-core diagnostic only; no production clock/profile
change, no powered panel operation and no optical or analog claim.** The
normally supported production default remains 40 MHz Normal PSRAM
(`PsramCacheSpeed::PsramCacheF80mS40m`). 80 MHz was selected only by the
opt-in `compact-psram80` feature on `compact_probe`.

Measurement source commit `7a654193c036130481c1e424fe5ac4c8e8af8da2`
(branch `experiment/138-compact-native16`, based on `fb564eb`), exact
identity/lock/toolchain/sections/symbols and both build commands:
[identity](logs/identity.txt). Separate exact ELFs:

| Profile | Features | ELF SHA-256 | App / partition bytes |
| --- | --- | --- | ---: |
| 40 MHz Normal (matched control) | `compact-native16` | `2abd9c091aeadfa287614898cb3d4dba70124aab195ef28317fcb3d180defbbb` | 300,640 / 4,128,768 (7.28%) |
| 80 MHz Normal (diagnostic) | `compact-native16,compact-psram80` | `1ae58209e51d71bf1b0527373f7acd42a184f8ea95d2246d3d7e79c910d4ebaf` | 300,656 / 4,128,768 (7.28%) |

The same source, chart, phases, kernels, instrumentation, 240 MHz CPU,
single-core layout (APP core not started), Wi-Fi off and opt-level 2 were used
for both builds. The only runtime configuration difference is the HAL
`PsramConfig.cache_speed` field; no raw shared-clock write, forced PSRAM size
or runtime clock switch was added. `PsramSize::AutoDetect` was retained.

## HAL inspection, profile semantics and hardware preflight

Inspected pinned `esp-hal 1.3.0` (`src/psram/esp32.rs` and `src/psram/mod.rs`)
and ESP-IDF v5.4.2 `components/esp_psram/esp32/esp_psram_impl_quad.c`
(Apache-2.0 behavior reference only). Findings:

- HAL `PsramCacheSpeed` exposes `PsramCacheF80mS40m` (default),
  `PsramCacheF40mS40m`, and `PsramCacheF80mS80m`. ESP-IDF's `PSRAM_SPEED`
  mapping identifies the first letter as flash-clock family F and the second
  as SRAM/PSRAM speed S: `F80mS40m` is flash 80 MHz / PSRAM 40 MHz and
  `F80mS80m` is flash 80 MHz / PSRAM 80 MHz. The matched 40 vs 80 comparison
  therefore holds the HAL runtime flash family constant at F80m; the 40 MHz
  boot-banner `SPI Speed` line is the pre-HAL bootloader stage in both logs.
  No separate flash-clock control is required or legal through the HAL API,
  because the only supported 80 MHz PSRAM option is `F80mS80m`.
- HAL sets the cache/flash ports with `esp_rom_spiflash_config_clk` inside
  `psram_init`; F80mS80m clears `SPI0.date` bits 31/30 and uses the 80 MHz
  dummy/drive-strength settings. HAL owns the clock path; the test does not
  write `SPI0`, `DPORT` or clock-tree registers.
- The classic-ESP32 ESP-IDF workaround requiring an extra SPI host at 80 MHz
  is for older 32 Mbit 1.8 V PSRAM. The Inkplate 5 Gen 2 board specification
  identifies WROVER-E N4R8 (4 MB flash / 8 MB PSRAM), and the repository's
  existing module analysis states that workaround does not describe the
  specified WROVER-E variants. Physical PSRAM device ID is not read: pinned
  HAL auto-detection maps/probes a 4 MiB window (its comment notes device-ID
  reads were unreliable), and the mapped 4 MiB does not prove the fitted die
  capacity. This diagnostic is intentionally limited to this board and
  **does not qualify an 80 MHz production profile**; issue #91 owns profile
  qualification.
- Preflight against the attached device: `espflash` reported ESP32 revision
  v3.1, 40 MHz crystal, 4 MB flash, 240 MHz feature, MAC
  `d0:ef:76:05:69:98`; the partition table has factory at `0x10000` length
  `0x3f0000`; both ELFs fit at 7.28%. No other command-code/hardware session
  was running and `/dev/ttyUSB0` had no other user before flashing.
- Startup/watchdog: `compact_probe` prints single core, Wi-Fi off, RTC WDT
  30 s stage 0 `ResetSystem`; TIMG1 is not used (HAL WDT-3.15 workaround
  precaution). RTC WDT is fed before and after the full-mapping probes. Full
  4,194,304-byte masks 0x55 and 0xaa passed on every cold boot and every
  performance run; no log shows a second boot banner, watchdog reset or
  other unexpected reset.

Readbacks and cold-boot integrity (3 fresh boots per profile, identical):

| Readback | 40 MHz profile | 80 MHz profile |
| --- | --- | --- |
| HAL request | `PsramCacheF80mS40m`, Normal, AutoDetect | `PsramCacheF80mS80m`, Normal, AutoDetect |
| `SPI0.date` | `0x81604270` (bit31 set) | `0x01604270` (bits31/30 clear) |
| `SPI0.clock` | `0x00001001` | `0x80000000` |
| `SPI0.cache_sctrl` | `0x15c18834` | `0x15c1c834` |
| `DPORT.pro_cache_ctrl` / `app_cache_ctrl` | `0x28` / `0x20` | `0x28` / `0x20` |
| Detected mapped capacity | 4,194,304 B | 4,194,304 B |
| Full-capacity probes 0x55, 0xaa | pass, APP=false | pass, APP=false |

Raw boot logs: [40 boots](logs/ps80-final40-boot-1.log),
[80 boots](logs/ps80-final80-boot-1.log), plus `-boot-2.log`/`-boot-3.log` in
the same directory. After the 80 MHz runs the exact 40 MHz ELF was reflashed
and verified (`Initialize: Ok(()); state=Idle`, readback above, both masks)
in [recovery log](logs/final40-recovery.log); that is the default state left
on the device. Flash logs: [40](logs/final40-flash.log),
[80](logs/final80-flash.log), [restore](logs/final40-restore-flash.log).

## Producer-only compact benchmark (`BENCH COMPACT`)

One fresh boot per profile; untimed full-frame read warm-up before the timed
9-phase changing chart (6,480 rows), values CCOUNT at 240 MHz:

| Profile | Encoder (row bytes) | Mean / p50 / p95 / p99 / max cycles | Mean µs/row | 9×720 row sum / wall µs |
| --- | --- | --- | ---: | ---: |
| 40 MHz | Explicit (1536 B) | 14,877 / 14,849 / 14,849 / 16,311 / 16,311 | 61.99 | 401,694 / 407,548 |
| 40 MHz | Native8 (336 B) | 15,106 / 15,078 / 15,078 / 16,538 / 16,538 | 62.94 | 407,875 / 413,105 |
| 40 MHz | Native16/SPH (672 B) | 14,792 / 14,773 / 14,774 / 15,261 / 15,261 | 61.63 | 399,400 / 405,691 |
| 80 MHz | Explicit (1536 B) | 10,137 / 10,109 / 10,109 / 11,573 / 11,573 | 42.24 | 273,715 / 279,568 |
| 80 MHz | Native8 (336 B) | 10,366 / 10,338 / 10,338 / 11,800 / 11,800 | 43.19 | 279,897 / 285,472 |
| 80 MHz | Native16/SPH (672 B) | 10,062 / 10,033 / 10,033 / 11,008 / 11,009 | 41.93 | 271,686 / 277,354 |

80 MHz cuts all three producer means by ~31.4–32.0% (1.46–1.47× speedup).
The ranking is unchanged: native16 is only 0.57% (40) / 0.74% (80) faster
than explicit, and native8 is 1.54% (40) / 2.26% (80) slower despite 56.25%
smaller native16 payload. Source fetch, not output stores, still dominates.
Logs: [40](logs/ps80-final40-compact.log),
[80](logs/ps80-final80-compact.log).

## Rotated PSRAM attribution controls (`BENCH PSRAM 0/1/2`)

Same controls as the prior 40 MHz attribution, three fresh-boot rotations per
profile, exact validated=true on every line. Rows 6,480 except ColdPhase0=720;
`row_us`/`wall_us` sums include setup/staging as reported; `ColdPhase0` is
retained immediately after chart draw before any warm-up. Throughput is
4,147,200 source bytes divided by timed wall (cold uses 460,800 B/720 rows).
All rotation orders were repeatable: 40 MHz rotations had identical means
except `ExplicitPsramChanging` 14,878/14,876/14,876 cycles; 80 MHz had
10,128/10,127/10,127 cycles; wall totals per command were
5,698,273/5,698,268/5,698,370 µs (40) and
4,898,798/4,898,789/4,898,898 µs (80).

| Control | 40 MHz mean cycles (µs) / p50,p95,p99,max cycles | 40 wall µs (throughput) | 80 MHz mean cycles (µs) / p50,p95,p99,max cycles | 80 wall µs (throughput) |
| --- | --- | ---: | --- | ---: |
| ExplicitPsramColdPhase0 | 15,488 (64.53) / 14,838,23,488,24,441,24,913 | 47,092 (9.79 MB/s) | 10,438 (43.49) / 10,098,14,661,14,901,15,386 | 31,887 (14.45 MB/s) |
| ExplicitPsramChanging | 14,878 (61.99) / 14,840,14,840,16,303,16,303 | 407,360 (10.18 MB/s) | 10,128 (42.20) / 10,100,10,100,11,076,11,076 | 279,142 (14.86 MB/s) |
| ExplicitPsramWarmRepeated | 4,813 (20.05) / 4,812,4,812,4,812,16,310 | 133,315 (31.11 MB/s cached) | 4,813 (20.05) / 4,812,4,812,4,812,11,572 | 133,297 (31.11 MB/s cached) |
| ChecksumPsramChanging | 12,175 (50.73) / 12,148,12,148,13,609,13,609 | 333,063 (12.45 MB/s) | 7,435 (30.98) / 7,408,7,408,8,867,8,868 | 204,844 (20.25 MB/s) |
| CopyPsramToSramChanging | 12,364 (51.52) / 12,336,12,336,13,796,13,796 | 338,714 (12.24 MB/s) | 7,624 (31.77) / 7,596,7,596,9,054,9,054 | 210,477 (19.70 MB/s) |
| ExplicitSramStagedEndToEnd | 17,168 (71.53) / 17,121,17,121,19,069,19,069 | 469,518 (8.83 MB/s) | 12,419 (51.75) / 12,381,12,382,13,355,13,842 | 341,261 (12.15 MB/s) |
| ExplicitSramTileEncodeOnly | 4,877 (20.32) / 4,797,5,286,6,256,6,744 | 475,606 incl. 334.8 ms staging | 4,877 (20.32) / 4,797,5,286,6,256,6,745 | 347,880 incl. 206.9 ms staging |
| ExplicitSramRepeated | 4,808 (20.03) / 4,808,4,808,4,808,5,781 | 133,384 (31.09 MB/s) | 4,808 (20.03) / 4,808,4,808,4,808,5,783 | 133,367 (31.09 MB/s) |
| ChecksumSramRepeated | 2,113 (8.80) / 2,113,2,113,2,113,3,088 | 59,441 (69.78 MB/s cached) | 2,113 (8.80) / 2,113,2,113,2,113,3,088 | 59,440 (69.78 MB/s cached) |
| StoreOnlySram | 848 (3.53) / 848,848,848,1,823 | 24,511 | 848 (3.53) / 848,848,848,1,823 | 24,511 |

Setup/staging detail (rotation 0): setup cycles were 40/80 289,185/293,571
for ExplicitPsramChanging, 223,450/223,941 for warm repeated, 289,179/293,589
for staged, 293,589/297,999 for tile; staging cycles were 80,362,329 (334.8
ms) at 40 and 49,645,802 (206.9 ms) at 80 for tile, 13,303/8,553 for repeated
SRAM, 3,259/3,022 for SRAM checksum.

Key results:

- 80 MHz reduces PSRAM source fetch time by ~39% (`ChecksumPsramChanging`
  50.73→30.98 µs/row; copy 51.52→31.77 µs/row), while cached/SRAM encode and
  store/compute controls are unchanged at ~20.0 µs/row, 8.80 µs checksum and
  3.53 µs stores. The unchanged ~20 µs compute/store floor is now a larger
  fraction of direct encode (42.20 µs), but PSRAM fetch still dominates the
  ~22 µs gap between warm/checksum and direct.
- Staging remains a net loss at 80: copy+encode end-to-end is 51.75 µs/row
  vs 42.20 direct (+22.6%, wall 341.3 vs 279.1 ms); tile encode-only is
  20.32 µs/row plus 206.9 ms staging (347.9 ms wall, +24.6%). Direct is still
  best.
- Cold-after-draw is retained at 80: phase-0 mean 43.49 vs steady 42.20 µs
  (+1.29 µs, +3.1%), p95 61.09 vs 42.08, p99 62.09 vs 46.15, max 64.11 vs
  46.15 µs; wall 31,887 vs 279,142/9=31,016 µs per 720 rows. Dirty-cache
  writeback is not hidden.
- Active-DMA controls at 80: explicit production baseline refill mean
  1,019 µs/24 rows = 42.46 µs/row (max 1,024/1,025 µs) vs CPU-only changing
  mean 42.20 µs (max 46.15 µs); native16 detached active-DMA producer mean
  10,078 cycles (41.99 µs) vs CPU-only compact 10,062 cycles (41.93 µs).
  Active DMA does not remove the source-bound cost.
- All 10 controls across three rotated orders were repeatable with no order
  effect; the cold phase was always first and retained in both profiles.

Logs: [40 rot0](logs/ps80-final40-psram-0.log),
[40 rot1](logs/ps80-final40-psram-1.log),
[40 rot2](logs/ps80-final40-psram-2.log),
[80 rot0](logs/ps80-final80-psram-0.log),
[80 rot1](logs/ps80-final80-psram-1.log),
[80 rot2](logs/ps80-final80-psram-2.log).

## Detached native16 transport controls (`BENCH NATIVE16`, boot `CLK 16`)

Existing 16 MHz native16 profile, two 672 B slots, checked full reset/stop/
start, no protocol changes; one fresh boot each profile. Period statistics are
row periods excluding the first pre-filled row sample; wall includes setup and
all rows. The 16 MHz native clock was kept at the existing readback
`CLKM_CONF=0x104005`, `SAMPLE_RATE_CONF=0x410041`, `FIFO_CONF=0x193820`,
`CONF1=0x189`.

| Case (rows) | 40 MHz mean period µs / p50,p95,p99 cycles / max period µs / wall µs | 80 MHz mean period µs / p50,p95,p99 cycles / max period µs / wall µs |
| --- | --- | --- |
| OverlappedPrefilled (720) | 54.62 / 12,990,13,125,13,125 / 210.45 / 39,476 | 54.62 / 12,990,13,125,13,125 / 212.01 / 39,481 |
| SequentialChanging (720) | 123.46 / 28,665,34,539,36,945 / 158.56 / 88,958 | 103.83 / 24,066,29,463,31,935 / 138.25 / 74,842 |
| OverlappedChanging (720) | 109.82 / 24,840,34,305,41,610 / 181.75 / 79,132 | 90.04 / 20,100,29,430,36,315 / 162.00 / 64,911 |
| SequentialChanging (6,480) | 123.52 / 28,806,34,440,36,945 / 165.69 / 801,790 | 103.86 / 24,066,29,463,31,935 / 146.25 / 674,468 |
| OverlappedChanging (6,480) | 109.83 / 24,840,34,305,41,610 / 279.82 / 713,244 | 90.07 / 20,100,29,430,36,315 / 262.19 / 585,201 |

80 MHz reduces the changing overlapped period by 19.76 µs/row (producer mean
14,818→10,078 cycles), but the prefilled transport floor is unchanged at
~54.62 µs/row (dominated by reset/drain/stop/latch/handoff, mean handoff
4,768 cycles = 19.9 µs) and overlapped changing remains 90.1 µs/row, above
the 70 µs viability threshold and worse than the explicit 79.625/60 µs
candidates. The former negative native16 decision is unchanged, so the
8/13.33 MHz native clock sweep was not rerun (only the 16 MHz result was
material to viability, and it did not become competitive). Native8 remains
encoder-only; no hybrid design or powered switching is revived.

Logs: [40](logs/ps80-final40-native16.log),
[80](logs/ps80-final80-native16.log).

## Explicit reduced-filler sweep (`ARM FILLER [NORMAL|INVERT] <target>`)

Protocol, waveform, two 24-row slots, 209 µs nominal slot gap, absolute
guards/deadlines, power checks, pads and cleanup are unchanged; target only
shortens in-block fill pairs consistently. Every row below is `pads_ok=true`,
terminal state `Faulted`, max launch late `0 µs`, max handoff `187–191 µs`.
Refill distribution excludes the one intentional phase-0/block-0 no-fill
sample (`refill_samples=260`), is collected over 260 real 24-row refills
across 9 phases/270 blocks, and includes measurement overhead. All cases were
run normal and inverted on two fresh boots; minimum margin varied by ≤1 µs
and total wall by ≤5 µs across repeats/modes (shown as range or representative
within those bounds). 40 MHz controls were run only at the previously tested
baseline/77/75/72 targets; 80 MHz was stepped down through 50 µs.

| Profile | Target (in-block µs) | Slot µs | 9-phase 270-block total µs | Effective µs/row incl. slot | Refill p50/p95/p99/max µs; min/mean µs | Min margin µs |
| --- | ---: | ---: | ---: | ---: | --- | ---: |
| 40 | 79.625 | 2120 | 570,680 | 88.07 | 1493/1495/1495/1504; 1490/1493 | 333 |
| 40 | 77 | 2057 | 553,663–553,671 | 85.44 | same; 1490/1493 | 270–271 |
| 40 | 75 | 2009 | 540,705–540,706 | 83.44 | same; 1490/1492 | 222 |
| 40 | 72 | 1937 | 521,269–521,270 | 80.44 | same; 1490/1492 | 151 |
| 80 | 79.625 | 2120 | 570,672 | 88.07 | 1019/1022/1022/1025; 1016/1019 | 807 |
| 80 | 77 | 2057 | 553,656–553,663 | 85.44 | 1019/1021/1021/1025; 1015/1019 | 744 |
| 80 | 75 | 2009 | 540,707 | 83.44 | 1019/1021/1021/1024; 1016/1019 | 696 |
| 80 | 72 | 1937 | 521,266–521,268 | 80.44 | 1019/1021/1021/1024; 1015/1019 | 625 |
| 80 | 68 | 1841 | 495,348–495,350 | 76.44 | 1019/1021/1021/1024; 1015/1018 | 529 |
| 80 | 65 | 1769 | 475,904–475,905 | 73.44 | 1019/1021/1021/1024; 1015/1018 | 457 |
| 80 | 62 | 1697 | 456,466–456,467 | 70.44 | 1019/1021/1021/1024; 1015/1018 | 386 |
| 80 | 60 | 1649 | 443,511–443,512 | 68.44 | 1018/1021/1021/1024; 1015/1018 | 337 |
| 80 | 58 | 1601 | 430,544–430,545 | 66.44 | 1018/1021/1021/1024; 1015/1018 | 289 |
| 80 | 55 | 1529 | 411,101–411,102 | 63.44 | 1018/1021/1021/1024; 1015/1018 | 218 |
| 80 | 52 | 1457 | 391,669–391,673 | 60.44 | 1018/1020/1021/1024; 1015/1018 | 146–147 |
| 80 | 50 | 1409 | 378,698–378,700 | 58.44 | 1018/1020/1021/1024; 1015/1018 | 97–98 |

80 MHz leaves the slot schedule and row wall unchanged, but increases the
producer refill headroom substantially: baseline max refill 1,024 µs vs 1,504
µs at 40, margin 807 vs 333 µs. Stepping down from 79.625 to 60 µs saves
127.2 ms of the measured nine-phase scan (22.3% of the 570.7 ms baseline),
with 337 µs minimum margin; 52 µs saves 179.0 ms (31.4%) with 146–147 µs
margin, comparable to the previously accepted 40 MHz 72 µs candidate's
151 µs; 50 µs saves 192.0 ms (33.6%) with only 97–98 µs margin. Stepping was
stopped at 50 µs because conservative headroom was below the ~150 µs project
criterion and close to the explicit refill floor (~1,018 µs mean / 1,024 µs
max). **Conservative recommendation:** 60 µs in-block at 80 MHz if #91
qualifies the operating profile (margin 337 µs, ~127 ms measured nine-phase
saving, derived full-refresh ~2.50 s → ~2.38 s or ~5.1% assuming unchanged
49 uniform/clean/park frames and setup/shutdown; derived, not measured).
50 µs remains measured positive evidence for a 24-row refill/guard review, not
a conservative recommendation. All 80 targets passed normal/invert and
exact repeats on fresh boots; no guard/deadline was relaxed.

Logs: all `ps80-final40-filler-*.log` and `ps80-final80-filler-*.log` in
[logs](logs/); representative
[80 60 µs normal](logs/ps80-final80-filler-60-NORMAL.log),
[80 50 µs invert](logs/ps80-final80-filler-50-INVERT.log),
[40 72 µs normal](logs/ps80-final40-filler-72-NORMAL.log).

## Decision and limits

- Relative ranking at 80 MHz is unchanged: explicit direct encode remains the
  best producer/transport path; native16 remains marginal-stop (>90 µs/row
  period vs 70 µs threshold, no-go); native8 remains encoder-only and slower;
  SRAM staging remains a net loss; active DMA does not remove source-bound
  PSRAM cost. No formerly rejected alternative becomes competitive.
- 80 MHz is stable across 3 cold-boot integrity/readback cycles plus every
  fresh performance boot (no reset/watchdog/integrity/ownership fault) and is
  a reasonable candidate for **separate #91 operating-profile qualification**
  on this specified WROVER-E board. It is not promoted or claimed production-
  supported here; physical PSRAM ID, long-duration/temperature stability,
  flash/PSRAM margin and production startup ownership remain #91 work.
- Most conservative useful shorter explicit cadence from this diagnostic:
  **60 µs in-block** (337 µs margin, 443.5 ms measured scan, ~127 ms saving
  over the same-profile baseline). 52 µs is a lower-margin measured option;
  optical equivalence remains unverified because CKV-low dwell changes.
- Missing/blockers: no scope/logic analyzer or analog/power measurements;
  no PSRAM part ID read; no separate flash-clock control is available through
  HAL beyond the shared F80m family; no powered panel/optical or multicore
  testing; full-refresh projections are derived only. The production default
  remains 40 MHz, and the device was restored to the 40 MHz ELF.
