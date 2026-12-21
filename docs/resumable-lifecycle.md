# Shared resumable power lifecycle (issue #88, step 2)

Date: 2026-12-21. This step extracts one implementation of the shutdown/
containment and bias-ramp wait sequences for both blocking and
event/async drivers. It does not change the public blocking API, the scan
engine, waveform/timing, supervision policy or the default BSP feature set.
The cancellation-safe async API and Embassy adapter are the next step.

## What is resumable

Each stage is an allocation-free state machine returning `Step::Wait` at
qualified wait points and `Step::Done` with the existing result/error
types. Blocking code drives it with a `DelayNs` loop; a host event driver
(and the future async driver) can honor a wait without blocking other
cooperative work. No bus transaction is in flight across a wait point, and
the stage owns no bus reference — the caller keeps exclusive controller/
bus ownership for the whole operation, including between waits.

| Wait phase | Requested | Existing requirement preserved |
| --- | ---: | --- |
| `ContainmentPanelGap` | 1 ms | Request panel-signal suppression, then VCOM deassertion |
| `ContainmentVcomGap` | 1 ms | VCOM deassertion, then PWRUP deassertion |
| `RampPoll` | 1 ms per poll | Bias request retry loop, bounded to 500 iterations |
| `RampSettle` | 1 ms | Fresh settled snapshot after both PGOOD indicators |
| `BiasVerify` | 1 ms | Fresh VCOM/bias verification after VCOM transition |
| `DischargePoll` | 5 ms per poll | Wake-to-I2C guard and discharge indicator polling, 500-iteration cap |
| `DischargeSettle` | 500 ms | Logic-supply settling dwell before fresh inactive re-sample and ENABLE clear |
| `SleepGuard` | 50 ms | WAKEUP-low to clock-gate-off dwell and final snapshot |

Callers must honor the requested wait duration before polling the stage
again. The blocking driver calls `DelayNs::delay_ms`, which blocks for at
least the requested time. The async driver will wait on an executor timer
and must resume only after the duration has elapsed. Resuming late is safe
and fail-closed:

- **Discharge polling** records the absolute monotonic start time. Each
  resume checks the 2500 ms budget *before* sampling and *after* sampling.
  A late wake past the budget returns `Timeout { last }` without taking or
  accepting the sample; a candidate sampled within the budget is still
  rechecked against the deadline before it is returned. The finite
  500-iteration cap remains active even if the clock stalls.
- **Bias ramp** records the absolute 500 ms startup deadline. Late wakes
  are caught before each poll sample, before the VCOM transition after the
  settled check, and again before successful completion, returning
  `Timeout { last_pg }` or `ClockRegressed` rather than extending the
  energized ramp unnoticed. A wake late but still within the 500 ms budget
  still performs every snapshot/read/fault/verify check.
- **Fixed dwell waits** (containment gaps, settle, sleep guard) run the
  complete post-wait I2C sample/readback/power checks after resumption.
  A late wake cannot skip the fresh inactive re-sample before the ENABLE
  write or the final clock-gate/snapshot verification.
- **Clock regression or u64 rollover** (`now_ms` below the recorded start)
  returns `ClockRegressed` from deadline-bound stages and proceeds with
  cleanup; it never accepts a post-deadline candidate.

## Single implementation, unchanged blocking behavior

`src/power/resume.rs` defines the shared `WaitPhase`, `WaitRequest` and
`Step` types. The state machines live with their existing power modules:

- `containment::RequestMachine` — ordered PWRUP/VCOM/panel suppression
  with the two 1 ms gaps and the final trusted snapshot.
- `bias::RampMachine` — verified logic/fault preconditions, WAKEUP/SCAN/
  REQUEST transitions, bounded 500 ms rail polling, settled re-check,
  VCOM transition and fresh bias verification.
