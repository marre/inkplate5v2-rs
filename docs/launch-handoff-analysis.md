# Launch handoff timing analysis (#124)

Status: analysis and decision request. No transport, guard, clock, waveform,
interrupt-masking or HAL change is proposed for implementation in this
document. No powered test was performed.

## 1. Origin and role of the 10 us and 20 us bounds

The constants and their checks are in `src/explicit_frame/cadence.rs`
(`SLOT_US=2120`, `BLOCK_US=1911`, `LAUNCH_LATE_US=20`, `SPIN_LATE_US=10`,
`launch_wait`, `spin_result`, `launch_offsets`). The schedule is a
provisional software cadence, not a panel datasheet interval.

| Commit | Change | Evidence / rationale recorded |
| --- | --- | --- |
| `e8d62e3` (2026-12-18) | First complete detached cycle. The wait loop rejects a spin exit with `actual > target + 10`; later validation rejects `late > 20` and `gap > 250`. | No comment or design note derives 10 or 20 from a panel parameter. The 10 us test is a literal bound on the finite spin loop; 20 us and 250 us are software launch/handoff bounds. |
| `aabf504` | Detached cycle failed block 1 `Handoff` at 2142 us, 22 us after the 2120 us target. | Earlier explicit-cycle evidence attributes the failure to register setup performed after the wait: setup consumed ~22 us. |
| `2f36f9d` | Failed block 1 `Handoff` at 2122 us (2 us after target); preparation plus register setup finished 2 us late. | Rejected because preparation was checked against the target before any allowed lateness was applied. The documented launch envelope already allowed 20 us. |
| `f5aa2b9` | Moved late validation to `launch_offsets` with a tested 20 us late / 250 us gap bound. | The test exercises `intended + 20` as accepted and `intended + 21` as rejected. The commit message says only "Reject a late explicit block before starting its DMA link". |
| `b4d437a` | Split the wait contract into `launch_wait` (already-ready up to target + 20) and `spin_result` (spin overshoot up to target + 10); moved register setup before the wait; used nominal 1 us cycle guards on the detached path. | Commit message calls these the "documented 20 us late and 10 us spin bounds". Its accepted run had `max_late_us=11`, `min_margin_us=41`, `max_handoff_us=168` over 58 frames / 319 blocks. |
| `df29cc5` | Promoted the explicit 16-bit DMA path and retained the bounds. | No new derivation; the bounds became production checks. |
| `a09b7f6` / `33d16ed` | LowHigh qualification and paced-transport diagnostics retained the same checks. | Short paced runs fail pre-start `Handoff` at `target + 11..20` us while fill margins are healthy. |

### Classification

| Bound | What it constrains | Physical requirement? | Assessment |
| --- | --- | --- | --- |
| `LAUNCH_LATE_US = 20` | A launch timestamp that is already at/past target, or that is sampled after preparation/setup overran target, passed to `launch_offsets`. The comment calls it "allowed lateness for a link submission, including setup". | **No documented panel requirement.** | A reserved execution-time allowance for preparation and launch setup. It is consistent with the observed ~22 us setup overrun and the final accepted max lateness of 11 us. |
| `SPIN_LATE_US = 10` | Overshoot above target while waiting in the finite spin loop, once preparation is complete (`spin_result`). | **No documented panel requirement.** | A conservative software guard from the original wait loop, later made a pure contract. It predates any documented derivation and is stricter than the 20 us ready-window allowance. |
| `gap > 250` | Stopped-to-next-start observation gap. | No; software observation envelope. | Bounds unusual stalls; not a panel timing parameter. |

The panel timing review in `docs/panel-timing.md` gives the relevant physical
context: 79.625 us rows, 1911 us blocks and proposed 2120 us link slots with a
209 us nominal inter-block gap. That document explicitly says the filler and
slot choice are provisional, that the 24th-row gap could cause banding, and
that link timestamps "including the 20 us allowed lateness, do not prove fixed
TX edges." The panel datasheet's unrelated 20 us LE/analog setting must not be
conflated with this software bound. Thus neither 10 nor 20 us is a proven
panel timing requirement. Both are software scheduling envelopes; 20 us is an
execution-time allowance, and 10 us is a stricter legacy spin overshoot cap.

### Asymmetry that explains the paced failures

`launch_wait` accepts a timestamp in `[target, target + 20]` as already
`Ready`; only a timestamp below target enters the spin loop, whose exit is
checked by `spin_result` against target + 10. Therefore the same sampled
timestamp of target + 11..20 us passes if it is first observed after
preparation and fails if it is observed on exit from the spin loop. Every
retained #129 failure has exactly this signature:

