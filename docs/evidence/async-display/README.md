# Cancellation-safe async display evidence (issue #88, step 3)

Date: 2026-12-21. Source base: `3bd08f2d79f7988d8b37fabd1eaacdc7e0b6578a`
on the stacked step-3 branch. Dependencies are unchanged from the pinned
step-1/2 lock (`Cargo.lock` sha256
`408a8ec1cabb8921ec827b291dc5fcb1e2b0082c29995a5abfbf7cb5f1ae28d7`; archived
copy in `../embassy-compat/Cargo.lock`): esp-hal 1.3.0, esp-rtos 0.5.0,
embassy-executor 0.10.0, embassy-time 0.5.2, esp-bootloader 0.7.0. No heap,
allocator or new runtime dependency enters the async API; the worker/client
uses a short-held atomic spin lock over bounded single-operation storage and
a four-entry event ring.

## What was built and why

- `RefreshMachine` now owns the shared explicit refresh orchestration
  (logic start, resumable ramp, synchronous scan/final audit, resumable
  cleanup) used by both the unchanged blocking `refresh_explicit_observed`
  wrapper and the async worker; scan engine code is not duplicated.
- `CleanupPrelude` + resumable recovery/recovery-wait machine lets blocking
  cleanup and the async worker share suppression, disarm, quiesce, ordered
  shutdown, 500 ms dwell, 50 ms guard and error/ordering semantics.
- `DisplayWorker` owns the exclusive controller and one transferred
  `Framebuffer<'static>` from accepted submission through terminal Ready or
  fault cleanup. `DisplayShared`/`DisplayClient` provide bounded
  single-operation command/completion storage, explicit Busy/backpressure
  with the frame returned, operation identity, sticky fault, a four-entry
  event ring with drop-oldest counters, cancel only while queued, and
  completion/frame retention for late or dropped waiters. No lock is held
  across I/O, timers or `.await`.
- `Completion::summary()` returns an allocation-free `RefreshSummary`
  (phase wall times, scan cadence/margins, producer late/handoff and
  transaction counts) on Ready for measurement without adding safety
  decisions. `ScanComplete` remains an event/phase only; `Ready` requires
  verified cleanup and session end; `Fault` retains `containment_verified`;
  explicit `submit_recover` never rearms.
- The worker yields the supplied `DisplayWait` only at resumable ramp and
  shutdown waits. Scan + final audit run synchronously in one poll; startup
  initialization and short logic-enable waits remain synchronous `DelayNs`.
  The Embassy example implements the timer via `embassy_time::Timer` and
  short blocking delays via `esp_hal::delay::Delay`, with `SystemClock` and
  per-phase wait metrics.

Investigation/fix notes from the implementation path: transaction total
moved into `RefreshMachine` so the async summary matches the blocking
profile; phase notices can occur multiple times in one poll, so scan-start
and scan-complete timestamps are captured in the notice callback rather
than only from the final phase value; `RefreshSummary` was added to avoid
inferring async-ELF scan/margins from a differently laid-out blocking ELF;
the single outstanding slot was chosen to guarantee retained frame/
completion storage without a heap and on-fault queued-refresh ambiguity.

## Build, host, target and ELF identity

Host checks pass: `cargo fmt --check`, Clippy `-D warnings` (all targets and
diagnostics-feature lib/tests), and `cargo test` = 171 library + 8
integration tests (plus 2+5+1 integration binaries; 179 per feature run),
including 7 new async worker/client tests with a fake clock/wait driver.
Target builds pass: `cargo +esp check --lib --features esp32`; release demos
`demo` (demo, diagnostics), `embassy_demo` (embassy, embassy+diagnostics),
and `embassy_async_demo` (embassy, embassy+diagnostics).

Exact release ELFs built from this source tree (`elf-audit.txt`):

| ELF | SHA256 | text/data/bss (size) | Flash app | `.rwtext` |
| --- | --- | --- | --- | --- |
| `demo --features diagnostics` | `c3ec81961bb43f54b85fe2e0b1bf80e7845831a460f5da71581ac550a17ce161` | 182,711 / 2,392 / 194,472 | 223,328 B | `40080400..40082f18` |
| `embassy_async_demo --features embassy` | `111e411b7c7c8f3037e81d41aae6f2d765c3a4ce86192a870c7c80521f4b5c2b` | 193,951 / 3,748 / 193,104 | 237,264 B | `40080400..40083ae8` |

The ELF audit confirms esp-rtos timer tick/`__pender` (async ELF only) and
the BSP `now_us`/fill/WordKernel fill/GPIO ISR plus the HAL cache-livelock
handler and symbols are in `.rwtext` (blocking diagnostics: transport
`now_us` `40082af8`, fill `40082c18`, WordKernel fill `40082c94`, GPIO ISR
`40082d34`; async: timer tick `40082c94`, pender `40083380`, transport
`now_us` `40083660`, fill `40083780`, WordKernel fill `400837fc`, GPIO ISR
`4008389c`). Single-core ProCpu, PSRAM Normal and RTC WDT 30 s supervision
are unchanged; the device MAC is d0:ef:76:05:69:98, ESP32 v3.1, 4 MiB.

## Staged device verification

All runs are fresh boot/reset on `/dev/ttyUSB0` with panel-off verification
first, then the separately staged powered path. Logs are in this directory
(`device-logic-*.log`, `device-fixture.log`, `device-boot-async.log`,
`device-powered-async.log`, `flash-*.log`).

