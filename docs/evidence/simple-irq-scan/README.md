# Issue #87 simple IRQ scan policy device evidence

Date: 2026-12-20. Board: Inkplate 5 Gen 2, ESP32 revision v3.1, 40 MHz
crystal, 4 MB flash, MAC `d0:ef:76:05:69:98`, CH340 on `/dev/ttyUSB0`.
Optical-accepted tested source: `590b88d633296d8b287337cce882692623aa1e47`
(`experiment/87-simple-irq-scan`, stacked on PR #98), evidence head
`708cd34`. Final consolidated normal-API source: `3e5b475` (same branch,
retargeted to `main`; runtime API selection differs, so it was staged and
powered-verified separately below). Toolchains: rustc/cargo `+esp`
1.100.0-nightly (860c29730 2026-11-16), rustc/cargo `+stable` 1.100.1
(20ddd0171 2026-11-25), espflash 4.7.0, pinned esp-hal
`7d89defe15b838fd0171f168c84c5d684748b65a`, PAC `24c4ff8`.

## Operator visual acceptance and no-heartbeat decision

The maintainer/operator confirmed that the exact tested source `590b88d`
(evidence head `708cd34`) **looks good on the device**. This is normal-path
optical acceptance, not analog or powered-fault qualification. The maintainer
also confirmed the deliberate decision to implement **no 3-transaction
frame-boundary heartbeat and no further routine in-scan register reads**; the
documented expander-POR/mask-loss/stuck-high-IRQ and possible missed
non-PGOOD/PMIC coverage trade-off is accepted for this policy and preserved in
[PGOOD supervision](../../pgood-supervision.md). The earlier shadow/fixture/
A-B material remains diagnostic/archived evidence, not the normal shipping
default.

## Tested-ELF builds, backup and flash identity (`590b88d`)

- Exact diagnostics ELF used for fixture, logic-only and both A/B modes:
  `/tmp/inkplate-590b88d/demo-diag`, SHA-256
  `8fb2a97cfbf113c7f7bca456dcd9cdd5b6ef27087e71538f5a568397e0ecd39f`;
  app/part size 212,880 / 4,128,768 bytes (5.16%).
- Archived lock SHA-256:
  `dfc1ea574a14384e0f3f0f3e222c94f8dc1e5e4c0d1851850429794eae7ada63`.
- Pre-flash 4 MB backup: `/tmp/inkplate-590b88d/flash-before.bin`,
  SHA-256 `113fd4798e9ab5b781db285a04ee82c98a9e550a8f8a052f5aefe8d47c047b5a`.
  Original stock backup remains
  `/tmp/inkplate-b4c27ce/original-flash.bin`, SHA-256
  `926c5bd6b108dd437952912527d087fffd78ea29e35ecb997d30e0c97d40dbe3`.
- Diagnostics boot selection before initialization: `INIT SIMPLE` selected
  the experimental policy (later normal IRQ selection), `INIT POLLED` and
  `INIT IRQ` were the unchanged controls. Same ELF/board/clocks/PSRAM/chart/
  toolchain for both A/B modes; no live switching. Fresh boots were used for
  every staged check and both A/B modes.

## Staged panel-off fixture and logic-only validation (`INIT SIMPLE`)

- **P1.7/GPIO34 panel-off fixture** (fresh boot, `STATUS` Idle then
  `ARM PGOOD FIXTURE`): `Ok(PgoodFixtureReport ...)`, state Faulted,
  duration 618,111 us. Low/high status before input `[0, 0x80]`, input bit
  low/high, status after `[0, 0]`, sticky retained 1; mask-while-listening
  and post-disarm sticky 1; transport abort and event observed and cleanup
  verified true. ISR CCOUNT edge-to-observe 37,998 cycles (~158.3 us at
  240 MHz) low and 32,716 cycles (~136.3 us) high (handler-entry timestamps,
  not physical edge latency); software select-to-ACK 959/863 us; line
  arm/disarm 109/30 us. No panel bias/OE/GMODE/SPV was requested.
  Log: [fixture](590b88d-fixture.log).
- **Routed logic-only checks** (separate fresh boots, `STATUS` Idle then one
  command; both `Ok`, terminal Faulted, masks
  `idle/begin/vertical/handover/rows/second = 2/2/10/10/2/2`, 30 blocks):
  - `ARM LOGIC NORMAL`: 679,911 us, max refill 1,635 us, min margin 241 us,
    max late 1 us, max handoff 184 us.
  - `ARM LOGIC INVERT`: 679,906 us, max refill 1,636 us, min margin 241 us,
    max late 1 us, max handoff 184 us.
  Logs: [normal](590b88d-logic-normal.log),
  [invert](590b88d-logic-invert.log).

## Controlled same-ELF POLLED vs SIMPLE powered A/B

Fresh boot each mode; same-boot sequence without reset: `STATUS` Idle,
`ARM PROFILED NORMAL`, `ARM PROFILED INVERT`, `ARM PROFILED NORMAL`,
`STATUS` Idle. All six powered refreshes returned Ok, verified digital
shutdown and Idle with `valid=true`; the polling path had zero supervision
fields and every SIMPLE session reported
`SupervisionReport { mode_irq: true, simple_scan: true, arm_successes: 1,
disarms: 1, checkpoints: 9, input_checks: 0, line_checks: 48120, events: 0 }`.

### Full/scan/power timings

| Mode | Run | Serial result (us) | Profile total (us) | Power-up (us) | Scan (us) | Shutdown (us) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| POLLED | 1 | 2,514,607 | 2,514,485 | 85,924 | 1,728,609 | 699,952 |
| POLLED | 2 | 2,514,341 | 2,514,220 | 85,822 | 1,728,457 | 699,941 |
| POLLED | 3 | 2,514,340 | 2,514,219 | 85,821 | 1,728,457 | 699,941 |
| SIMPLE | 1 | 2,296,534 | 2,296,411 | 92,808 | 1,497,625 | 705,978 |
| SIMPLE | 2 | 2,296,485 | 2,296,361 | 92,744 | 1,497,642 | 705,975 |
| SIMPLE | 3 | 2,296,480 | 2,296,356 | 92,742 | 1,497,639 | 705,975 |

SIMPLE minus POLLED repeat runs 2/3: serial full refresh -217,856 / -217,860
us (-8.66%); scan -230,815 / -230,818 us (-13.35%); profile total
-217,859 / -217,863 us; power-up +6,922 / +6,921 us (+8.06%); shutdown
+6,034 us (+0.86%). The target direction of ~1.50 s scan / ~2.29 s full was
met on this unit in this run.

### Row margin and frame profile

| Metric | POLLED repeat | SIMPLE repeat | Delta |
| --- | ---: | ---: | ---: |
| Max refill (us) | 1,625 | 1,590 | -35 |
| Max late (us) | 1 | 1 | 0 |
| Min margin (us) | 251 | 253 | +2 |
| Max handoff (us) | 188 | 184 | -4 |
| Uniform rail_before (us) | 2,462 | 0 | -2,462 |
| Uniform setup (us) | 98,831 | 28,264 | -70,567 |
| Uniform SPV subset (us) | 85,222 | 12,065 | -73,157 |
| Uniform rows (us) | 851,487 | 851,449 | -38 |
| Uniform settle (us) | 11,649 | 11,552 | -97 |
| Uniform rail_after (us) | 119,851 | 196 | -119,655 |
| Image setup (us) | 42,206 | 29,345 | -12,861 |
| Image SPV subset (us) | 16,702 | 4,054 | -12,648 |
| Image rows (us) | 572,261 | 572,271 | +10 |
| Image settle (us) | 2,575 | 2,574 | -1 |
| Image rail_after (us) | 25,301 | 243 | -25,058 |

Frame ranges (us): POLLED uniform `[22049, 24950]`, image `[71091, 73358]`;
SIMPLE uniform `[18165, 18628]`, image `[66906, 68961]`. Explicit cycle
elapsed 1,728,458 us (POLLED) / 1,497,639 us (SIMPLE), both 58 frames/319
blocks. `rail_after_us` for SIMPLE is the single final-audit I2C contribution
(the final audit itself is in finish/shutdown profile accounting); there are
zero intermediate frame audits.

### Transaction counts and supervision cost

| Counter | POLLED | SIMPLE | Delta |
| --- | ---: | ---: | ---: |
| Total I2C transactions | 2,642 | 1,087 | -1,555 |
| Power-up phase | 491 | 536 | +45 |
| Arm subset / arm time | 0 / 11 us* | 27 / 4,188 us | +27 / +4,177 us |
| Frame-0 rail_before | 18 | 0 | -18 |
| Setup / SPV subset | 696 / 696 | 116 / 116 | -580 / -580 |
| Rows / settle | 0 / 0 | 0 / 0 | 0 |
| rail_after (final audit) | 1,044 | 24 | -1,020 |
| Shutdown | 393 | 411 | +18 |
| Disarm subset / disarm time | 0 / 11 us* | 15 / 2,077 us | +15 / +2,066 us |
| Checkpoints / input checks / line checks | 0 / 0 / 0 | 9 / 0 / 48,120 | — |
| Events | 0 | 0 | — |

\*Polled arm/disarm times are timer-call overhead around the empty polled
path, not bus work.

Healthy scan routine transactions are exactly 116 one-write SPV transitions
plus the single 24-transaction final audit (startup/OE and shutdown/disarm
remain in their phases). The old polled per-frame audits and six-transaction
SPV paths are gone in this opt-in mode; no check execution was removed from
the default polled path or shadow.

Logs: [POLLED A/B](590b88d-ab-polled.log),
[SIMPLE A/B](590b88d-ab-simple.log). Raw serial logs were normalized only by
removing leading CH340/reset noise before the ROM banner and normalizing line
endings to LF.

## Final consolidated normal-API ELF verification (`3e5b475`)

The final consolidated source differs from optical-accepted `590b88d`: normal
`Inkplate5V2::initialize()` now selects this policy whenever IRQ tokens are
supplied, polled when omitted, and the recorded shadow is diagnostics-only.
Exact final ELF `/tmp/inkplate-3e5b475/demo-diag`, SHA-256
`0904f22e71148d727dfd84cd695b3d9da9fb83d924dd90e32b466f949c8152cd`,
app/part 213,072 / 4,128,768 bytes; lock `dfc1ea57…`; pre-flash backup
`/tmp/inkplate-3e5b475/flash-before.bin` SHA-256
`a42561dea9c0259c1b2e153a928edd29a2cbd193ea8f9da4c45b8aa64f8eb034`.
Separately authorized fresh-boot staged checks with `INIT IRQ` (normal API):

- P1.7/GPIO34 fixture: `Ok`, Faulted, 618,059 us; status/input/ACK/sticky/
  mask/disarm/transport/cleanup verified; ISR CCOUNT 37,486/32,176 cycles
  (~156.2/134.1 us), select-to-ACK 949/883 us, arm/disarm 109/29 us.
  Log: [fixture](3e5b475-fixture.log).
- Logic normal/invert: both Ok/Faulted, masks `2/2/10/10/2/2`, 30 blocks,
  max refill 1,637 us, min margin 238/239 us, max late 1 us, max handoff
  188 us, durations 679,846 us. Logs:
  [normal](3e5b475-logic-normal.log),
  [invert](3e5b475-logic-invert.log).
- Powered A/B (fresh boot each, normal/invert/repeat; all Ok, verified
  shutdown/Idle, events 0): POLLED repeat serial 2,514,479 us / profile
  2,514,347 / scan 1,728,421, 2,642 I2C; final normal-API IRQ repeat serial
  2,297,286 / profile 2,297,152 / scan 1,498,281, 1,087 I2C
  (`simple_scan: true`, `checkpoints: 9`, `input_checks: 0`,
  `line_checks: 48,124`). Delta -217,193 us full (-8.64%), -230,140 us scan
  (-13.32%). Margins: max refill 1,591 vs 1,622 us, min margin 255 vs 254 us,
  max late 1 us, max handoff 188 us both. SIMPLE phase counts unchanged:
  power_up 536 (arm 27), setup/SPV 116/116, rail_before/rows/settle 0,
  final-audit rail_after 24, shutdown 411 (disarm 15). Logs:
  [POLLED](3e5b475-ab-polled.log), [normal IRQ](3e5b475-ab-irq.log).
- This verifies the final consolidated ELF's normal API selection and staged
  power path on the authorized unit; the operator optical acceptance remains
  tied to tested source `590b88d` (no separate visual observation was recorded
  for the `3e5b475` build). No powered fault/POR/brownout was induced.

## Scope, transitions and limits

- Confirmed on device on the tested `590b88d` ELF and final consolidated
  `3e5b475` ELF: panel-off P1.7/GPIO34 ISR/sticky/ACK/restoration fixture and
  transport-abort path, logic-only normal/invert, same-boot normal/invert/
  repeat with zero events and verified shutdown/Idle, and the measured
  full/scan/margin/I2C changes. `3e5b475` confirms the normal production API
  selects simple IRQ with supplied tokens and retains polled without them.
- Not verified on device: asynchronous mid-DMA event stimulus or physical
  edge-to-stop latency; intentional powered-panel faults, brownout or POR;
  analog rails/timing; a new visual observation for `3e5b475`;
  temperature/endurance. The P1.7 fixture stimulus is a controlled panel-off
  digital line, not an asynchronous powered fault.
- The accepted simple policy intentionally defers non-PGOOD PMIC state and
  expander POR/IRQ-mask loss to the final audit. The maintainer accepted that
  detection-coverage trade-off and explicitly declined the proposed
  3-transaction frame-boundary heartbeat/no further routine in-scan reads;
  [PGOOD supervision](../../pgood-supervision.md) preserves the consequences
  and bounds. No hardware interlock is assumed and no powered-panel fault
  injection or safety qualification is claimed.