| Log | Completed phases / blocks | Failure (block, us) | Lateness over block*2120 | Completed-phase refill / minimum margin |
| --- | ---: | --- | ---: | ---: |
| `render-paced-lowhigh-1` | 2 / 60 | block 1, 2140 | 20 us | 1674 / 209 us |
| `bounded-paced-lowhigh-normal-1` | 188 / 5640 | block 27, 57257 | 17 us | 1629 / 206 us |
| `bounded-paced-lowhigh-normal-2` | 35 / 1050 | block 23, 48771 | 11 us | 1628 / 207 us |
| `bounded-paced-lowhigh-invert-1` | 129 / 3870 | block 16, 33940 | 20 us | 1628 / 205 us |
| `bounded-paced-lowhigh-invert-2` | 20 / 600 | block 28, 59377 | 17 us | 1628 / 206 us |

Single-phase bounded NORMAL/INVERT controls had max late 1 us and max handoff
184/186 us (`docs/evidence/multicore/paced-transport/`). No bounded paced
failure was `ProducerLate` or a pad/memory error.

A cross-check of all archived multicore logic and paced logs under
`docs/evidence/multicore/` (not part of the #129 exact-final set) shows the
same boundary cliff: 18 `Handoff` failures with `us` fields have lateness
11-25 us (Windows/other mappings included), while 79 successful
`ExplicitLogicReport` samples have `max_late_us` 0-9 us, with none at 10 us or
above. This confirms that observed failures cluster strictly beyond the
10 us guard and successful runs stay below it. It still does not by itself
identify the preempting event.

## 2. Launch path and preparation cost

Per block, the current production sequence in
`src/transport/registers/explicit/stream/optical.rs` is:

1. Previous chain completes, is stopped, and `last_stop` is sampled.
2. Next iteration calls `verify_stopped`, `reset_stopped_cycles` and
   `prepare_paced` (48 descriptors for the 24-row block, reusing the shared
   descriptor array).
3. `start_checked_with` clears stale interrupts, writes `LC_CONF` and the
   descriptor address in `OUT_LINK`, and verifies stale status.
4. `before_start` checks target with `launch_wait`, then spins on `now_us`
   until target with `spin_result`; the returned timestamp is checked again by
   `launch_offsets` against 20 us late and 250 us gap.
5. After that timestamp are `OUT_LINK_START`, FIFO-ready polling, the nominal
   1 us guard, `TX_START`, and another nominal 1 us guard. The source
   explicitly notes that an interrupt after the sample can still delay TX.

The 20 us bound therefore covers the sampled launch-decision timestamp after
preparation and pre-wait setup, not physical TX edges; the later
start-register path is outside that sampled lateness. This matches `docs/panel-timing.md`'s warning that link timestamps
do not prove fixed TX edges.

Measured producer-phase profiling (`docs/evidence/multicore/producer/analysis.json`,
separate instrumentation with 15-43% detailed-vs-raw overhead on uncontended
runs) labels:

- `descriptor`: `verify_stopped + reset_stopped_cycles + prepare_paced`;
  means 28-48 us in CPU/IDLE/RENDER/SINGLE and 58-75 us in STRESS; maxima
  47-108 us across configurations (LowHigh included).
- `handoff`: `start_checked_with` with an immediate `now_us()` callback, so it
  includes the pre-wait register setup and post-wait FIFO/start path but **not**
  target spin wait; means 17-43 us in CPU/IDLE/RENDER/SINGLE and 56-69 us in
  STRESS; maxima 37-102 us in the same scenarios.

These profiling runs are not the paced production loop and include their own
probe overhead; they establish an order of magnitude rather than an exact
production split. The retained paced logs measure only the full
stopped-to-start `max_handoff_us` of 184-191 us (and ~185 us for the RENDER
control), which includes verify/reset/prepare, pre-wait setup and any target
spin. The exact duration of the spin portion was not separately instrumented;
it is the remainder after those post-stop operations, on the order of
~100-150 us. That is large enough to be preempted by a 20 ms periodic service
and is the interval whose exit is constrained by `SPIN_LATE_US=10`.

### Can preparation move earlier?

Only part of it:

- `prepare_paced` writes a 48-entry descriptor list in the shared 720-entry
  descriptor allocation. With a second descriptor region it could be written
  while the current chain runs (for example after the next slot is filled),
  without touching the active chain. This needs alternating descriptor bases,
  expected-final-descriptor updates and careful ownership/fence tests; it is
  feasible with moderate complexity.
- `verify_stopped` and `reset_stopped_cycles` cannot move earlier: they must
  follow verified stop and must not touch an active I2S/DMA owner. `OUT_LINK`
  start and `TX_START` must remain at the launch boundary; pre-writing start
  would launch the link early.
- Moving descriptor preparation earlier reduces post-stop work but, with the
  fixed target, **increases the spin wait by the same amount**. The total
  stop-to-target exposed CPU interval (~190 us) is unchanged. It could absorb
  an interrupt during preparation better, but it does not remove the spin
  preemption window and may slightly increase the time spent in the stricter
  spin path. It is not a fix by itself.

## 3. Level-4 handler versus observed Handoff failures

### Mechanism (verified in pinned code/docs)

- `esp-hal 1.3.0` `cache_livelock.rs` enables TIMG1 watchdog stage 0 at a
  20 ms period and maps it to level-4 CPU interrupt 24 on both cores whenever
  PSRAM is mapped and the APP core runs (`docs/esp32-guidelines.md`).
- The handler runs `rsil 5`; esp-sync critical sections mask only up to level
  3, so ordinary launch and `Instant::now()` critical sections do not exclude
  it. The handler's PRO path contains an unconditional `ACCESS_US=9` us
  cache-access wait and up to `JOIN_US=50` us join waits; the project docs
  describe up to roughly 20 us per core every 20 ms, and up to about 50 us
  when a peer is stalled or masked.
- `now_us()` uses `Instant::now()`, TIMG0 LACT raw-counter read under
  `esp_sync::RawMutex`; the spin loop calls it repeatedly. The handler does
  not take LACT_LOCK, but it can preempt the PRO spin loop, the `now_us()` read
  or the surrounding launch code and add its execution time to the next
  observed timestamp. The probe APP/RENDER/BOUNDED workloads use CCOUNT-based
  `cycles()`, not `Instant::now()`, so cross-core LACT lock contention from
  this workload is not expected.
- During the panel-off diagnostics, no other periodic PRO interrupt is
  configured by the paced scan itself (PGOOD IRQ is not armed in these
  operations; RTC WDT is reset-only). Other application interrupts are a
  separate risk for background-worker integration.

### Evidence and limits of proof

Evidence consistent with handler preemption:

- All retained paced failures are pre-start `Handoff` overshoots with lateness
  11-20 us, within the documented ~9-20 us normal handler execution band and
  above the 10 us spin cap; completed fill margins are healthy.
- Probe logs report `APP observed HAL map episodes=50` per second before the
  operation and a pre-operation PRO internal gap max of 19.7 us in bounded
  runs (23.1 us and four >20 us gaps in the RENDER control). Those sampling
  windows are separate from the failing block.
- A 100 ms-paused bounded APP workload still failed identically, arguing
  against bulk PSRAM bandwidth as the cause. The exploratory IRAM wait helper
  (not retained) did not remove the overshoot. A quiet APP does not remove the
  handler; it still runs every 20 ms.

What is **not** directly established:

- There is no per-failure handler entry/exit timestamp in the retained logs.
  The `LineObservation` cycle fields are cleanup-time observations, not
  synchronized to the failed slot. `APP observed HAL map episodes=50` is
  sampled before the operation, not at the failing block.
- The observed lateness band matching the handler duration is correlation, not
  proof of the event that preempted each block. Bus/MMIO stalls, cache/flash
  effects (negative IRAM experiment notwithstanding), or future application
  interrupt load could also delay a timestamp.
- The maximum handler join wait is documented as ~50 us. #129 bounded paced
  failures were within 20 us, but the broader archive has Handoff failures at
  22-25 us; those are consistent with longer handler/join waits or other
  stalls, not proof of either.

To prove the mechanism directly, a diagnostic-only experiment should record
per-spin-iteration wall-time jumps (CCOUNT or `now_us` temporal gaps) around
failures and, where authorized, compare against an APP-off/handler-dormant
control with identical diagnostic code. It must not disable the workaround
while PSRAM is mapped/APP runs. Until that measurement exists, the report
should say handler preemption is the leading, code-supported explanation, not
an experimentally isolated cause.

## 4. Feasible options comparison

No substantial transport change is recommended before a decision on the
following options.

| Option | Complexity | Contract/safety effects | Expected performance | Assessment |
| --- | --- | --- | --- | --- |
| **A. Diagnostic-only causal capture first** | Low-medium: record spin/`now_us` gap histograms and per-block preempt intervals; maybe run an authorized APP-off/dormant-handler control; no guard change | No production change; preserves guards and workaround | Establishes whether 11-20 us jumps coincide with handler service; no runtime speedup | **Recommended first step.** Needed to satisfy the "not correlation alone" requirement before choosing a guard or transport change. |
| **B. Unify spin overshoot with documented 20 us launch allowance** | Trivial code: spin path accepts target+20 via `launch_offsets` instead of target+10; update tests/docs | **Explicit guard policy change.** It makes the spin path equal to the already-documented ready-window allowance, not a new physical limit. Still must fail >20 us; handler join waits up to 50 us remain a failure path. Requires maintainer decision and long validation; panel physical effect of 20 us lateness is still unverified | All five observed 11-20 us failures would pass their timestamp check; probability of >20 us stalls/jitter remains unknown; cannot guarantee 5 min until tested | Smallest software change, but it is a guard change. Do **not** implement without explicit design acceptance. |
| **C. Double-buffer descriptors/prepare earlier** | Moderate: alternate descriptor regions, update expected EOF/fences, retain post-stop verify/reset; host + hardware tests | Preserves current guards and finite-chain ownership if correct; no guard relaxation | Removes the ~28-48 us (non-STRESS means; more under contention) descriptor-block work but lengthens spin wait correspondingly; stop-to-target exposed interval still ~190 us. Does not address handler collision; may help absorb preparation overruns only | Not sufficient alone; low priority unless redesigning launch pacing. |
| **D. Re-schedule preparation to arrive at target with no spin loop** | Moderate-high: defer fill rows or other work into the gap; deterministically align completion; eliminate spin polling | Must preserve fill guard (`used < 1911`), target exactness and start comments; a preempted deferred work still makes the timestamp late; no guarantee without a hardware trigger | Could avoid `spin_result` if arrival lands in `[target,target+20]`, but work-duration jitter and handler preemption can miss both sides; not robust | Not a reliable fix while interrupts can preempt the work. |
| **E. Hardware-paced launch** (dedicated timer/trigger/ISR or descriptor trigger) | High: allocate a timer/trigger resource, define ISR priority/latency, or change I2S/DMA start mechanism; verify against TRM and HAL ownership | Current constraints reserve TIMG1 and forbid production interrupt/timer allocation changes; a level-4 handler can still delay a lower/higher ISR; DMA block chaining would alter per-block stop/EOF contract and may need more slots (triple buffering forbidden) | If a truly hardware-timed start existed, it would remove CPU spin exposure and be the only clean way to avoid handler preemption over minutes. No such mechanism is identified in the current I2S1 interface | Architectural investigation only; not feasible without ownership and timing-contract changes. |
| **F. Mask/suppress level-4 handler around launch or raise its competitor** | Low implementation, high risk | Violates the current WDT-3.15 integration rule; if both cores livelock while masked, recovery depends on reset; do not disable workaround or widen critical sections | Would likely remove the observed overshoots, but risks hangs and is not acceptable under current safety policy | Reject under current constraints; would require explicit errata/safety review, not a quick fix. |
| **G. APP throttling/backpressure only** | Medium; already have BOUNDED diagnostic | Preserves guards | Tested 100 ms pauses still failed Handoff; handler is periodic regardless of APP bandwidth | Not a fix for this failure class. |
| **H. Move spin wait to APP core / IPC / scheduler** | High | Adds cross-core handoff, cache/livelock exposure and scheduling latency; no timing guarantee; violates no-scheduler-on-critical-path direction | Likely adds jitter rather than removes it | Reject. |
| **I. Change slot cadence/block duration/filler** | Medium-high but prohibited | Changes panel line/seam timing and exposure; no waveform/clock changes allowed without optical validation | Could change the gap size, not remove interrupt preemption; moving target later only increases wait | Reject. |

## 5. Recommendation

1. Do not redesign the transport or widen a guard yet. Add the minimal
   diagnostic capture from option A to establish per-failure preemption
   timing and, with explicit authorization, an APP-off/dormant-handler control.
2. Ask for an explicit design decision on option B: whether the legacy 10 us
   spin cap is intentionally stricter than the documented 20 us launch
   lateness. If accepted, it is a small, auditable policy unification, but it
   must still be treated as a guard change, tested over the required multiple
   fresh boots/minutes, and must retain the >20 us fail-closed behavior.
3. If sustained operation must also tolerate the documented up-to-50 us
   handler join stalls, option B is insufficient; that requires either a
   hardware-paced launch/transport design (option E) or a carefully reviewed
   change to the workaround/interrupt architecture (option F), neither of
   which is currently authorized or demonstrated.
4. Keep `#124`, `#103` and `#108` open; LowHigh multicore remains unqualified,
   no powered test is claimed, and `RENDER`/`STRESS` remain negative controls.
