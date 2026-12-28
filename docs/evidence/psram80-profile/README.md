# Issue #138 production promotion: typed 80 MHz default / 40 MHz explicit PSRAM profiles

Status: **production-profile implementation, panel-off device qualification,
powered normal/invert refresh qualification and operator visual confirmation
complete on the exact candidate source; draft PR #140 pending final
CI/Codex review and merge.** Powered tests were separately authorized by the
operator, who monitored the screen; normal/invert output was reported
correct on both profiles. The changed 80 MHz CKV-low dwell (60 us in-block)
passed on-panel normal/invert refreshes with verified shutdown. No scope/LA,
analog rail or energy measurement is claimed. The device was restored to the
verified explicit 40 MHz rollback diagnostics ELF showing the normal chart
at the end.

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

### Powered normal/invert refreshes and visual confirmation

After separate operator authorization and with the operator monitoring the
screen, exact candidate ELFs were flashed and fresh-boot normal/invert
refreshes were run for both profiles (raw logs under
[logs/powered](logs/powered/)). Every run returned `Refresh: Ok(())` (or
async worker `Ready`), `Digital shutdown verified`, `Refresh complete;
board Idle and ready for another refresh`, `state=Idle`, no reset/fault and
zero supervision events (`arm_successes=1, disarms=1, checkpoints=9,
input_checks=0, events=0`). All 58-frame refresh plans, 319 blocks, 49
uniform frames and 9 image frames completed with `valid=true`. The native
chart includes eight grayscale levels, text and one-pixel patterns; the
operator visually confirmed both normal and inverted output looked correct
on the monitored panel at 40 MHz rollback and 80 MHz default (no
shifted/ghosted/banded/missing shades or text reported).

| Exact ELF / interface | 40 MHz rollback powered results | 80 MHz default powered results |
| --- | --- | --- |
| Blocking diagnostics (`ARM PROFILED NORMAL/INVERT`, two fresh boots each + rollback confirmation) | Refresh total 2,289,635–2,289,640 µs; profile total 2,289,511–2,289,516; power-up 93,043–93,050; scan 1,490,070–1,490,073; shutdown 706,395–706,396; uniform rows 850,562–850,563; image rows 571,807; max refill 1,499 µs; min margin 323–325 µs; late 1 µs; handoff 175 µs | Refresh total 2,157,064–2,157,095 µs; profile total 2,156,958–2,156,989; power-up 92,244–92,258; scan 1,358,298–1,358,323; shutdown 706,408–706,409; uniform rows 850,585–850,589; image rows 444,666; max refill 1,027 µs; min margin 333 µs; late 1 µs; handoff 174 µs |
| Ordinary blocking (`ARM REFRESH NORMAL/INVERT`) | 2,296,835–2,296,840 µs; verified shutdown/Idle | 2,164,530–2,164,541 µs; verified shutdown/Idle |
| Embassy compatibility (`ARM PROFILED NORMAL/INVERT`) | Refresh total 2,286,013–2,293,189 µs; scan 1,493,183–1,493,184; max refill 1,504 µs; margin 310 µs; late 5 µs; handoff 162 µs; events 0 | Refresh total 2,161,017–2,161,022 µs; scan 1,361,877–1,361,880; max refill 1,024 µs; margin 319 µs; late 3 µs; handoff 159 µs; events 0 |
| Embassy async worker (`ARM REFRESH NORMAL/INVERT`) | `Ready`/Idle; total 2,295,903–2,295,916 µs; scan 1,499,058–1,499,065; max refill 1,499 µs; margin 301 µs; late 1 µs; handoff 193 µs | `Ready`/Idle; total 2,163,239–2,163,242 µs; scan 1,367,029–1,367,030; max refill 1,024 µs; margin 304 µs; late 1 µs; handoff 193–194 µs |

The 80 MHz default reduces the measured image row phase by 127,141 µs
(22.2%) and total refresh by ~132.5 ms (~5.8%) versus the 40 MHz rollback on
the same source/chart; uniform rows and shutdown remain effectively
unchanged. All powered runs used the unchanged IRQ-simple policy, exact
waveform/row stream, 500 ms discharge dwell and verified shutdown; no
fault/retry occurred. The async worker adds its existing static-framebuffer
worker overhead (slightly higher scan and lower 301–304 µs margin) while
remaining positive and verified.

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

- **Powered/optical qualification completed for this board/unit.** Under
  separate operator authorization, normal/invert representative grayscale
  refreshes passed on the exact 40/80 ELFs for blocking, Embassy and async
  Embassy, and the operator visually confirmed the monitored screens. This
  is one-unit visual/functional evidence for the specified WROVER-E board,
  not scope/LA pulse-width, analog rail-voltage, voltage/temperature-margin,
  long-duration or energy-per-refresh qualification; no energy instrument was
  available. #91 production-profile work outside this qualified single-core
  Wi-Fi-off Normal subset remains open.
- **Issue #91:** qualified subset/status for this change is the single-core
  Wi-Fi-off Normal 80 MHz startup profile (F80mS80m) with readback-verified
  configuration, 60 us cadence schedule, panel-off full-mapped integrity,
  counted normal/invert logic evidence and powered normal/invert optical
  confirmation on the exact ELFs above; unrelated configuration/I2C/profile
  work stays open.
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
