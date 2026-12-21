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
- Issue #89 stage 1 (in progress): migrated to esp-hal 1.3.0 /
  esp-bootloader-esp-idf 0.7.0, enabling the classic-ESP32 WDT-3.15
  cache-livelock workaround through `esp-hal/rt`; moved the demo from the
  TIMG1 watchdog to the independent 30 s RTC WDT, and explicitly selected
  `PsramVaddrMode::Normal` after the 1.3.0 default changed to `LowHigh`.
  Host/ESP32 builds and the exact-ELF symbol/layout audit pass. On exact ELF
  `2dd21be1…`, the panel-off P1.7/GPIO34 fixture, logic NORMAL/INVERT under
  IRQ, logic NORMAL under POLLED, the powered POLLED/IRQ A/B (three refreshes
  each) and ordinary normal/invert/repeat all passed, and the operator
  visually confirmed the normal/inverted output. Exact-head CI, Codex review
  and the separate multicore stage remain
  ([migration evidence](evidence/esp-hal-1.3-migration/README.md)).

## Open validation (not new feature scope)

- Issue #89 stage 1: the panel-off fixture, logic NORMAL/INVERT plus polling
  control, powered same-ELF POLLED/IRQ A/B and ordinary normal/invert/repeat
  all passed on exact esp-hal 1.3.0 ELFs `2dd21be1`/`d4d71723`, and the
  operator visually confirmed the normal/inverted output. Exact-head CI and a
  completed Codex review remain merge gates.
- Issue #89 stage 2 (separate follow-up): shared-PSRAM/APP-core startup,
  detached dual-core cache-contention stress, verification that the
  workaround is active on both cores, measured periodic ISR/livelock latency
  against the 1,911 us producer window and 255 us minimum margin, and a
  supported-resource/go-no-go decision. No default multicore promotion.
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
- Issue #88 step 3: added the runtime-independent allocation-free async display worker/client API with one transferred static framebuffer, bounded single-operation storage, explicit Busy/backpressure, operation identity, sticky fault, cancellation policy, `ScanComplete`/`Ready`/`Fault` separation and late completion service; the Embassy example supplies only a thin timer/clock adapter. Host tests cover fake-clock waits, dropped waiters, active cancel rejection, late wake, fault cleanup without a consumer, event overflow and recovery (171 library + 8 integration, 179 per feature run); scan and short startup waits remain synchronous. Blocking API and guard policy are unchanged. Review fixes added bounded FailureReport retention, latest-attempt containment evidence invalidation, WorkerRejected board return and bounded multi-waiter registries with TooManyWaiters saturation (172 library + 8 integration, 180 per feature run). Device verification on exact diagnostics/async ELFs `71f87e53…`/`c2072ef6…` passed panel-off boot/logic/fixture and powered NORMAL/INVERT/NORMAL repeat: all Ready/verified shutdown/Idle at 2,296,793/2,296,718/2,296,733 us (scan 1,493,264-1,493,274 us, max refill 1,592 us, min margin 250 us, max late 0 us, handoff 171 us, 1,071 transactions, 654 ms CPU wait available, heartbeat +7 ticks; scan still blocks ~1.52 s). Retained error formatting grew async flash ~64 KiB and shifted scan/layout (+~5.7 ms, positive 250 us margin, guards unchanged); see [async evidence](evidence/async-display/README.md). Exact-head CI and Codex review remain merge gates.
- Issue #88 step 2: extracted shared allocation-free resumable state
  machines for shutdown/containment (1/1/5/500/50 ms waits, absolute
  2500 ms discharge deadline, fresh post-wait reverification, clock
  regression/rollover fail-closed) and bias ramp (1 ms polls with absolute
  500 ms deadline). Existing blocking functions drive the same machines;
  scan engine, public API, guards and 500 ms dwell are unchanged. Host
  coverage is 164 library + 8 integration (172 per feature run) with
  blocking-vs-event equivalence across lifecycle outcomes and late/stalled
  clock tests. Device verification on exact ELFs `cdfb4c9b…`/`c5b4f55a…`
  passed panel-off boot/logic NORMAL/INVERT/P1.7 fixture and powered
  diagnostics/ordinary normal/invert/repeat with verified shutdown/Idle,
  unchanged 500 ms dwell/transaction shapes and zero events; diagnostics
  powered 2,282,036–2,289,236 us (scan 1,489,097–1,489,120, max refill
  1,588 us, min margin 254 us) and ordinary 2,282,471–2,282,538 us.
  Remaining #88 step: cancellation-safe async API and Embassy adapter
  ([evidence](evidence/resumable-lifecycle/README.md)).
- Issue #88 step 1: added the opt-in `embassy` feature/example pinned to
  esp-rtos 0.5.0 / embassy-executor 0.10.0 / embassy-time 0.5.2 on esp-hal
  1.3.0, using single-core thread-mode execution with TIMG1 timer0 as the
  scheduler alarm while preserving TIMG0 LACT, the TIMG1 WDT/HAL workaround
  boundary and the RTC WDT supervisor. On exact ELFs `e6991523…`/`b6ebb9a8…`,
  inert boot, panel-off logic NORMAL/INVERT, P1.7/GPIO34 fixture and
  powered diagnostics/ordinary normal/invert/repeat all passed; the
  independent 100 ms heartbeat measured 100,025–100,026 us idle intervals
  and a ~2.28–2.31 s refresh blocking gap, with unchanged guards/checks and
  equal-or-slightly-better powered margins than #100
  ([Embassy docs](embassy.md),
  [evidence](evidence/embassy-compat/README.md)). Remaining #88 steps:
  shared resumable power lifecycle, cancellation-safe async API/Embassy
  adapter; multicore remains #89 stage 2.
- Issue #89 stage 1 preflight follow-up (#100): the 30 s RTC watchdog was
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

No partial/async refresh, other panels/boards, heap allocator, raw power/
transport API, arbitrary waveform upload, or further encoder/transport
experiments in this merge. Any future performance work starts from the
measured consolidated baseline (`a7e70e3`) and must preserve fault handling,
timing guards and power checks.
