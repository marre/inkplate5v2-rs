# Issue #138 production promotion: typed 80 MHz default / 40 MHz explicit PSRAM profiles

Status: **production-profile implementation and panel-off device qualification
complete on the exact candidate source; draft PR #140 open; not merged.** The
separate operator-authorized powered optical qualification of the changed
CKV-low dwell (80 MHz / 60 us in-block) and issue #91 operating-profile
promotion remain pending. No panel bias, OE, GMODE, SPV or powered refresh was
requested or performed in this evidence set; terminal panel-off logic checks
ended `Faulted`. The device was restored to the verified explicit 40 MHz
rollback diagnostics ELF at the end.

Measurement source commit `7a30495a7db94a0869b0e4b3caf0edc948d75a1f` on
`feature/138-psram80-profile` (based on current main `ee503d4e…`), branch
created after preserving the full experiment on the reachable tag
`archive/issue138-compact-native16` (`fa80bf18…`). Exact toolchain, lock,
build/flash commands, readback contract, ELF sections/symbols and hashes:
[identity](logs/identity.txt) and [ELF hashes](logs/elf-sha256.txt). Raw serial
and flash logs: [logs](logs/).

## Preflight, board scope and startup contract

- Device: ESP32 revision v3.1, 40 MHz crystal, 4 MB flash, 240 MHz CPU,
  dual-core/Wi-Fi/BT features, 4,194,304 B mapped Normal PSRAM window. The
  board specification identifies WROVER-E N4R8; pinned esp-hal AutoDetect
  maps/probes the 4 MiB window, no physical PSRAM device ID is read, and
  physical PSRAM ID, voltage/temperature margins, long-duration stability
  and energy per refresh (no suitable instrumentation) are unmeasured.
- Flash layout gate: the live layout was read and backed up as a full
  4,194,304 B image (SHA-256 `0db97262…25cc6`, scratch only, not committed);
  the then-live stock table had factory at `0x10000/0x3f0000`. Every flash
  used the required reduced table `crates/config-storage/partitions-4m.csv`
  (SHA-256 `aa4f4e59…81a44`) and `--partition-table`; candidate app/partition
  sizes were 6.72–7.19% of the 4,120,576 B factory slot. All flashes used
  `--port /dev/ttyUSB0 --baud 460800 --non-interactive --skip-update-check`.
- Typed startup profiles: `PsramProfile::Normal80MHz` (default; HAL
  `PsramCacheF80mS80m`, `Normal`, `AutoDetect`) and
  `PsramProfile::Normal40MHz` (explicit rollback; HAL
  `PsramCacheF80mS40m`, `Normal`, `AutoDetect`). The application retains
  ownership of `Psram::new(p.PSRAM, profile.config())`; the BSP never
  initializes or writes shared clock/sizing registers.
  `PsramProfile::verify()` reads `SPI0`/`DPORT` and returns a private
  `VerifiedPsramProfile` token only on exact expected readback; the expected
  values are recorded in [identity](logs/identity.txt) (`F80mS80m`: date
  bits31/30 clear, clock `0x80000000`, dummy 7, read command bitlen 7/value
  `0xEB`; `F80mS40m`: date bit31 set/bit30 clear, clock `0x00001001`,
  dummy 6; Normal DPORT `pro_h/app dram_hl/split` clear in both). Raw
  readback cross-check evidence on the same HAL path from the experiment
  archive: 40 MHz `date=0x81604270 clock=0x1001 cache_sctrl=0x15c18834`;
  80 MHz `date=0x01604270 clock=0x80000000 cache_sctrl=0x15c1c834`;
  DPORT `0x28/0x20` in both. On every exact candidate boot the production
  `verify()` returned `readback compatible` for the selected profile.
- Selection occurs once before initialization via
  `Inkplate5V2::new_with_profile(resources, verified)`. The legacy inert
  `Inkplate5V2::new(resources)` retains the 40 MHz 79.625 us schedule so an
  existing 40 MHz caller does not silently acquire the 60 us cadence; no
  runtime clock/profile switching is supported. `INKPLATE_PSRAM_40MHZ=1` in
  the BSP examples is only an example build selector (no Cargo feature) to
  produce the exact rollback ELF from the same source.
- Schedules: 80 MHz default = 60 us in-block target (24 rows, 1440 us block,
  1649 us slot); 40 MHz explicit = existing 79.625 us (1911 us/2120 us).
  Both keep the 209 us nominal slot gap, 16 MHz CL, two DMA slots, waveform/
  row format, all absolute guards/deadlines, power sequencing, PGOOD/fault
  containment and watchdog ownership unchanged. A bounded launch-target
  helper is placed in IRAM beside `now_us` so post-PSRAM flash-cache misses do
  not consume the documented 10 us spin envelope.

