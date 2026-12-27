# Opt-in persistent configuration storage and partition probe device evidence

Date: 2026-12-26 UTC. Board: Inkplate 5 Gen 2, ESP32 revision v3.1, 40 MHz
crystal, 4 MB flash, MAC `d0:ef:76:05:69:98`, CH340 on `/dev/ttyUSB0`.
Toolchains: rustc/cargo `+esp` 1.100.0-nightly (860c29730 2026-11-16),
rustc/cargo `+stable` 1.100.1, espflash 4.7.0, protoc 37.1 (local user
cache). PR branch `feat/120-persistent-config`, head
`77b77a5484880910eb88782406169dec58f3f972` plus working-tree changes;
per-file source hashes are in [source-files.sha256](source-files.sha256).

## Offline checks before flashing

- Root BSP host fmt/Clippy/tests under the new `opt-level = 2` profiles passed
  (172 default and 173 defmt library tests plus demo-pattern, framebuffer,
  HIL protocol and waveform integration tests; diagnostics/defmt feature
  runs included).
- Standalone app fmt and Clippy passed; 5 library tests and 8 guarded NOR
  fault-injection integration tests passed; 8 schema-revision guard Python
  tests passed.
- Exact target CI matrix passed locally: library check, ordinary/diagnostics
  demo, HIL diagnostics build, Embassy demo variants, defmt checks/links, and
  both `device` binaries with `--locked`.
- Candidate table validated with espflash 4.7.0 via CSV-to-binary-to-CSV
  round-trip: a 3072-byte table with `ink_cfg` at `0x3fe000` size `0x2000`.

## Build identities and backup

- `partition-probe.elf`: SHA-256
  `8e8bed936eca372cad15f1e2be2aa34ae838493a68ff6be1883cf9440bdff1a7`;
  app image 92,832 bytes (2.25% of the candidate 4,120,576-byte factory
  partition).
- `config-demo.elf`: SHA-256
  `15a29d26217197c3d0dbf2dcd65bed9d99233f7069e1d2397368f1cdeff4bd3f`;
  app image 118,640 bytes (2.88%).
- Root diagnostics demo built with `opt-level = 2`: SHA-256
  `ce5a4a70a66996652a0c5b3c5c7f2a2cef2c3edfcef7538a39d48603dcca5d0b`;
  app image 270,608 bytes (6.57%). App lock SHA-256
  `05a523fc04233620aabb3229f94594e2e78db1d255bf49cac3bedb65863a93e3`.
- Full 4 MiB pre-session backup:
  `/tmp/inkplate-pr107/flash-before.bin`, SHA-256
  `385ed84c092800d2a5d6c77f30ae3c979c24cc6c017bb9304798f9f818a8f934`.
  Original stock backup remains
  `/tmp/inkplate-b4c27ce/original-flash.bin`, SHA-256
  `926c5bd6b108dd437952912527d087fffd78ea29e35ecb997d30e0c97d40dbe3`.
- No erase-all was used. Candidate table installation and all subsequent
  flashes used `--partition-table apps/config-storage/partitions-4m.csv`.

## Partition probe and layout migration

1. Flashed `partition-probe` with the default stock table and booted it:
   `CONFIG PROBE REFUSED: layout rejected`
   ([probe-stock.log](probe-stock.log)). No writes were performed.
2. Flashed the same ELF with the candidate table; boot reported the expected
   table entries and printed
   `CONFIG PROBE OK capacity=4194304 offset=0x3fe000 size=8192 (no journal access)`
   ([probe-candidate.log](probe-candidate.log)).

## Panel-off storage tests (`config-demo`)

All runs used a fresh serial reset/boot; commands were explicit `ARM` lines
and no operation was retried. Dummy `test-*` values were used and no password
or full setting value was printed. Raw captures are normalized only for
leading CH340/reset noise and LF line endings.

- Blank save/readback
  ([config-blank-save.log](config-blank-save.log)): `STATUS present=false`
  (545 us), `CHECK 7 EMPTY` (270 us), `SAVE 7 OK` (3,229 us),
  `CHECK 7 OK` (480 us).
- Reboot persistence
  ([config-reboot-persist.log](config-reboot-persist.log)): after a fresh
  boot, `STATUS present=true` (1,155 us), `CHECK 7 OK` (472 us) and
  `CHECK 8 MISMATCH` (366 us).
- Repeated saves and compaction
  ([config-repeated-saves.log](config-repeated-saves.log)): 110 saves
  (generations 10-119) all succeeded. Erase-inclusive compaction saves were
  generation 60 (305,739 us) and generation 109 (279,429 us); maximum save
  duration was 305,739 us against the 30 s RTC watchdog. `CHECK 119 OK`
  (1,403 us), and a fresh boot re-read generation 119 (`CHECK 119 OK`,
  2,126 us; `CHECK 7 MISMATCH`; `STATUS present=true`)
  ([config-reboot-119.log](config-reboot-119.log)).
