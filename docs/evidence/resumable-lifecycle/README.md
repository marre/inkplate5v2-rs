# Resumable power lifecycle evidence (issue #88, step 2)

Date: 2026-12-21. Branch base: `feature/88-embassy-compat` (PR #102,
`0a56472`). Implementation source commit:
`4e653e6fb389e43c785594b945ec2ba270b463eb`. This record covers the shared
resumable shutdown/containment and bias-ramp state machines, their host
tests, and staged device verification of the unchanged blocking paths.
This evidence update is documentation only; exact-head CI and a completed
independent Codex review on the final PR head remain merge gates.

Board: Inkplate 5 Gen 2, ESP32 revision v3.1, 40 MHz crystal, 4 MB flash,
MAC `d0:ef:76:05:69:98`, CH340 on `/dev/ttyUSB0`. The original stock backup
from #100 remains `07815530…5b6a9`. No new visual observation, optical,
analog, multicore or Wi-Fi coexistence claim is made.

## Path taken and decisions

1. **Baseline and scope.** The step-1 tree had blocking-only containment,
   discharge, settling, recovery and ramp loops with `DelayNs`. The scan
   engine and its synchronous timing were not touched. The goal was one
   implementation per lifecycle sequence usable by both a blocking driver
   and an event/async driver, preserving the blocking API and every existing
   guard, dwell, order, error and cleanup attempt.
2. **Shared wait protocol.** Added `src/power/resume.rs` with allocation-free
   `WaitPhase`, `WaitRequest` and `Step<T>` (`Wait`/`Done`). A stage returns
   `Wait` only between completed bus operations/checks; no I2C transaction is
   in flight at a wait and stages hold no bus reference. Callers must honor
   the requested duration before polling again (blocking `DelayNs` blocks at
   least that long; the future async timer must do the same).
3. **Composed stage machines.**
   - `containment::RequestMachine`: trusted snapshot → panel latch clear →
     1 ms `ContainmentPanelGap` → VCOM clear → 1 ms `ContainmentVcomGap` →
     PWRUP clear → final snapshot.
   - `discharge::DischargeWaitMachine`: absolute 2500 ms budget, 500-iteration
     cap, 5 ms `DischargePoll` requests; deadline checked before and after each
     sample, so a late wake past deadline returns `Timeout { last }` without
     sampling/accepting, while a stalled clock still terminates at the finite
     iteration cap.
   - `discharge::SettleLogicMachine`: 500 ms `DischargeSettle`, then fresh
     sample, inactive check, ENABLE clear if V3P3, off sample/readback.
   - `recovery::RecoveryMachine`: composes request → PGOOD pull-up →
     discharge → settle → pull-off/sleep → 50 ms `SleepGuard` → clock gate off
     and final snapshot. It preserves error fields and still attempts later
     cleanup stages after failure.
   - `bias::RampMachine`: verify logic/faults → WAKE/SCAN/REQUEST transitions
     → 1 ms `RampPoll` loop with the absolute 500 ms deadline checked before
     and after sampling and before VCOM/success → 1 ms `RampSettle` →
     settled/PG/enable/fault checks → VCOM transition → 1 ms `BiasVerify` →
     fresh bias verification/deadline check.
4. **Blocking wrappers stay the public behavior.** Existing
   `request_shutdown`, `wait`, `settle_and_disable_logic`, `recover` and
   `ramp` are now loop shells over the same machines with `DelayNs`. All 153
   pre-existing library tests passed unchanged after the refactor, including
   exact write/event order, delay counts/durations, fault injection and
   cleanup expectations.
5. **Ramp polling evaluation.** Because ramp waits are only 1 ms and the
   existing absolute 500 ms energized deadline is enforced before/after every
   sample and before VCOM/completion, yielding at those polls preserves the
   policy and adds no duplicated path; the ramp machine was implemented and
   tested. Initialization standby waits (5 ms wake/50 ms guard) and the
   1 ms/5 ms logic-supply waits were left synchronous in this step; they are
   one-time bring-up waits outside the shutdown/ramp scope and will be
   revisited with the async worker. The scan engine remains fully
   synchronous (no await points) and its 15 s deadline is unaffected.
