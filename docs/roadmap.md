# Roadmap and open work

## Delivered

- Apache-2.0 BSP architecture, portable framebuffer/embedded-graphics,
  typed resource ownership, explicit 16-bit DMA full-grayscale refresh,
  checked power lifecycle, repeatable in-boot refreshes, recovery and
  diagnostics mode.
- Hardware bring-up on one Inkplate 5 Gen 2 (ESP32 v3.1, Normal single-core
  40 MHz PSRAM, LUT4), with staged logic-only and powered evidence. Typed
  startup profiles for Normal 80 MHz (default candidate) and explicit Normal
  40 MHz (rollback) are implemented with panel-off device evidence; 80 MHz
  powered/optical and #91 production-profile qualification remain separate
  gates before promotion.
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
- Issue #89 (completed by #100/#101): migrated to esp-hal 1.3.0 /
  esp-bootloader-esp-idf 0.7.0, enabling the classic-ESP32 WDT-3.15
  cache-livelock workaround through `esp-hal/rt`; moved the demo from the
  TIMG1 watchdog to the independent 30 s RTC WDT, and explicitly selected
  `PsramVaddrMode::Normal` after the 1.3.0 default changed to `LowHigh`.
  Host/ESP32 builds and the exact-ELF symbol/layout audit pass. On exact ELF
  `2dd21be1…`, the panel-off P1.7/GPIO34 fixture, logic NORMAL/INVERT under
  IRQ, logic NORMAL under POLLED, the powered POLLED/IRQ A/B (three refreshes
  each) and ordinary normal/invert/repeat all passed, and the operator
  visually confirmed the normal/inverted output. Exact-head CI and Codex review
  passed; multicore qualification remains #103
  ([migration evidence](evidence/esp-hal-1.3-migration/README.md)).

- Issue #88 completed in #102, #104 and #105: opt-in Embassy integration,
  one shared resumable power lifecycle, and a runtime-independent,
  allocation-free cancellation-safe worker/client API. Final implementation
  `53484bc`: 180 host tests per configuration, powered async normal/invert/
  repeat at 2,296,718–2,296,793 us, scan 1,493,264–1,493,274 us,
  max refill 1,592 us, min margin 250 us, 1,071 I2C transactions and 654 ms
  wait availability. Final-head and post-merge CI and Codex review passed;
  operator reported the device still looks good on 2026-12-21. Scan remains
  synchronous; no new measured optical, analog or multicore claim.
  See [async API](async-display.md), [Embassy](embassy.md),
  [resumable lifecycle](resumable-lifecycle.md) and
  [final evidence](evidence/async-display/README.md).

## Open validation (not new feature scope)

- Issue #91 / #138 default profile: 80 MHz Normal single-core PSRAM with
  measured 60 us image cadence passed panel-off full-mapped integrity and
  normal/invert counted logic transport on 40/80 exact ELFs; separate
  operator-authorized powered normal/invert and representative grayscale
  optical qualification of the changed CKV-low dwell is still required
  before promoting 80 MHz. Inkpanel (#130) currently retains the 40 MHz
  legacy/qualified path and needs an explicit profile selection after
  network teardown qualification.
- Issue #103: shared-PSRAM/APP-core startup, detached dual-core
  cache-contention stress, actual workaround activation, coexistence of the
  TIMG1 timer0 runtime alarm and HAL WDT, periodic ISR/livelock latency
  against the 1,911 us producer window and 250 us final async margin, and a
  supported-resource/go-no-go decision. No default multicore promotion.
- Issue #90: background execution during the synchronous ~1.5 s scan;
  reuse the #88 worker API. Issue #86: powered regression of the final
  refactored blocking path (only panel-off evidence recorded for that ELF),
  endurance and realistic application/Wi-Fi coexistence.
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
- Issue #89 watchdog follow-up (#101): the 30 s RTC watchdog was
  verified panel-off on exact probe ELF `cf00d2a6…` (35 s fed without reset;
  `rst:0x10 (RTCWDT_RTC_RESET)` 30.066 s after feeding stopped; normal reboot;
  no board resource touched). Under-bias reset remains unverified and not
  authorized ([RTC watchdog evidence](evidence/rwdt-expiration/README.md)).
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

No partial refresh, other panels/boards, mandatory heap allocator, raw
power/transport API, arbitrary waveform upload or default multicore mode.
Async full refresh is delivered; background scan concurrency is #90. Future
performance work starts from current main and the latest measured baseline
and must preserve fault handling, timing guards and power checks.