- `discharge::DischargeWaitMachine` / `SettleLogicMachine` — bounded
  discharge polling with absolute deadline checks and the 500 ms settling
  dwell plus fresh inactive/ENABLE-clear/off-readback sequence.
- `recovery::RecoveryMachine` — composes request → PGOOD pull-up →
  discharge → settle → pull-off/sleep/50 ms guard/clock-gate/final snapshot,
  preserving every earlier stage's error result and still attempting later
  shutdown stages after discharge/settle failures.

The existing `containment::request_shutdown` (test blocking driver),
`discharge::wait` (test blocking driver), `bias::ramp` and
`recovery::recover` are now blocking driver loops over those machines
(settling is driven through `SettleLogicMachine`/`RecoveryMachine`). They
preserve the exact
delay sequence, I2C transaction order, error variants, report fields and
fault containment behavior asserted by the existing tests. There is no
duplicated blocking and event implementation of the shutdown or ramp
sequences.

The scan engine, SPV/CKV transitions, DMA refill/link handoff, IRQ/sticky
checkpoints, final audit, pre-bias supervision-policy selection and the
no-heartbeat policy are untouched. A synchronous scan still blocks
cooperative tasks on the same executor/core for approximately 1.5 s; an
`async fn` wrapper alone adds no scan concurrency, and #90 owns scan
concurrency. The shutdown machine is used by both successful shutdown and
fault cleanup; it never authorizes a retry or rearm.

## Ramp polling evaluation

The ramp has only 1 ms waits and a 500 ms absolute deadline, unlike the
550 ms shutdown dwells (500 ms + 50 ms). Yielding at each 1 ms poll gives
the executor/application progress during slow rail startup while preserving
the absolute deadline and every check. Normal rails satisfy the ready
condition on the first poll in the existing test bus and the device
power-up profile showed no regression; worst-case failure still caps at 500
polls. The machine therefore implements the same wait protocol for ramp
polling rather than leaving a separate blocking path. Initialization
standby (`standby::verify` 5 ms wake/50 ms guard) and logic-enable short
waits remain synchronous for now; they are one-time bring-up waits outside
the shutdown/ramp scope of this step.

## Host verification

Current host coverage is 164 library + 8 integration tests (172 per feature
run). All 153 previous library tests continue to pass unchanged. New pure
logic tests exercise the resumable lifecycle without hardware:

- **Shutdown/recovery:** blocking vs event-driver equivalence across
  success, rail timeout, active-after-settle, uncertain/ignored ENABLE
  write, failed sleep latch, sleeping PMIC and partial power scenarios
  (reports, bus writes/events, final register state and total wait time);
  exact qualified wait sequence (1, 1, 5, 500, 50 ms = 557 ms); late
  discharge wake past the 2500 ms deadline is rejected without a sample;
  late 500 ms settle wake still re-samples and blocks ENABLE clear when
  rails return; stalled clock still bounds at 500 polls and still performs
  final containment; clock regression and u64 rollover fail closed with
  cleanup.
- **Bias ramp:** blocking vs event-driver equivalence across success,
  logic/pull/fault/request/rail/VCOM/enable failures; exact wait sequence
  (settle 1 ms, verify 1 ms); late poll/settle wakes past the 500 ms
  deadline are rejected before VCOM/OE; late wake within 500 ms still runs
  all checks; stalled clock still bounds at 500 polls; regression/rollover
  fail closed.

Blocking and event drivers run the same stage code; these tests do not
claim hardware timing, electrical or optical validation.

## Remaining interface limits

The cancellation-safe worker/operation API, bounded commands/completions,
operation identity, sticky status, cancellation semantics and the Embassy
async adapter remain the next #88 step. Public BSP APIs remain blocking and
runtime-independent; no executor, heap or async type is required by the
default build. The existing blocking ESP32 demo, diagnostics, Embassy
compatibility example and host builds remain supported. Device evidence for
the exact blocking-path ELFs is in
[resumable lifecycle evidence](evidence/resumable-lifecycle/README.md).
