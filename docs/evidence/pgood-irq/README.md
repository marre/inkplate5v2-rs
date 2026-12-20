# Issue #87 PGOOD IRQ-shadow device verification

Date: 2026-12-20. Board: Inkplate 5 Gen 2, ESP32 revision v3.1, 40 MHz
crystal, 4 MB flash, MAC `d0:ef:76:05:69:98`, CH340 on `/dev/ttyUSB0`.
Exact source: `b4c27ce` (`feature/87-pcal6416a-owner-pgood-irq`).
Toolchains: rustc `+esp` 1.100.0-nightly (860c29730 2026-11-16), cargo
`+esp` 1.100.0-nightly, rustc `+stable` 1.100.1, espflash 4.7.0, pinned
esp-hal `7d89defe15b838fd0171f168c84c5d684748b65a`, PAC `24c4ff8`.

## Builds and flash backup

- Diagnostics ELF: `/tmp/inkplate-b4c27ce/demo-diag`, SHA-256
  `821dbfc9a45db4c322368176d2357232effdee8b46600a2f50ec068bdf934543`,
  app/part 188,944 / 4,128,768 bytes (4.58%).
- Ordinary demo ELF: `/tmp/inkplate-b4c27ce/demo`, SHA-256
  `d64ee24c526f5d70584d7cd2977db0a4f6bd5af144e240116a6730a4da64cfda`,
  app/part 170,928 / 4,128,768 bytes (4.14%).
- Archived lock: `/tmp/inkplate-b4c27ce/Cargo.lock`, SHA-256
  `dfc1ea574a14384e0f3f0f3e222c94f8dc1e5e4c0d1851850429794eae7ada63`.
- Pre-test 4 MB flash backup: `/tmp/inkplate-b4c27ce/original-flash.bin`,
  SHA-256 `926c5bd6b108dd437952912527d087fffd78ea29e35ecb997d30e0c97d40dbe3`
  (kept outside the repository; spans address 0x0–0x3fffff).

## Fresh-boot logic-only checks

Each logic command ran on a separate fresh boot. Boot reported
`Initialize: Ok(()); state=Idle`, 4 MiB PSRAM Normal 40 MHz single-core,
and both 460,800-byte PSRAM probe masks with `APP=false`. `STATUS` was Idle
before each command.

| Command | Result | Masks `idle/begin/vertical/handover/rows/second` | Blocks | Max refill | Min margin | Max late | Max handoff | Duration |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `ARM LOGIC NORMAL` | Ok, Faulted | `2/2/10/10/2/2` | 30 | 1598 us | 252 us | 1 us | 186 us | 679,786 us |
| `ARM LOGIC INVERT` | Ok, Faulted | `2/2/10/10/2/2` | 30 | 1599 us | 253 us | 1 us | 187 us | 679,787 us |

Logs: [normal](b4c27ce-logic-normal.log),
[invert](b4c27ce-logic-invert.log).

## Powered diagnostics sequence

One fresh boot, no reset between commands, `STATUS` Idle before and after
each command. All three refreshes returned Ok, verified digital shutdown and
Idle with the IRQ shadow selected (`mode_irq: true`), `arm_successes: 1`,
`disarms: 1`, `checkpoints: 125`, `input_checks: 232`,
`line_checks: 48,354`, `events: 0` in every session.

| Command | Serial result | Profile total / power_up / scan / shutdown (us) | Cycle metrics |
| --- | --- | --- | --- |
| `ARM PROFILED NORMAL` | Ok 2,635,576 us, Idle, verified shutdown | 2,635,467 / 92,541 / 1,840,448 / 702,478 | 58 frames, 319 blocks, elapsed 1,840,444 us, max refill 1587 us, max late 1 us, min margin 253 us, max handoff 193 us, uniform 23,958–27,899 us, image 73,163–75,271 us |
| `ARM PROFILED INVERT` | Ok 2,635,561 us, Idle, verified shutdown | 2,635,452 / 92,486 / 1,840,485 / 702,481 | 58/319, elapsed 1,840,481 us, max refill 1587 us, max late 1 us, min margin 253 us, max handoff 192 us, uniform 23,960–27,904 us, image 73,162–75,265 us |
| `ARM PROFILED NORMAL` (repeat) | Ok 2,635,560 us, Idle, verified shutdown | 2,635,452 / 92,487 / 1,840,484 / 702,481 | 58/319, elapsed 1,840,480 us, max refill 1587 us, max late 1 us, min margin 253 us, max handoff 192 us, uniform 23,960–27,903 us, image 73,162–75,265 us |