## Exact candidate ELFs and builds

Built from committed source `7a30495` with pinned Xtensa toolchain
(`rustc +esp 1.100.0-nightly (860c29730 2026-11-16)`), host toolchain
`1.100.1`, `espflash 4.7.0`, lock SHA-256 `53f8fff2…86e66`. Separate fresh
target directories (`target/psram80-final`, `target/psram40-final`) were used
for the archived ELFs; all eight builds passed:

| Variant | 80 MHz default ELF SHA-256 | 40 MHz rollback ELF SHA-256 |
| --- | --- | --- |
| Blocking diagnostics demo | `a8305f597d5727d6b552fce8db3eba02548f59d24bbd4386ab44263b6ee55d06` | `cf219faf530133fe3e5ac7d0a4326f7bde3bb21fbadb5256c1e53416a266cdd0` |
| Blocking ordinary demo | `c86e500def2d9d61a66917a3af4cd1c85ee9a1efe0731375f9344f7d3b9f205a` | `886c7a30234d7b9523042d618077eab3acb1a2351756e3b2fb016de171d0704d` |
| Embassy diagnostics demo | `70901addd6259913de8d84a9c648a711c5a8a006be528a3840215d59dd7d91d8` | `f421cf7681bb44bca4fe18b51e210c5e2e928eff7affda7a8b97e92700c3db51` |
| Embassy async demo | `d2eac973b8b27a1805c4cb4ce6e654cbf33eac6edb811128c1056aaa5c48703d` | `b80af1bed483a65e777b9f1472eb517b10e5fb1dbbc9535f308c887579ccf7a8` |

Device-flashed app/partition sizes: blocking diagnostics 286,592 B (80) /
286,544 B (40); ordinary 277,040 B / 277,264 B; Embassy diagnostics
296,192 B / 296,080 B. IRAM/section audit: diagnostics `.rwtext` 0x536c
(21,356 B), ordinary 0x50f4, Embassy diagnostics 0x60c8; `wait_launch_target`
is in `.rwtext` at `0x40085184` (blocking diagnostics) and `fill`/word kernel
remain IRAM-resident; no linker overflow. `Cargo.lock` SHA-256 unchanged
`53f8fff2…86e66`.

## Panel-off device qualification (exact candidate ELFs)

All commands were fresh reset/cold boots; RTC WDT 30 s stage 0
`ResetSystem` was active and fed at idle command boundaries; TIMG1 watchdog
was untouched; single PRO core; Wi-Fi off; no APP core; no multi-banner
reset occurred in any archived log. No panel bias/OE/GMODE/SPV was enabled.

### Full mapped integrity and profile verification

Three cold boots per profile (`boot80-1..3.log`, `boot40-1..3.log`) all
printed:

- selected `PSRAM profile: Normal80MHz; HAL request F80mS80m` (or
  `Normal40MHz; HAL request F80mS40m`);
- `PSRAM capacity: 4194304 bytes`;
- `PSRAM profile verified: ... readback compatible; APP=false`;
- `PSRAM full-capacity probe passed: 4194304 bytes, masks 0x55/0xaa + 4
  address-sensitive rounds, APP=false`;
- `Initialize: Ok(()); state=Idle; State: Idle`.

### Counted normal/invert logic-only transport

`ARM LOGIC NORMAL` and `ARM LOGIC INVERT` were each run twice per profile on
fresh boots (`logic80-*/logic40-*-1/2.log`), plus recovery logs. Every run
returned `Logic check: Ok(ExplicitLogicReport ...)` with masks
`idle=2, begin=2, vertical=10, handover=10, rows=2, second_begin=2`, 30
blocks, terminal `state=Faulted` and checked cleanup. Exact pad counts from
`PadCountReport` were identical for all 8 normal/invert runs:
`blocks=30, rows=720, cl=241920, sph_low=230400, le=720, d0_high=17280,
d1_high=0`, matching all `expected_*` totals with `mismatches=0` (expected
values computed from the encoded row stream before the scan and checked per
block; PCNT counters owned by the diagnostics example through
`PadCounters`, disconnected after).