6. **Late/wake safety.** A late wake past an absolute deadline fails closed
   (`Timeout` or `ClockRegressed`) before samples/transitions that would be
   unsafe; a late wake within budget still executes every snapshot/read/
   fault/verify check, and fixed dwells always run their post-wait
   verification. Resuming early is a driver contract violation and is not
   treated as evidence of elapsed time; blocking `DelayNs` and an executor
   timer both guarantee the duration. `now_ms` regression/u64 rollover is
   detected via checked subtraction and returns `ClockRegressed` while
   cleanup still runs.

## Local host and target checks

From implementation tree `4e653e6`:

```text
cargo fmt --check                                                    pass
cargo clippy --all-targets -- -D warnings                            pass
cargo clippy --lib --tests --features diagnostics -- -D warnings     pass
cargo test                                                           164 library + 8 integration
cargo test --lib --tests --features diagnostics                      164 library + 8 integration
cargo +esp check --lib --features esp32 --target xtensa-esp32-none-elf -Zbuild-std=core   pass
cargo +esp build --release --example demo --features demo ...         pass
cargo +esp build --release --example demo --features diagnostics ...  pass
cargo +esp build --release --example embassy_demo --features embassy ...              pass
cargo +esp build --release --example embassy_demo --features embassy,diagnostics ...  pass
```

Host test counts rose from 153 to 164 library tests (8 integration, 172 per
feature run). The 11 new tests cover:

- Shutdown/recovery event driver: blocking-vs-event equivalence across 8
  outcome scenarios (success, PGOOD timeout, active-after-settle,
  failed/ignored ENABLE write, failed sleep latch, sleeping PMIC, partial
  power); exact waits `1, 1, 5, 500, 50 ms` (`557 ms`); late discharge wake
  past 2500 ms rejected with zero samples; late 500 ms settle wake still
  re-samples and blocks ENABLE clear when rails return; stalled clock still
  bounded at 500 polls with final containment; clock regression and u64
  rollover fail closed with cleanup.
- Bias ramp event driver: blocking-vs-event equivalence across 9 outcome
  scenarios (success, gate off, either PGOOD missing, fault, rail loss on
  VCOM, failed request, missing enable bit, unqualified pull); exact
  `RampSettle`/`BiasVerify` 1 ms requests; late poll/settle wake past 500 ms
  rejected before VCOM write (2 writes only); late wake within 500 ms still
  verifies; stalled clock bounded at 500 polls; regression/rollover fail
  closed before VCOM.

## Exact ELF identities

| Artifact | SHA-256 | Flash app size | text | data | bss | Source |
| --- | --- | ---: | ---: | ---: | ---: | --- |
| diagnostics Embassy (`--features embassy,diagnostics`) | `cdfb4c9bd58a26f423dd62994527084523cc93c86ca80514858adff8892161d7` | 220,512 B | 183,347 | 3,804 | 193,056 | `4e653e6` |
| ordinary Embassy (`--features embassy`) | `c5b4f55a2a9a268167e9b64acd6b4c710e0ac12f56dae321fa038c684fe97a77` | 181,248 B | 138,271 | 3,516 | 193,344 | `4e653e6` |

Cargo.lock is unchanged from the Embassy step: SHA-256
`408a8ec1cabb8921ec827b291dc5fcb1e2b0082c29995a5abfbf7cb5f1ae28d7`
([archived lock](../embassy-compat/Cargo.lock)). Toolchains: stable 1.100.1
(`20ddd0171`) and Xtensa `+esp` 1.100.0-nightly (`860c29730`); espflash 4.7.0.
See [elf-audit.txt](elf-audit.txt).

## Device verification

Overwrite/rollback: the full stock backup from #100 remains valid; every
stage used `espflash` flashing plus fresh `espflash reset --after hard-reset`
while capturing UART0 at 115200 baud. Logs are exact captured serial output
with host-monotonic timestamps. Panel-off stages were run before powered
stages; no powered fault injection was performed.

