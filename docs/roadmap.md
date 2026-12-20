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
- Final consolidated-output operator visual confirmation: confirmed for the
  exact tested `590b88d` optical normal path; the final `3e5b475`
  API-consolidation ELF was staged/powered-verified separately without a new
  visual observation.
- Temperature range, long-term endurance, repeated boots, watchdog/reset
  under bias, Wi-Fi/interrupt coexistence and deep-sleep behavior.
- Remaining #87 physical gates: asynchronous mid-DMA stimulus and
  ISR-to-transport-abort latency under DMA/cache interrupts (external safe
  fixture unavailable), PMIC/POR containment fault validation on a safe
  fixture, analog rails/timing and #85 XSTL bound. Normal IRQ policy keeps
  documented accepted deferral of expander-POR/mask-loss/stuck-high and
  missed non-PGOOD faults to final audit; no heartbeat or powered-panel fault
  injection authorized ([PGOOD supervision](pgood-supervision.md)).
- Consolidated simple IRQ scan policy (normal path when optional IRQ tokens
  are supplied; validated polling retained when omitted): final consolidated
  source `3e5b475` staged/powered-verified separately from optically accepted
  `590b88d` (2,514,479 → 2,297,286 us full final-ELF serial repeat;
  1,728,421 → 1,498,281 scan; 2,642 → 1,087 I2C; max refill 1,591 us, min
  margin 255 us, max late 1 us, max handoff 188 us; zero events, verified
  shutdown/Idle). Operator visually accepted tested `590b88d`; accepted
  deferred expander-POR/IRQ-loss and non-PGOOD coverage trade-off with no
  in-scan heartbeat/further routine reads. Shadow/fixture/A-B remain
  diagnostics/archived ([PGOOD supervision](pgood-supervision.md),
  [evidence](evidence/simple-irq-scan/README.md), [testing](testing.md)).

## Explicit non-goals

No partial/async refresh, other panels/boards, heap allocator, raw power/
transport API, arbitrary waveform upload, or further encoder/transport
experiments in this merge. Any future performance work starts from the
measured consolidated baseline (`a7e70e3`) and must preserve fault handling,
timing guards and power checks.
