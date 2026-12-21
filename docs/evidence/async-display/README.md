# Cancellation-safe async display evidence (issue #88, step 3)

Date: 2026-12-21. Source implementation commit:
`53484bc2ad2394d903aa194fc63a8d1b4d9462a4` (contains fixes for both Codex
review passes; see "Review findings"). Dependencies are unchanged from the
pinned step-1/2 lock (`Cargo.lock` sha256
`408a8ec1cabb8921ec827b291dc5fcb1e2b0082c29995a5abfbf7cb5f1ae28d7`; archived
copy in `../embassy-compat/Cargo.lock`): esp-hal 1.3.0, esp-rtos 0.5.0,
embassy-executor 0.10.0, embassy-time 0.5.2, esp-bootloader 0.7.0. No heap,
allocator or new runtime dependency enters the async API.

## What was built and why

- `RefreshMachine` owns the shared explicit refresh orchestration (logic
  start, resumable ramp, synchronous scan/final audit, resumable cleanup)
  used by both the unchanged blocking `refresh_explicit_observed` wrapper and
  the async worker; scan engine code is not duplicated.
- `CleanupPrelude` + resumable recovery machine lets blocking cleanup and the
  async worker share suppression, disarm, quiesce, ordered shutdown, 500 ms
  dwell, 50 ms guard and error/ordering semantics.
- `DisplayWorker` owns the exclusive controller and one transferred
  `Framebuffer<'static>` from accepted submission through terminal Ready or
  fault cleanup. `DisplayShared`/`DisplayClient` provide bounded
  single-operation command/completion storage, explicit Busy/backpressure
  with the frame returned, operation identity, sticky fault, a four-entry
  event ring with drop-oldest counters, cancel only while queued, and
  completion/frame retention for late or dropped waiters. No lock is held
  across I/O, timers or `.await`.
- Terminal failures and recovery cleanup reports are retained in an
  allocation-free bounded 2,048-byte UTF-8 `FailureReport`
  (`Completion::diagnostic_report()`, `is_truncated()`). Primary frame/phase,
  transport/I2C, supervision and individual cleanup details are no longer
  collapsed to a containment boolean. `Completion::summary()` returns an
  allocation-free `RefreshSummary` (phase wall times, cadence/margins,
  producer late/handoff, transaction counts) on Ready.
- Completion and event futures use bounded four-slot waiter registries with
  independent tokens/wakers (`MAX_CONCURRENT_WAITERS`), unregister on drop,
  wake all registered waiters, and return `WaitError::TooManyWaiters` when
  saturated; overlapping/dropped waiters cannot steal another waiter's wake.
- `ScanComplete` remains an event/phase only; `Ready` requires verified
  cleanup and session end; `Fault` latches sticky fault; each recovery
  attempt replaces `containment_verified` from that attempt (so stale
  evidence cannot mask newly uncertain hardware) while the fault latch
  remains; explicit `submit_recover` never rearms.
- Rejected `DisplayWorker::new` returns `WorkerRejected` carrying the
  original board and `BoardState`, preserving the exclusive I2C/transport
  owner for explicit recovery instead of dropping a faulted board.
- The worker yields the supplied `DisplayWait` only at resumable ramp and
  shutdown waits. Scan + final audit run synchronously in one poll; startup
  initialization and short logic-enable waits remain synchronous `DelayNs`.
  The Embassy example implements the timer via `embassy_time::Timer` and
  short blocking delays via `esp_hal::delay::Delay`, with `SystemClock` and
  per-phase wait metrics.

## Review findings addressed

First Codex pass on `82ef95f` raised three P1 findings, fixed in `c06d43e`:

1. Retain primary and cleanup errors in async completions: bounded
   `FailureReport` captured from full `RefreshError`/recovery `Cleanup` Debug
   evidence (2,048 bytes, UTF-8-boundary truncation flag), exposed via
   `Completion::diagnostic_report()` and printed by the example on Fault and
   recovery.
2. Invalidate stale containment evidence after failed recovery:
   `finish_recover` stores the latest attempt's boolean instead of ORing the
   previous value; regression covers verified -> failed recovery reporting
   `false` while remaining Faulted.
3. Return board ownership on rejected worker construction:
   `WorkerRejected::into_board()`/`state()` returns the original board; the
   example retains it on rejection.

Second Codex pass on `d883b4d` raised one P2 finding, fixed in `53484bc`:

4. Prevent concurrent waiters losing completion notifications: replaced
   single-waker slots with bounded tokenized waiter registries shared across
   overlapping completion/event futures, wake all registered waiters, clear
   slots on drop, and report `TooManyWaiters` at saturation. Regression test
   polls two overlapping completion waiters, drops the second, verifies the
   surviving first waiter is woken and receives the completion, then checks
   saturation.

Host coverage is now 172 library + 8 integration tests (180 per feature run),
including the new overlapping-waiter/saturation test and failure-report/
stale-containment assertions. The retained error formatting grew async flash
by ~64 KiB and shifted layout; scan/margin impact is measured below with no
guard changes.

## Build, host, target and ELF identity

Host checks pass: `cargo fmt --check`, Clippy `-D warnings` (all targets and
diagnostics-feature lib/tests), and `cargo test` = 172 library + 8
integration tests (plus 2+5+1 integration binaries; 180 per feature run).
Target builds pass: `cargo +esp check --lib --features esp32`; release demos
`demo` (demo, diagnostics), `embassy_demo` (embassy, embassy+diagnostics),
and `embassy_async_demo` (embassy, embassy+diagnostics).

Exact release ELFs built from `53484bc` (`elf-audit.txt`):

| ELF | SHA256 | text/data/bss (size) | Flash app | `.rwtext` |
| --- | --- | --- | --- | --- |
| `demo --features diagnostics` | `71f87e535b1fbfe0c1fa230e5d54719b5202994e7337f233657be84d1af30c49` | 182,659 / 2,392 / 194,472 | 223,264 B | `40080400..40082f18` |
| `embassy_async_demo --features embassy` | `c2072ef60790e84625577c9839306400b95f33644bc8acca61471889aa714cf9` | 260,359 / 6,068 / 190,784 | 298,912 B | `40080400..40083ae8` |

The ELF audit confirms esp-rtos timer tick/`__pender` (async ELF only) and
the BSP `now_us`/fill/WordKernel fill/GPIO ISR plus the HAL cache-livelock
handler and symbols remain in `.rwtext` at the same IRAM addresses (blocking
diagnostics: transport `now_us` `40082af8`, fill `40082c18`, WordKernel fill
`40082c94`, GPIO ISR `40082d34`; async: timer tick `40082c94`, pender
`40083380`, transport `now_us` `40083660`, fill `40083780`, WordKernel fill
`400837fc`, GPIO ISR `4008389c`). Single-core ProCpu, PSRAM Normal and RTC
WDT 30 s supervision are unchanged; device MAC d0:ef:76:05:69:98, ESP32
v3.1, 4 MiB.

## Staged device verification

Fresh boot/reset on `/dev/ttyUSB0`, panel-off checks first, then powered path
under the existing staged authorization. Logs are in this directory.

### Panel-off checks

1. Blocking diagnostics ELF (`71f87e53…`) fresh boots: routed logic `ARM
   LOGIC NORMAL`/`INVERT` both Ok, masks `2/2/10/10/2/2`, 30 blocks, max
   refill 1,589 us, min margin 252 us, max late 1 us, max handoff 189 us,
   elapsed 680,393/680,391 us, terminal Faulted. P1.7/GPIO34 fixture Ok,
   select-to-ACK 880/830 us, line arm/disarm 118/21 us, transport abort
   observed, cleanup verified, 618,235 us, terminal Faulted. This exercises
   the refactored shared blocking path without the Embassy runtime; margins
   match the #100 baseline and no guard changed.
2. Async ELF (`c2072ef6…`) inert panel-off boot: `Initialize: Ok; state=Idle`,
   4 MiB PSRAM Normal, both 460,800-byte probes `APP=false`, inert no-refresh
   command prompt, idle heartbeat 100,025-100,026 us / max late 32 us, `STATS`
   shows no wait requests before refresh.

### Powered async normal/invert/normal repeat (exact async ELF, one boot)

`ARM REFRESH NORMAL`, `ARM REFRESH INVERT`, `ARM REFRESH NORMAL` after fresh
boot; `STATUS` returned Idle throughout. All three returned `Ready`, verified
digital shutdown and Idle, no fault/event:

| Run | Total us | Power-up us | Scan us | Shutdown us | Cycle elapsed us | Max refill / late / margin / handoff us | Transactions |
| --- | ---: | ---: | ---: | ---: | ---: | --- | --- |
| Normal | 2,296,793 | 94,528 | 1,493,274 | 708,444 | 1,493,267 | 1,592 / 0 / 250 / 171 | 1071 (power_up 536, arm 27/4126 us, setup 116, spv 116, rows 0, settle 0, rail_after 24, disarm 15/2049 us, shutdown 395) |
| Invert | 2,296,718 | 94,461 | 1,493,264 | 708,445 | 1,493,257 | 1,592 / 0 / 250 / 171 | 1071 (arm 4125 us, disarm 2049 us, shutdown 395) |
| Normal repeat | 2,296,733 | 94,466 | 1,493,271 | 708,448 | 1,493,264 | 1,592 / 0 / 250 / 171 | 1071 (arm 4125 us, disarm 2049 us, shutdown 395) |

Wait-phase measurements (all three): `ContainmentPanelGap` count 1 /
requested 1 ms / max late 110 us; `ContainmentVcomGap` 1 / 1 ms / 45-46 us;
`RampPoll` 10 / 10 ms / 79-80 us; `RampSettle` 1 / 1 ms / 31 us;
`BiasVerify` 1 / 1 ms / 29-30 us; `DischargePoll` 18 / 90 ms / 59 us;
`DischargeSettle` 1 / 500 ms / 58 us; `SleepGuard` 1 / 50 ms / 52 us.
Total requested CPU wait = 654 ms per refresh (550 ms explicit settle+guard
= ~24% of baseline; 28.6% including poll/containment/ramp). Independent
heartbeat advanced 7 intervals per refresh (100,022-100,023 us cadence);
max lateness rose to 1,517,066 us after the first refresh (previous
pattern-draw max 1,044,005 us), matching the synchronous scan blocking
interval plus startup/final-audit offset. Scan remains synchronous while
ramp/shutdown waits make CPU time available; deadline guards remain active
and late service fails closed as covered by host tests.

### Comparison

Compared with the blocking Embassy-runtime step-2 baseline
(2,282,036-2,289,236 us, scan 1,489,097-1,489,120 us, max refill 1,588 us,
max late 1 us, min margin 254 us, handoff 181 us, I2C 1,071, shutdown
395/411) the final async ELF is +~11.6-17.1 ms total (+~5.6-5.8 ms scan),
max refill 1,592 us, max late 0 us, min margin 250 us (positive, above the
#100 248-249 us baseline), max handoff 171 us, same 1,071 transaction shape
and 395 shutdown transactions. The delta is attributed to retaining bounded
Debug failure reports (~64 KiB flash growth) plus async worker/ESP-RTOS timer
and executor layout, not to any guard, dwell, waveform or check change. The
exact blocking diagnostics ELF above remains at #100 margins (1,589 us /
252 us / 189 us). All timing guards remain positive; no regression is hidden.

## Merge and operator acceptance

PR #105 merged into main at `b0e7d27` on 2026-12-21. Final head
`1299dffdcbcef0817e2fd6f76b76014d8bcb88ef` retained the same tree as
`31efc3e`, including the tested implementation `53484bc`. Final-head
[CI](https://github.com/marre/inkplate5v2-rs/actions/runs/50847754383),
[Codex review](https://github.com/marre/inkplate5v2-rs/pull/105#issuecomment-7919423687)
and [post-merge CI](https://github.com/marre/inkplate5v2-rs/actions/runs/50849202389)
passed, with no unresolved findings. On 2026-12-21 the operator reported:
"The device still looks good." This is qualitative visual acceptance of
the current device output, not a separately hash-identified optical test.
The final blocking diagnostics ELF has panel-off evidence only; a powered
regression of that ELF remains unrecorded and is follow-up validation (#86),
not evidence of a blocking failure. All three #88 implementation stages
(#102, #104, #105) are delivered.

## Limitations and remaining gates

Single-core only; no multicore/APP-core or Wi-Fi/IRQ coexistence claim.
Scan and final audit remain synchronous (heartbeat blocked ~1.5 s); startup
initialization and short logic-enable waits remain synchronous in this step
(#90 owns scan concurrency; #86 endurance/Wi-Fi). No panel-power fault
injection or automatic powered-test authorization; no quantitative optical,
analog or under-bias claim. Worker `run` must be kept polled by a live
task/future; dropping the worker/task/executor cannot await shutdown or make
progress. Async frames require `'static` PSRAM ownership and one outstanding
operation slot; at most four concurrent completion/event waiters per registry
with explicit `TooManyWaiters` saturation; events can be dropped on ring
overflow while completions, frames and bounded diagnostic reports are
retained. Final-head CI and independent Codex review have passed as recorded
above. Any implementation change requires rebuilding and re-running staged
verification.