### Panel-off staged checks (diagnostics ELF `cdfb4c9b…`)

- **Inert boot** ([device-boot-diag.log](device-boot-diag.log)):
  `Initialize: Ok(()); state=Idle`, 4 MiB PSRAM `Normal` 40 MHz, both probes
  `APP=false`, heartbeat task and commands. Idle heartbeat interval
  100,025 us with `max_late_us=29`.
- **Logic NORMAL** ([device-logic-normal.log](device-logic-normal.log)):
  `Ok(ExplicitLogicReport { idle_pads: 2, begin_pads: 2, vertical_pads: 10,
  handover_pads: 10, rows_pads: 2, second_begin_pads: 2, blocks: 30,
  max_refill_us: 1632, min_margin_us: 207, max_late_us: 1, max_handoff_us:
  180 })`, 680,149 us, terminal `Faulted`; heartbeat after check
  `delta=1 last_interval_us=700066`.
- **Logic INVERT** ([device-logic-invert.log](device-logic-invert.log)):
  same masks/30 blocks, `max_refill_us: 1632, min_margin_us: 207,
  max_late_us: 1, max_handoff_us: 182`, 680,145 us, terminal `Faulted`;
  heartbeat `last_interval_us=700063`, `delta=1`.
- **P1.7/GPIO34 fixture** ([device-fixture.log](device-fixture.log)):
  `Ok(PgoodFixtureReport { low_status_before: [0, 128], low_input: [0, 4],
  low_status_after: [0, 0], low_sticky_retained: 1,
  low_edge_to_observe_cycles: Some(41842), low_select_to_ack_us: 895,
  high_status_before: [0, 128], high_input: [0, 132], high_status_after:
  [0, 0], high_sticky_retained: 1, high_edge_to_observe_cycles:
  Some(32665), high_select_to_ack_us: 821, disarm_active_high: true,
  disarm_active_sticky: 1, disarm_post_high: true, disarm_post_sticky: 1,
  line_arm_us: 93, line_disarm_us: 22, transport_aborted: true,
  transport_event_observed: true, cleanup_verified: true })`, 618,079 us,
  terminal `Faulted`; heartbeat `last_interval_us=637969`, `delta=1`.

The state-machine blocking path reproduces the previous fixture/cleanup
results and the 680 ms logic-runtime profile. Logic margins are 2–3 us lower
than step 1 (1,632/207 vs 1,628–1,629/209–210) with `max_late_us=1`, zero
faults/events and unchanged guards; as in step 1, the periodic 100 ms TIMG1
heartbeat tick preempts one producer block during the blocking check.

### Powered diagnostics sequence (fresh boot, ELF `cdfb4c9b…`)

[device-powered-diag.log](device-powered-diag.log) records
`ARM PROFILED NORMAL` → `STATUS` → `ARM PROFILED INVERT` → `STATUS` →
`ARM PROFILED NORMAL` → `STATUS` on one boot. All three returned
`Refresh: Ok(())`, `Digital shutdown verified`, terminal `Idle`, `valid=true`,
zero events, no fault and no retry.

| Run | Serial (us) | Profile total | Power-up | Scan | Shutdown | I2C | Max refill | Min margin | Max late | Max handoff | Last heartbeat interval |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| NORMAL | 2,282,036 | 2,281,943 | 93,403 | 1,489,120 | 699,420 | 1,071 | 1,588 | 254 | 1 | 181 | 2,301,934 |
| INVERT | 2,282,058 | 2,281,966 | 93,445 | 1,489,100 | 699,421 | 1,071 | 1,588 | 254 | 1 | 181 | 2,301,958 |
| NORMAL repeat | 2,289,236 | 2,289,142 | 93,445 | 1,489,097 | 706,600 | 1,087 | 1,588 | 254 | 1 | 181 | 2,309,136 |

