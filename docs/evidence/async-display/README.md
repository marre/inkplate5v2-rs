# Cancellation-safe async display evidence (issue #88, step 3)

Date: 2026-12-21. Source implementation commit:
`c06d43ea1588703dcde4e1866233a576442955a3` (fixes from the first Codex
review are included; see "Review findings" below). Dependencies are unchanged
from the pinned step-1/2 lock (`Cargo.lock` sha256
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
- `ScanComplete` remains an event/phase only; `Ready` requires verified
  cleanup and session end; `Fault` latches sticky fault; each recovery
  attempt replaces `containment_verified` from that attempt (so stale
  evidence cannot mask a newly unverified hardware state) while the fault
  latch remains; explicit `submit_recover` never rearms.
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

Codex review of `82ef95f` raised three P1 findings, all fixed in `c06d43e`
with host regression assertions and fresh exact-ELF device verification:

1. Retain primary and cleanup errors in async completions: added bounded
   `FailureReport` captured from the full `RefreshError`/recovery `Cleanup`
   Debug evidence (2,048 bytes, UTF-8-boundary truncation flag), exposed via
   `Completion::diagnostic_report()` and printed by the example on Fault and
   recovery. Cost: the async ELF grew ~64 KiB flash for the pulled-in error
   Debug formatting and flash layout shifted; scan/margin impact is measured
   below with no guard changes.
2. Invalidate stale containment evidence after failed recovery: `finish_recover`
   now stores the latest attempt's boolean instead of ORing the previous
   value; host test verifies a verified recovery followed by a failed recovery
   reports `Faulted { containment_verified: false }` while remaining Faulted.
3. Return board ownership on rejected worker construction:
   `WorkerRejected::into_board()`/`state()` returns the original board; the
   example retains it on rejection and prints the state.

## Build, host, target and ELF identity

Host checks pass: `cargo fmt --check`, Clippy `-D warnings` (all targets and
diagnostics-feature lib/tests), and `cargo test` = 171 library + 8
integration tests (plus 2+5+1 integration binaries; 179 per feature run),
including 7 async worker/client tests with a fake clock/wait driver and the
new failure report/stale containment assertions. Target builds pass:
`cargo +esp check --lib --features esp32`; release demos `demo` (demo,
diagnostics), `embassy_demo` (embassy, embassy+diagnostics), and
`embassy_async_demo` (embassy, embassy+diagnostics).

Exact release ELFs built from `c06d43e` (`elf-audit.txt`):

| ELF | SHA256 | text/data/bss (size) | Flash app | `.rwtext` |
| --- | --- | --- | --- | --- |
| `demo --features diagnostics` | `f2df9a537f1589170464e5f05feeb19bb4e24e85e4ad2fc03e0f91cda46f5d2e` | 182,659 / 2,392 / 194,472 | 223,264 B | `40080400..40082f18` |
| `embassy_async_demo --features embassy` | `64cfd3d2ab9d896e8c2970c19d9d3c4dbeee1f1a13a9264179f0703f4335f4f2` | 258,275 / 5,948 / 190,912 | 296,832 B | `40080400..40083ae8` |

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

1. Blocking diagnostics ELF (`f2df9a53…`) fresh boots: routed logic `ARM
   LOGIC NORMAL`/`INVERT` both Ok, masks `2/2/10/10/2/2`, 30 blocks, max
   refill 1,589 us, min margin 252 us, max late 1 us, max handoff 189/190 us,
   elapsed 680,394/680,392 us, terminal Faulted. P1.7/GPIO34 fixture Ok,
   select-to-ACK 879/829 us, line arm/disarm 118/21 us, transport abort
   observed, cleanup verified, 618,234 us, terminal Faulted. This exercises
   the refactored shared blocking path without the Embassy runtime; margins
   match the #100 baseline and no guard changed.
2. Async ELF (`64cfd3d2…`) inert panel-off boot: `Initialize: Ok; state=Idle`,
   4 MiB PSRAM Normal, both 460,800-byte probes `APP=false`, inert no-refresh
   command prompt, idle heartbeat 100,024-100,026 us / max late 30 us, `STATS`
   shows no wait requests before refresh. Worker task, static shared storage,
   client and framebuffer ownership construction are exercised without panel
   power.

### Powered async normal/invert/normal repeat (exact async ELF, one boot)

`ARM REFRESH NORMAL`, `ARM REFRESH INVERT`, `ARM REFRESH NORMAL` after fresh
boot; `STATUS` returned Idle throughout. All three returned `Ready`, verified
digital shutdown and Idle, no fault/event:

| Run | Total us | Power-up us | Scan us | Shutdown us | Cycle elapsed us | Max refill / late / margin / handoff us | Transactions |
| --- | ---: | ---: | ---: | ---: | ---: | --- | --- |
| Normal | 2,297,189 | 94,935 | 1,494,811 | 707,060 | 1,494,809 | 1,588 / 0 / 231 / 171 | 1071 (power_up 536, arm 27/4143 us, setup 116, spv 116, rows 0, settle 0, rail_after 24, disarm 15/2053 us, shutdown 395) |
| Invert | 2,297,119 | 94,867 | 1,494,812 | 707,058 | 1,494,810 | 1,588 / 0 / 231 / 171 | 1071 (arm 4148 us, disarm 2053 us, shutdown 395) |
| Normal repeat | 2,297,125 | 94,869 | 1,494,814 | 707,059 | 1,494,812 | 1,588 / 0 / 231 / 171 | 1071 (arm 4147 us, disarm 2053 us, shutdown 395) |

Wait-phase measurements (all three): `ContainmentPanelGap` count 1 /
requested 1 ms / max late 108-109 us; `ContainmentVcomGap` 1 / 1 ms / 51 us;
`RampPoll` 10 / 10 ms / 60 us; `RampSettle` 1 / 1 ms / 33-34 us;
`BiasVerify` 1 / 1 ms / 36 us; `DischargePoll` 18 / 90 ms / 76 us;
`DischargeSettle` 1 / 500 ms / 57 us; `SleepGuard` 1 / 50 ms / 69-70 us.
Total requested CPU wait = 654 ms per refresh (550 ms explicit settle+guard
= ~24% of baseline; 28.6% including poll/containment/ramp). Independent
heartbeat advanced 7 intervals per refresh (100,022-100,023 us cadence);
max lateness rose to 1,518,858 us after the first refresh (previous
pattern-draw max 1,033,714 us), matching the synchronous scan blocking
interval plus startup/final-audit offset. Scan remains synchronous while
ramp/shutdown waits make CPU time available.; deadline guards remain active
and late service fails closed as covered by host tests.

### Comparison and explained layout delta

Before the review-fix commit, async ELF `111e411b…` measured 2,288,731 /
2,288,646 / 2,288,651 us, scan 1,489,952 us, max refill 1,590 us, min margin
258 us, handoff 181 us, 654 ms waits. The fixed ELF `64cfd3d2…` is +~8.4 ms
total (+~4.9 ms scan), max refill 1,588 us, max late 0, min margin 231 us,
handoff 171 us, same 1,071 transaction shape. The delta is attributed to the
required bounded `FailureReport` retaining full Debug evidence, which grew
async `.text` by ~64 KiB and shifted flash/cache layout; no timing guard,
dwell, waveform or check was weakened. The blocking diagnostics ELF above
stays at the #100 margin baseline (1,589 us max refill / 252 us min margin /
189-190 us handoff), and compared with the blocking Embassy-runtime step-2
baseline (2,282,036-2,289,236 us, scan 1,489,097-1,489,120, max refill 1,588,
min margin 254, handoff 181) the fixed async ELF is +~8.1-15.1 ms total
(+~5.7 ms scan) with positive 231 us margin and identical transaction/
cleanup shape. No regression is hidden: the cause is the larger retained
error-report formatting and layout, and all guards remain positive.

## Limitations and remaining gates

Single-core only; no multicore/APP-core or Wi-Fi/IRQ coexistence claim.
Scan and final audit remain synchronous (heartbeat blocked ~1.5 s); startup
initialization and short logic-enable waits remain synchronous in this step
(#90 owns scan concurrency; #86 endurance/Wi-Fi). No panel-power fault
injection or automatic powered-test authorization; no new visual, optical,
analog or under-bias claim. Worker `run` must be kept polled by a live
task/future; dropping the worker/task/executor does not await shutdown and
cannot make progress. Async frames require `'static` PSRAM ownership and one
outstanding operation slot; events can be dropped on ring overflow while
completions, frames and bounded diagnostic reports are retained. Exact-head
CI and an independent Codex review on the final PR head (docs-only evidence
commit follows tested source `c06d43e`) remain merge gates; any implementation
change requires rebuilding and re-running staged verification.