| Profile | `ExplicitLogicReport` | Refill distribution (`refill_samples=28`, no-fill sample excluded) |
| --- | --- | --- |
| 80 MHz default | max refill 1,023 µs; min margin 333–334 µs; max late 1 µs; max handoff 165 µs; counted diagnostic elapsed 797,362–797,385 µs | min 1,017; mean 1,020; p50 1,021; p95 1,023; p99 1,023; max 1,023 µs |
| 40 MHz rollback | max refill 1,497 µs; min margin 324–325 µs; max late 1 µs; max handoff 162–163 µs; counted diagnostic elapsed 826,907–826,914 µs | min 1,491; mean 1,493–1,494; p50 1,494; p95 1,497; p99 1,497; max 1,497 µs |

The counted diagnostic adds expected-block precomputation and PCNT reads;
its elapsed time includes that instrumentation and is **not** a production
cadence measurement. The unchanged production guards still accepted every
block; the 40 MHz rollback visibly used the slower 1911/2120 schedule
(max refill ~1.5 ms, ~827 ms diagnostic elapsed) and never observed the
80 MHz 60 us schedule. The p95/p99/max refill ranges match the earlier
experiment's conservative expectations (~1.02 ms at 80, ~1.50 ms at 40).

### Recovery boundary observed

Calling `RECOVER` after a terminal logic check (already cleaned and parked)
returned `Some(RecoveryOutcome { result: Ok(Cleanup { … verify:
Err(ConfigNotRestored(ConfigMismatch { latch:0, mask:255, pull_enable:0,
pull_select:255, direction:192 })), power: Ok(RecoveryReport { rails:
Err(UntrustedControl), logic: None, … }) }) })` and
`Digital shutdown verified: false`; the board remained `Faulted` and did not
rearm or retry. This is the first-cleanup/parked-state fail-closed boundary:
the successful logic-only check had already performed its verified cleanup
and disabled PGOOD pull-up/sleeped the PMIC, so a second recovery attempt
cannot claim digital shutdown verification. An active-fault recovery
qualification (first cleanup after an unexpected fault) requires external
safe-fixture/powered fault injection and is not claimed here; existing host
failure-injection and earlier fault-path evidence remain the coverage for
that path.

### Ordinary and Embassy integration

Exact ordinary blocking ELFs booted both profiles with profile verification,
full-capacity probe, `Initialize: Ok/Idle` (`ordinary80/40-status.log`). Exact
Embassy diagnostics ELFs booted both profiles with the same checks and
normal heartbeat (`embassy80/40-status.log`); an Embassy 80 MHz counted
normal logic run passed exact counts and `max_refill 1022 µs, min margin
328 µs, max late 15 µs, max handoff 154 µs, elapsed 793,715 µs`, refill p50
1,019 / p95 1,022 / max 1,022 µs (`embassy80-logic-normal.log`). No
Wi-Fi/multicore/Embassy powered scan claim is made. The final device state
was restored to the exact 40 MHz rollback diagnostics ELF and re-verified
(`flash40-restore.log`, `recovery40-final.log`).

## Remaining gates and coordination

- **Powered/optical qualification pending (blocker for promotion/merge).**
  The changed 80 MHz CKV-low dwell (24-row 1440/1649 µs cadence) requires
  separate operator-authorized normal/invert and representative grayscale
  optical refreshes with verified shutdown and physical review, including
  the separate #91 operating-profile qualification and analog/timing scope
  limits. This comment/work does not constitute that authorization; no
  powered test was run. No scope/logic analyzer is available; digital counts
  are not physical timing or optical evidence. Energy per refresh was not
  measured (no suitable instrumentation).
- **Issue #91:** qualified subset/status for this change is the single-core
  Wi-Fi-off Normal 80 MHz startup profile (F80mS80m) with readback-verified
  configuration, 60 us cadence schedule, panel-off full-mapped integrity and
  counted normal/invert logic evidence on the exact ELFs above; unrelated
  configuration/I2C/profile work stays open and 80 MHz remains a draft
  candidate until powered/optical gates pass.
- **Issue #130 / Inkpanel:** not modified in this production PR. Inkpanel
  keeps the legacy explicit 40 MHz path (`Inkplate5V2::new` → 79.625 us and
  HAL default F80mS40m) and verifies radio uninitialized before refresh;
  choosing the typed 80 MHz profile there is a follow-up requiring
  startup/network teardown and optical/profile qualification. No settings
  schema/Web Serial change is included; multicore/Wi-Fi combinations are not
  silently promoted.
- **Archive:** full experimental source/evidence remains reachable at tag
  `archive/issue138-compact-native16` (`fa80bf1`) and PR #139; rejected
  native16/native8 transport, benchmark features and reduced-filler
  experiment code are excluded from this clean production branch.
