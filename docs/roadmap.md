# Roadmap and open work

## Delivered

- Apache-2.0 BSP architecture, portable framebuffer/embedded-graphics,
  typed resource ownership, explicit 16-bit DMA full-grayscale refresh,
  checked power lifecycle, repeatable in-boot refreshes, recovery and
  diagnostics mode.
- Hardware bring-up on one Inkplate 5 Gen 2 (ESP32 v3.1, Normal single-core
  40 MHz PSRAM, LUT4), with staged logic-only and powered evidence.
- Consolidation to one production refresh path; experiment surfaces and
  obsolete feature flags retired (see [HISTORY.md](../HISTORY.md)).
- Post-validation review fixes and producer hardening (`a7e70e3`) revalidated
  on the exact diagnostics/ordinary ELFs: routed logic-only checks and
  three same-boot powered refreshes passed with 248 us minimum producer
  margin ([evidence](evidence/integration/README.md)).
- Issue #87 expander-owner and PGOOD IRQ-shadow implementation (host fault
  injection, target compile and normal-path device verification on exact
  `b4c27ce`): serialized owner with desired/confirmed/observed state,
  optional GPIO34 IRQ shadow arm-before-OE/disarm-before-shutdown, bounded
  IRAM sticky ISR, retained read-to-clear evidence and baseline-versus-cached
  SPV comparison. Logic-only and powered normal-path device runs passed with
  zero events; controlled pulse/fault-fixture and latency validation remain
  open ([PGOOD supervision](pgood-supervision.md),
  [evidence](evidence/pgood-irq/README.md)).
- Follow-up #87 safe fixture and A/B experiment (`8f74f1a`): P1.7/GPIO34
  panel-off fixture passed on two fresh boots (real ISR/sticky/status-before-
  input ACK, arm/disarm masking capture, restoration, logic-only transport
  abort), and same-ELF controlled POLLED vs IRQ A/B measured +139.8 ms
  (+881 I2C transactions) with unchanged row margins; no check reduction
  promoted. Simplified hybrid policy proposed for separate review
  ([PGOOD supervision](pgood-supervision.md),
  [evidence](evidence/pgood-fixture-ab/README.md)).

## Open validation (not new feature scope)

- ED052TC4 XSTL hold upper bound conflict: requires scope measurement or
  vendor clarification; see [panel-timing.md](panel-timing.md).
- Analog rail voltages, physical CL/SPH/LE/CKV/SPV pulse widths, setup/hold
  and PMIC analog behavior (no scope/logic analyzer available).
- Final consolidated-output operator visual confirmation (earlier PoC was
  informally accepted).
- Temperature range, long-term endurance, repeated boots, watchdog/reset
  under bias, Wi-Fi/interrupt coexistence and deep-sleep behavior.
- PGOOD IRQ shadow remaining gates from #65/#66/#87: asynchronous mid-DMA
  stimulus and ISR-to-transport-abort latency under DMA/cache interrupts
  (external safe fixture unavailable), PMIC fault/POR containment on a safe
  fixture, and analog/optical qualification.
- Simple IRQ scan experiment (`590b88d`, diagnostics opt-in `INIT SIMPLE`):
  host/target checks plus staged panel-off P1.7 fixture/logic-only and
  same-ELF POLLED vs SIMPLE powered A/B passed on one unit (2,514,340 →
  2,296,480 us full; 1,728,457 → 1,497,639 scan; 2,642 → 1,087 I2C; zero
  events, verified shutdown/Idle; margins healthy). Remaining: operator
  visual confirmation, async mid-DMA/analog evidence, and decision on the
  documented expander-POR/IRQ-loss gap/3-transaction frame heartbeat before
  any promotion ([PGOOD supervision](pgood-supervision.md),
  [evidence](evidence/simple-irq-scan/README.md), [testing](testing.md)).

## Explicit non-goals

No partial/async refresh, other panels/boards, heap allocator, raw power/
transport API, arbitrary waveform upload, or further encoder/transport
experiments in this merge. Any future performance work starts from the
measured consolidated baseline (`a7e70e3`) and must preserve fault handling,
timing guards and power checks.