Normal profile groups (us): uniform rail_before 3332/3341/3342, setup
151,913/152,010/152,008 (SPV subset 136,264/136,281/136,280), rows
850,244/850,229/850,229, settle 11,465/11,438/11,438, rail_after
161,588/161,558/161,558; image rail_before 0, setup
52,110/52,102/52,102 (SPV 26,927/26,921/26,921), rows
572,520/572,513/572,513, settle 2,558/2,561/2,561, rail_after 33,598.
`valid=true` on all three diagnostics clocks.

Log: [diagnostics powered](b4c27ce-diagnostics-powered.log).

## Ordinary demo sequence

Fresh boot, no reset between commands, `STATUS` Idle before/after:

- `ARM REFRESH NORMAL`: `Refresh: Ok(()); 2,640,882 us; state=Idle`,
  verified digital shutdown.
- `ARM REFRESH INVERT`: `Refresh: Ok(()); 2,640,870 us; state=Idle`,
  verified digital shutdown.

Log: [ordinary demo](b4c27ce-demo-ordinary.log). The archived log is
normalized: leading CH340 reset noise before the ROM banner was removed and
serial CR/CRLF line endings were normalized to LF.

## Measured overhead versus prior validated baseline

Prior validated exact baseline `a7e70e3` on the same board (see
[integration evidence](../integration/README.md)) had no IRQ shadow:

| Path | `a7e70e3` | `b4c27ce` | Delta |
| --- | ---: | ---: | ---: |
| Diagnostics full refresh | 2,513,064 us | 2,635,576 us | +122,512 us (+4.87%) |
| Diagnostics scan | 1,727,816 us | 1,840,448 us | +112,632 us (+6.52%) |
| Diagnostics power-up | 85,462 us | 92,541 us | +7,079 us (+8.28%) |
| Diagnostics shutdown | 699,698 us | 702,478 us | +2,780 us (+0.40%) |
| Ordinary full refresh | 2,509,276 us | 2,640,882 us | +131,606 us (+5.25%) |

These are separate builds/runs, so the delta includes the small source
changes alongside the IRQ shadow; it is an observed end-to-end overhead,
not a pure A/B measurement. Repeatability within `b4c27ce` is 16 us across
three diagnostics refreshes and 12 us across two ordinary refreshes. No
checks were removed, so the full frame audits, monitored SPV paths, 500 ms
dwell and existing deadlines remain in this timing.

## Scope and limitations

- Confirmed on device: inert boot preflight/standby, both fresh-boot
  logic-only checks, ordinary and diagnostics powered sequences, same-boot
  repeatability, verified digital shutdown, IRQ-shadow selection and
  arm/disarm configuration restore with no reported events, and the new
  diagnostics `SupervisionReport`/CCOUNT instrumentation path.
- The IRQ-shadow arm path observed GPIO34 high and status clear and
  restored P0.7 latch/mask/pull state on every refresh; this is not proof
  of a falling-edge capture or interrupt delivery.
- Not verified on device: controlled INT/PGOOD pulse capture, ISR-to-flag
  or flag-to-stop latency, status/input ACK race, POR during armed session,
  fault containment under an injected fault, analog rail behavior, physical
  timing, or optical qualification. No safe fixture or external expander
  input control was available in this run, and no powered-panel fault was
  induced. No hardware interlock is claimed.