### Panel-off staged checks

1. Blocking diagnostics ELF (`c3ec8196…`) fresh boots: routed logic
   `ARM LOGIC NORMAL` and `ARM LOGIC INVERT` both returned Ok masks
   `2/2/10/10/2/2`, 30 blocks, max refill 1,588 us, min margin 252 us,
   max late 1 us, max handoff 190 us, elapsed 680,355/680,353 us, terminal
   Faulted. P1.7/GPIO34 fixture returned Ok with select-to-ACK 880/839 us,
   line arm/disarm 122/22 us, transport abort observed, cleanup verified,
   618,221 us, terminal Faulted. This exercises the refactored shared
   blocking path without the Embassy runtime; margins match the #100
   baseline (1,588 us / 248-252 us / handoff 190) and guard policy is
   unchanged.
2. Async ELF (`111e411b…`) inert panel-off boot: `Initialize: Ok; state=Idle`,
   4 MiB PSRAM Normal, both 460,800-byte probes `APP=false`, inert command
   prompt with no automatic refresh, idle heartbeat 100,025-100,026 us
   interval / max late 32 us, `STATS` shows no wait requests before any
   refresh. Worker task, static shared storage, client and framebuffer
   ownership construction are exercised without panel power.

### Powered async normal/invert/normal repeat (exact async ELF, one boot)

`ARM REFRESH NORMAL`, `ARM REFRESH INVERT`, `ARM REFRESH NORMAL` on one
fresh boot after the panel-off checks; `STATUS` between runs and after all
returned Idle. All three returned `Ready`, verified digital shutdown and
Idle, with no fault/event:

| Run | Total us | Power-up us | Scan us | Shutdown us | Cycle elapsed us | Max refill / late / margin / handoff us | Transactions |
| --- | ---: | ---: | ---: | ---: | ---: | --- | --- |
| Normal | 2,288,730 | 94,288 | 1,489,952 | 704,490 | 1,489,946 | 1,590 / 1 / 258 / 181 | 1071 (power_up 536, arm 27/4179 us, setup 116, spv 116, rows 0, settle 0, rail_after 24, disarm 15/2055 us, shutdown 395) |
| Invert | 2,288,646 | 94,206 | 1,489,952 | 704,488 | 1,489,946 | 1,590 / 1 / 258 / 181 | 1071 (arm 4179 us, disarm 2055 us, shutdown 395) |
| Normal repeat | 2,288,651 | 94,210 | 1,489,952 | 704,489 | 1,489,946 | 1,590 / 1 / 258 / 181 | 1071 (arm 4182 us, disarm 2055 us, shutdown 395) |

Wait-phase measurements (all three runs): `ContainmentPanelGap`
count 1 / requested 1 ms / max late 117 us; `ContainmentVcomGap` 1 / 1 ms /
44 us; `RampPoll` 10 / 10 ms / 62 us; `RampSettle` 1 / 1 ms / 23-24 us;
`BiasVerify` 1 / 1 ms / 26 us; `DischargePoll` 18 / 90 ms / 58 us;
`DischargeSettle` 1 / 500 ms / 51 us; `SleepGuard` 1 / 50 ms / 56 us.
Total requested CPU wait = 654 ms per refresh (explicit 500+50 ms = 550 ms,
about 24% of baseline; 654 ms including 1 ms poll/containment/ramp waits is
28.6%). Independent heartbeat advanced 7 intervals during each refresh
(100,022-100,026 us cadence); its max lateness rose to 1,513,278 us after
the first refresh (previous pattern-draw max 1,053,624 us), matching the
synchronous scan blocking interval plus final-audit/startup offset and
confirming scan runs synchronously while shutdown/ramp waits make CPU time
available. All deadline guards remain in force; late service would fail
closed as covered by host tests.

Compared with the step-2 diagnostics blocking baseline with the Embassy
runtime (`2,282,036-2,289,236 us`, scan 1,489,097-1,489,120 us, max refill
1,588, max late 1, min margin 254, handoff 181, I2C 1,071, shutdown
395/411) and #100 blocking IRQ (`2,284,538-2,291,737 us`, scan
1,491,776-1,491,810, max refill 1,591, min margin 248-249), the async ELF
is within the same range: total +~0.8 ms vs step-2 best, scan +~0.85 ms,
max refill +2 us, min margin 258 us (positive), handoff 181 and transaction
shape identical. The small delta is consistent with async worker/ESP-RTOS
timer/executor code layout and task scheduling overhead; no guard, dwell,
waveform or check was weakened. The blocking diagnostics ELF above
confirms the shared blocking path remains at the #100 margin baseline.

## Limitations and remaining gates

Single-core only; no multicore/APP-core or Wi-Fi/IRQ coexistence claim.
Scan and final audit remain synchronous (heartbeat blocked ~1.5 s), and
thread startup waits remain synchronous in this step (#90 owns scan
concurrency; #86 endurance/Wi-Fi). No panel-power fault injection or
automatic powered-test authorization; no new visual, optical, analog or
under-bias claim. Worker `run` must be kept polled by a live task/future;
dropping the worker/task or executor does not await shutdown and cannot make
progress. Async frames require `'static` PSRAM ownership and one outstanding
operation slot; events can be dropped on ring overflow while completions/
frames are retained. Exact-head CI and an independent Codex review on the
final PR head (docs-only evidence commit follows the tested ELF source
commit) remain merge gates; any implementation change requires rebuilding
and re-running the staged verification.