- Firmware replacement preserving settings: reflashing the probe and then
  `config-demo` under the candidate table left generation 119 intact
  (`CHECK 119 OK`, 2,126 us; [config-after-reflash.log](config-after-reflash.log)).
  Later flashing the opt-level 2 diagnostics demo and then restoring
  `config-demo` preserved generation 242
  ([config-after-demo-reflash.log](config-after-demo-reflash.log)).
- Explicit reset ([config-reset.log](config-reset.log)): `RESET OK`
  (110,310 us), `STATUS present=false` (525 us). After reboot,
  `CHECK 119 EMPTY` (549 us)
  ([config-after-reset-reboot.log](config-after-reset-reboot.log)). Raw read
  of `0x3fe000..0x400000` via espflash reported all 8,192 bytes `0xff`,
  SHA-256 `7d2c7ac4888bfd75cd5f56e8d61f69595121183afc81556c876732fd3782c62f`
  ([read-ink-cfg.log](read-ink-cfg.log), [ink-cfg-after-reset.sha256](ink-cfg-after-reset.sha256)).
- Interrupted-save recovery: after saving generations 200-241
  ([config-prep-241.log](config-prep-241.log)), a serial reset was injected
  50 ms after `ARM SAVE 242` was sent, at the next compaction erase. The
  capture has no `CONFIG SAVE OK` before reset
  ([config-interrupted-save242.log](config-interrupted-save242.log)). After
  reboot, `CHECK 241 OK` (5,281 us) and `CHECK 242 MISMATCH` (4,444 us): the
  previous complete snapshot was retained without corruption
  ([config-recover-save242.log](config-recover-save242.log)). A subsequent
  `SAVE 242` succeeded (327,315 us; `CHECK 242 OK`, 617 us; `STATUS true`, 541 us)
  ([config-after-recovery-save.log](config-after-recovery-save.log)).

## BSP opt-level 2 timing requalification (panel-off logic and powered optical)

The exact diagnostics demo ELF above ran routed logic-only NORMAL and
INVERT on fresh boots selecting `INIT IRQ`
([opt2-logic-normal.log](opt2-logic-normal.log),
[opt2-logic-invert.log](opt2-logic-invert.log)): both returned
`Logic check: Ok`, masks `2/2/10/10/2/2`, 30 blocks, `max_refill_us: 1592`,
`min_margin_us: 247`, `max_late_us: 1`, `max_handoff_us: 186`, duration
679,984 / 679,977 us, terminal `state=Faulted`, no bias/OE/SPV request.
Historical opt-level `s` source `3e5b475` recorded max refill 1,637 us and
minimum margin 238/239 us for the same logic-only checks.

After explicit panel-power authorization, the same ELF was flashed under the
candidate table and a fresh boot selected `INIT IRQ`. Three powered
`ARM PROFILED` operations ran on that one boot without reset (the invert and
repeat captures contain no boot banner; `STATUS` was Idle before each). All
three returned `Refresh: Ok`, `Digital shutdown verified`, Idle state, valid
profile, 58 frames / 319 blocks, `events: 0`, `max_late_us: 1` and
`max_handoff_us: 185`:

| Operation | total us | scan us | max_refill_us | min_margin_us | transactions |
| --- | ---: | ---: | ---: | ---: | ---: |
| NORMAL | 2,292,416 | 1,491,556 | 1,591 | 247 | 1,087 |
| INVERT | 2,292,617 | 1,491,567 | 1,592 | 246 | 1,087 |
| NORMAL repeat | 2,289,171 | 1,491,553 | 1,592 | 246 | 1,070 |

Historical opt-level `s` source `3e5b475` powered normal-IRQ timing was
2,297,286 us total, 1,498,281 us scan, max refill 1,591 us, minimum margin
255 us, late 1 us, handoff 188 us. The opt-level 2 ELF is slightly faster in
this run but has an 8-9 us lower positive producer margin; all existing
timing guards remain unchanged. The operator visually confirmed that the
NORMAL and INVERT charts look correct on this exact ELF (operator visual
acceptance only, not an optical or analog measurement); the repeat returned
the non-inverted pattern and Idle. Logs:
[normal](opt2-powered-normal.log),
[invert](opt2-powered-invert.log),
[repeat](opt2-powered-normal-repeat.log).

## Remaining limits

- Powered optical evidence is operator visual acceptance on one recorded unit
  for normal/invert/repeat; it is not an optical/analog measurement or fault
  injection.
- Deep-sleep/wake, Wi-Fi/fetch/display integration and a provisioning wire
  format are not implemented by this standalone storage example.
- Interrupted-save device coverage used a serial reset during an in-progress
  compaction save, not physical supply-rail removal. Host fault injection
  covers partial write/erase failures before and during operations and
  interrupted reset retries.
- It is one recorded 4 MiB unit; no analog/oscilloscope measurement, flash
  endurance, physical power-loss injection or concurrent radio/display flash
  phase qualification is claimed. The candidate table is 4 MiB only.