All runs reported `mode_irq: true, simple_scan: true, arm_successes: 1,
disarms: 1, checkpoints: 9, input_checks: 0, line_checks: 47,925, events: 0`
and transaction profiles total 1,071/1,071/1,087 (`power_up: 536, arm: 27,
rail_before: 0, setup: 116, spv: 116, rows: 0, settle: 0, rail_after: 24,
disarm: 15, shutdown: 395/395/411`; arm 4,107–4,111 us, disarm 2,090 us).
The repeat's +7,178 us serial/+7,180 us shutdown/+16 shutdown transactions
is the same one-fewer/more `discharge::wait` poll sample seen in #100; the
500 ms settle and 50 ms sleep guard remain in every cycle (shutdown profile
~699.4–706.6 ms, unchanged ordering and transactions).

Comparison with step 1 (PR #102, ELF `e6991523…`):

- Step 1 diagnostics serial 2,284,262/2,284,355/2,284,374 us; scan
  1,491,520–1,491,540; max refill 1,588; min margin 251; max late 1;
  handoff 183; I2C 1,071/1,071/1,087; shutdown 395/395/411; events 0;
  checkpoints 9.
- Step 2 diagnostics serial 2,282,036/2,282,058/2,289,236 us; scan
  1,489,097–1,489,120; max refill 1,588; min margin 254; max late 1;
  handoff 181; same I2C transaction shapes; events 0; checkpoints 9.
  These runs are equal or slightly faster with every check/dwell/transaction
  shape preserved; no `ProducerLate`, fault or event occurred.

The heartbeat reports a 2,301.9–2,309.1 ms blocking interval after each
refresh (`delta=1`), matching the ~2.282 s synchronous refresh plus up to
one 100 ms period phase offset; the internal scan is ~1.489 s. Pattern
draw accounts for the preceding ~1.04 s `previous_max_late`. No scan
concurrency is added and no CPU time is made available during scan in
this step.

### Powered ordinary sequence (fresh boot, ELF `c5b4f55a…`)

[device-powered-ordinary.log](device-powered-ordinary.log) records
`STATUS` → `ARM REFRESH NORMAL` → `STATUS` → `ARM REFRESH INVERT` →
`STATUS` → `ARM REFRESH NORMAL` → `STATUS` on one boot:

| Run | Serial (us) | Heartbeat last interval (us) | State |
| --- | ---: | ---: | --- |
| NORMAL | 2,282,471 | 2,302,360 | Ok / verified shutdown / Idle |
| INVERT | 2,282,538 | 2,302,428 | Ok / verified shutdown / Idle |
| NORMAL repeat | 2,282,534 | 2,302,423 | Ok / verified shutdown / Idle |

Idle heartbeat intervals are 100,025–100,026 us (`max_late_us=32`); after
refresh maximum lateness is 2,202,360–2,202,428 us (pattern draw preceding
max 1,063,635 us). Step 1 ordinary was 2,279,758/2,286,993/2,279,840 us;
the ordinary results remain comparable with no fault/shutdown change.

## Limitations and remaining gates

- Shutdown/containment and bias-ramp waits are resumable; initialization
  standby (5 ms/50 ms) and logic-supply short waits remain synchronous in
  this step, and the scan engine remains fully synchronous (~1.49 s blocking,
  no await points). The cancellation-safe worker/operation async API and
  Embassy adapter are the next #88 step; #90 owns scan concurrency.
- Resuming a wait early is outside the driver contract; both current
  blocking `DelayNs` and the future timer adapter must honor the requested
  minimum duration. Late resumes are handled fail-closed as tested.
- No waveform, 16 MHz CL, timing guard, deadline, transaction ordering,
  500 ms dwell, 50 ms guard, supervision policy or no-heartbeat decision
  changed. No new host or target regression was observed.
- One board, single-core ProCpu, PSRAM Normal 40 MHz; multicore/APP core,
  Wi-Fi/interrupt coexistence, deep sleep, flash/cache-off, analog rails,
  pulse timing and optical measurement remain unverified. No new visual
  observation is claimed.
