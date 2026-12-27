# LowHigh concurrent rendering — issue #124 initial qualification evidence

Panel-off diagnostics-only increment for #124. It records the first prioritized
LowHigh qualification run on exact current-main firmware and an audit of the
block-1 Handoff failures. It does **not** qualify multicore operation, does not
replace #103/#108 gates, and makes no powered, optical, analog or scope claim.

Board: Inkplate 5 Gen 2, ESP32 v3.1, 40 MHz crystal, 4 MB flash, MAC
`d0:ef:76:05:69:98`, `/dev/ttyUSB0`.

## Exact identity and method

- Source: `main` commit `75daa76` (includes #121 opt-level 2, #107 harness and
  #123 forward word-load fill).
- Diagnostic ELF: `7fed03c6608c99bf9dc1fc0af170f1f4e0c62467e01e47ffe26cd39af2233dee`
  (`baseline-pr124.elf`), Cargo.lock
  `bc56f54c0760b07bbe9b61f0717218f45d9b97d5835d5c11982a0f0ab4e76cfe`.
  Placement audit passed (handler/state/stack/gap symbols retained).
- All runs were fresh resets with no automatic boot operation; no bias, OE,
  GMODE or SPV was requested; no panel power was applied.
- The probe's APP render workload owns its separate upper-half framebuffer,
  while the PRO framebuffer is in the lower half; shared immutable region and
  final word contents are checked by the existing memory sweep/soak code.
  RENDER progress counts completed 10-row chart draw/readback/restore chunks
  (72 per pass); `app_delta` in the soak is completed chunks.

## Supervised 60 × >=5 s RENDER LowHigh soak (first)

Command: `ARM RENDER SOAK LOWHIGH`. Log:
[logs/soak/render-lowhigh.log](logs/soak/render-lowhigh.log), summary:
[soak-summary.json](soak-summary.json). Checker accepted it:
[check-probe.json](check-probe.json).

- One boot `Initialize: Ok(()); state=Idle`; `Completed: operation_ok=true`; no
  `FAIL:` lines; 60/60 windows logged.
- Window elapsed: 5,010,416–5,351,196 us (>=5,000,000 us every window);
  cumulative elapsed 312,847,988 us; 821 PRO passes; 407,216 4 KiB chunks.
- APP render progress per window: 188–216 chunks (approximately 2.6–3
  completed 10-row render passes per 5 s window); all windows positive.
- PRO chunk max cycles: 3,211,749 (13.38 ms at 240 MHz); cumulative histogram
  (`<=100, <=250, <=500, <=1000, <=2000, >2000 us`):
  `0, 0, 5,793, 315,342, 86,079, 2`.
- Runtime observations: `APP observed HAL map episodes=50`; PRO internal 1 s
  gap `max_cycles=5,571` (~23.2 us), `over_20us=4`, `over_250us=0`; shared
  region verified during every sweep and final PRO contents verified; no reset
  or failure inside the soak. WDT was fed only after each completed,
  verified-progress window.

## Post-soak paced logic-only LowHigh trials and controls

All logs are in [logs/post-soak](logs/post-soak/); summary:
[qualification-summary.json](qualification-summary.json). Passed logs were
accepted by `docs/evidence/multicore/check_probe.py` (including pad masks
`2/2/10/10/2/2`, 30 blocks, positive margin, late <= 20 us and handoff <= 250
us). Each command was a fresh boot after the soak boot.

| Command/workload | Boots | Result | max_refill us | min_margin us | max_late us | max_handoff us |
| --- | ---: | --- | ---: | ---: | ---: | ---: |
| `ARM RENDER NORMAL LOWHIGH` | 4 | 4/4 pass | 1,620–1,624 | 248–250 | 1 | 192–194 |
| `ARM RENDER INVERT LOWHIGH` | 4 | 4/4 pass | 1,621–1,624 | 248–250 | 1 | 193–194 |
| `ARM SINGLE NORMAL` | 2 | 2/2 pass | 1,536 | 336 | 1 | 192–193 |
| `ARM IDLE NORMAL LOWHIGH` | 1 | 1/1 pass | 1,536 | 337 | 1 | 192 |
| `ARM CPU NORMAL LOWHIGH` | 1 | 1/1 pass | 1,658 | 209 | 5 | 192 |
| `ARM IRQ NORMAL LOWHIGH` | 1 | 1/1 pass | 1,537 | 334 | 1 | 192 |
| `ARM IDLE NORMAL EVENODD` | 1 | 1/1 pass | 1,578 | 292 | 1 | 195 |
| `ARM CPU NORMAL EVENODD` | 1 | 1/1 pass | 1,700 | 170 | 1 | 195 |
| `ARM IRQ NORMAL EVENODD` | 1 | 1/1 pass | 1,583 | 288 | 1 | 196 |

LowHigh RENDER now has consistent positive margin at block throughput
(1,620–1,624 us max refill against the 1,911 us budget; 248–250 us minimum
margin) in NORMAL and INVERT across 8 fresh boots after the 60-window soak.

## Negative controls and handoff audit

- RENDER Evenodd controls in [logs/controls](logs/controls/):
  `render-evenodd-{1,2,3,5,6,7,8,9,10}.log` (9 boots; one
  `render-evenodd-5.log` failed earlier at fail-closed startup `AfterWake Pull
  Readback { register: 70, expected: 128, actual: 5 }` with verified cleanup)
  and `render-invert-evenodd-1..2.log`. All 9 NORMAL scans failed at block 1
  (8 `ProducerLate`, refill 3,545–3,608 us; 1 startup readback failure) and
  the 2 INVERT scans failed at block 1 (1 `ProducerLate`, 1 `Handoff`
  `us=2,131–2,132`). The startup readback
  failure also occurred on repeated baseline boots outside this group (and on
  an unpromoted IRAM-wait experiment), so it is an observed board/I2C/wake
  transient handled fail-closed, not silently retried; it must remain part of
  the reliability record.
- STRESS controls: `stress-evenodd-1..10.log` and `stress-lowhigh-1..10.log`:
  0/10 pass each; 9/10 each `ProducerLate` at block 1 and 1/10 each `Handoff`
  (`us=2,145` and `2,140`). Restricted LowHigh RENDER success does not make
  unrestricted STRESS safe; STRESS remains a negative control.
- Handoff audit: block-1 `Handoff` errors report `us` since the first launch
  (target 2,120 us); values 2,131–2,132 exceed `SPIN_LATE_US=10` at the end of
  the bounded `before_start` slot wait (2,140–2,145 can also exceed
  `LAUNCH_LATE_US=20`), whereas `ProducerLate` is the separate 1,911 us
  producer refill guard. The wait path is therefore a pre-start launch/timing
  path issue, not fill latency. `now_us` and the HAL handler/state are already
  in `.rwtext`/internal data and are audited by the placement script; the
  slot-wait spin loop remains in flash-resident scan code. An exploratory
  IRAM-wait-helper build did not reliably eliminate the residual Handoff
  events across 20 STRESS boots per side and was not promoted; interrupt/LACT
  lock or cache/interrupt interference on the timing-critical path still needs
  minimal instrumentation and perturbation accounting. No deadline, guard,
  LACT/clock setting or spin limit was relaxed.
- No assertion is made about why the startup expander readback transient
  occurs, nor is it suppressed: the board remained faulted and cleanup was
  verified for that boot.

## Remaining work for #124

- Contention envelope with configurable APP burst size, read/write mix, duty
  cycle and access phase, including actual APP throughput and worst-case
  margin/handoff/slow-block distribution.
- Separate bounded throttled RENDER workload (coarse scan-phase/headroom
  grants, bounded chunks, fail-closed coordination), keeping unthrottled
  RENDER/STRESS controls unchanged.
- Sustained paced logic-only soak trials under active load (repeated paced
  scans rather than only the memory soak and fresh-boot checks), plus
  multi-boot distributions and margin/handoff/worst-case analysis.
- Further handoff instrumentation, IRAM/resource contention audit, and
  agreement with #122 on alignment work; SRAM tiles only if justified.
- Powered single-core and any powered multicore validation remain separate
  operator-authorized gates; #103/#108 qualification gates are unchanged and
  no multicore default is promoted.
