# Cancellation-safe async display API (issue #88, step 3)

Date: 2026-12-21. This is the runtime-independent, allocation-free target API
that drives the existing synchronous explicit scan engine and the shared
resumable ramp/shutdown machines through a long-lived worker and bounded
client/handle storage. It adds no executor, allocator or runtime crate
dependency to the BSP. The opt-in Embassy example supplies the first thin
timer/clock adapter.

## Scope and guarantees

- `DisplayWorker` owns the exclusive `Controller` (board hardware) after
  `Inkplate5V2::initialize()` has returned Idle. Construction consumes the
  board on success; rejection returns `WorkerRejected` carrying the original
  board/state so a faulted board retains its hardware owner for explicit
  blocking recovery. Initialization itself remains the existing blocking API.
- A refresh command transfers exclusive ownership of a static PSRAM
  `Framebuffer<'static>` into the worker. The worker treats it as immutable
  active image storage from accepted submission through verified safe
  completion or terminal fault cleanup, and returns it only in the terminal
  `Completion`. There is no whole-frame copy and no allocator.
- Waiting for completion is distinct from owning/executing the operation.
  The worker executes the operation independently of any waiter future.
  Dropping a request waiter, timeout/select future, client or consumer never
  cancels the operation, skips cleanup, or releases the framebuffer/hardware
  early.
- One operation slot is shared across the command, active operation and
  unclaimed completion. It is bounded by design: `submit_refresh` returns
  Busy with the framebuffer back when a command, operation or unclaimed
  completion occupies it (see `MAX_OUTSTANDING_OPERATIONS`/the single-slot
  contract). The four-entry event ring is bounded; overflow drops the oldest
  event and increments a counter. Completions and frames are retained until
  taken, so worker safety progress never waits for a consumer or event queue.
- Operation identity is a wrapping monotonic `OperationId` allocated on
  submission; stale/mismatched IDs never satisfy another operation's waiter.
  Completion and event futures use bounded four-slot tokenized waiter
  registries (`MAX_CONCURRENT_WAITERS`): overlapping waiters keep independent
  wakers, dropped futures unregister their slot, all registered waiters are
  woken on state change, and a fifth overlapping waiter returns
  `WaitError::TooManyWaiters` instead of hanging.
- Event-ring overflow and late service are explicit: terminal events can be
  dropped from the ring under overflow while the completion/frame remains
  available through `wait_completion`, `try_take_completion`, and status.
- `Ready` is emitted only after verified digital shutdown, clean final
  audit/monitor result and session end. `ScanComplete` is an event/phase when
  the scan frames finish, not a safe-release signal. `Fault` carries
  `containment_verified` and latches sticky fault status. A reset, timer
  expiry or scan completion alone never reports safe release. Terminal
  failures and recovery reports are retained as a bounded 2,048-byte
  allocation-free `FailureReport` (UTF-8 Debug text, `is_truncated()`) in
  `Completion::diagnostic_report()`, preserving frame/phase, transport/I2C,
  supervision and cleanup details instead of collapsing them to a boolean.
- There is no overlapping refresh and no automatic retry. After a fault,
  refresh submissions return Faulted with the frame returned; explicit
  `submit_recover` requests another containment pass (using the same resumable
  recovery waits) and never rearms the board. The sticky fault remains; each
  recovery attempt replaces `containment_verified` with that attempt's result
  (so stale evidence cannot mask a newly unverified attempt) and emits
  `Recovered` with its retained cleanup report.
- `cancel(id)` is accepted only while the command is still queued and has not
  been started by the worker: it removes the command, returns the framebuffer,
  and publishes `Cancelled`/`Cancelled` completion. Cancellation of an active
  operation is safely rejected with `AbortError::UnsupportedPhase(phase)` for
  every active phase (power-up, ramp, scan/scan-complete, shutdown, fault
  cleanup, recovery). Scan itself has no await point; cleanup/safety progress
  is never cancellable.

## Worker lifetime and shutdown limits

`DisplayWorker::run(&mut wait, &clock).await` never returns normally; it must
be kept polled by a long-lived task/future on the application's executor. An
abandoned executor stops making progress and is not claimed to run the
operation or cleanup. Rust `Drop` cannot await shutdown and does not power the
panel down; dropping a worker while energized or faulted is an application
bug. Shut down or await a terminal Ready/Fault completion from the serviceable
worker before dropping it, and keep the worker/task alive through fault
containment. A worker that is merely idle may be dropped only after board
initialization was verified and no operation is active.

No lock is held across hardware I/O, timers or `.await`. `DisplayShared` uses
a short atomic spin lock so a static shared object can be referenced by the
worker task and clients without an allocator; interrupts must not use this
lock. Waker clone, replacement/drop and wake callbacks run outside the
lock. Phase status is published by a separate single-writer atomic at the
actual synchronous phase boundary without acquiring the shared-state lock
or waking arbitrary executor code during scan entry. ScanComplete event
publication uses a nonblocking lock attempt; if the peer holds the lock,
the worker retains the event and publishes it before the terminal event
after cleanup, rather than delaying containment. Terminal completions
remain retained as before. Early ScanComplete notification is best-effort
under contention, never a safe-release signal.
Single-core cooperative operation remains the supported contract. The
#90 cross-thread tests are host-only and do not establish ESP32 cache
visibility, scheduling or timing guarantees. In particular the spin
lock is not suitable for preemptive same-core callers that can suspend
the lock holder; a dedicated-core candidate must exclude those callers.

## What yields and what stays synchronous

The worker yields to the supplied `DisplayWait` async timer only at the
qualified resumable power-lifecycle waits: ramp poll/settle/bias verify,
containment panel/VCOM gaps, discharge polling, the 500 ms discharge settle,
and the 50 ms sleep guard. The essential 500+50 ms shutdown waits are 550 ms
(about 24% of the #99 full-refresh baseline); the recorded validation path
requested 654 ms including poll/containment/ramp waits (28.6%), and the
independent heartbeat advanced 7 intervals while scanning still blocked
~1.51 s. This is CPU time made available, not a promised wall-time speedup.

The SPV/CKV scan, DMA refill, link handoff, frame loop and final audit remain
synchronous and deterministic in one worker poll. Other cooperative tasks on
the same executor/core are blocked for approximately the scan interval
(~1.5 s); an `async fn` alone does not create scan concurrency (follow-up #90).
Short initialization and logic-enable waits (5 ms wake, 1 ms logic settle)
remain synchronous `DelayNs` calls in the supplied wait driver. Late wake is
checked against the absolute ramp/discharge deadlines; fixed dwells still run
their fresh post-wait checks before proceeding. Clock regression/rollover
fails closed in deadline-bound stages.

## API examples

### Blocking API (unchanged)

```rust,ignore
let mut board = Inkplate5V2::new(resources);
board.initialize()?;
let mut fb = Framebuffer::new(psram_bytes)?;
board.display().refresh(fb.as_frame())?; // verified shutdown -> Idle
board.display().recover();               // explicit containment; never rearms
```

### Runtime-independent async worker

```rust,ignore
static DISPLAY: DisplayShared = DisplayShared::new();

let client = DisplayClient::new(&DISPLAY);
let worker = DisplayWorker::new(board, &DISPLAY)?;

// In a long-lived task/future (the adapter implements both traits):
//   worker.run(&mut wait_driver, &clock).await;

let fb: Framebuffer<'static> = Framebuffer::new(psram_bytes)?;
let id = client.submit_refresh(fb).expect("idle");
match client.wait_completion(id).await? {
    completion => {
        let summary = completion.summary(); // Some(RefreshSummary) on Ready
        let report = completion.diagnostic_report(); // bounded failure/cleanup detail
        let (_, outcome, frame) = completion.into_parts();
        // outcome == Ready => verified shutdown/Idle; frame returns ownership.
        // summary has phase/timing, producer margins and transaction counts.
        // outcome == Fault { containment_verified } => sticky fault; no retry;
        // diagnostic_report retains bounded primary/cleanup/recovery evidence.
    }
}
```

The example's adapter is thin: `DisplayWait` extends `embedded_hal::delay::DelayNs`
and adds `async fn wait(&mut self, request: WaitRequest)`; `DisplayClock`
provides `now_us`/`now_ms` from `&self`. On Embassy,
`EmbassyWait::wait` awaits `embassy_time::Timer::after(Duration::from_millis(
request.milliseconds.into()))`, while `delay_ns` delegates the short
synchronous waits to `esp_hal::delay::Delay`; `SystemClock` reads the HAL
monotonic clock. The reference example also records per-`WaitPhase` counts,
requested milliseconds and maximum timer lateness and runs an independent
100 ms heartbeat task.

### Submission, cancellation, events and recovery

```rust,ignore
let id = client.submit_refresh(fb)?;         // moves frame ownership
let queued = client.status();                // Busy { id, phase: Queued } or active/idle/faulted
let frame = client.cancel(id)?.expect("frame"); // Ok only before worker start
// Active cancel returns Err(AbortError::UnsupportedPhase(phase)); cleanup continues.

while let Some(event) = client.try_next_event() {
    // ScanComplete{id} is not Ready. Ready{id} means verified shutdown.
    // Fault{id, containment_verified} is terminal/latching.
}
let completion = client.try_take_completion(id); // late service after waiter drop
// If Faulted, explicit recovery only (never rearms; sticky Fault stays):
let rid = client.submit_recover()?;
let _ = client.wait_completion(rid).await?; // Recovered { containment_verified }
```

`Completion::summary()` returns an allocation-free `RefreshSummary` on `Ready`
(phase wall times, scan cadence/margins, producer/IRQ late/handoff and
transaction counts) for measurement without affecting safety. `wait_completion(id).await` retains a dropped waiter's result for a later
waiter or `try_take_completion`; if the ID is unknown/expired it returns
`WaitError::Expired`. `wait_event().await` observes queued events and does not
consume frames or completions. `dropped_events()` and `busy_rejects()` expose
the bounded-ring/admission counters.

### Polling-only notification policy (experimental #90)

`DisplayShared::new_polling()` preserves the same command, event and retained
completion slots but never clones, registers or invokes executor wakers on
either side. The owner explicitly polls its worker even while idle. The
client uses `status()`, `try_take_completion(id)` and `try_next_event()`;
both async waiter futures fail immediately with `WaitError::PollingOnly`
without consuming a ready result. An APP-only Embassy executor can await its
own timer between these synchronous polls without giving PRO an Embassy
waker. The ordinary `DisplayShared::new()` and existing Embassy example
retain the original notification behavior. This is a notification policy,
not qualification of shared PSRAM, scheduling or display timing.

## Validation and limitations

Host tests with a manual fake clock/wait driver and the lifecycle mocks cover:
successful refresh and exact wait-phase sequence; blocking-vs-async wait
equivalence; Busy/backpressure with frame return; event-ring overflow with
progress; queued cancel/frame reuse; active abort rejection at waits; waiter
drop before start and at each shutdown wait; late discharge wake failing
closed without `Ready`; fault cleanup without a consumer, unverified
containment with fault injection, sticky fault/recovery; and late completion
service; and overlapping waiter/drop/saturation behavior. All 172 library + 8 integration host tests pass in both feature
configurations.

Limits: single-core only; no multicore/APP-core/Wi-Fi qualification; no
background scan concurrency; initialization and short startup waits remain
synchronous; no partial refresh; no new waveform/timing/guard changes; no
claim of measured optical or analog behavior. Physical electrical/fault-response gates
remain #85/#86 and powered device runs require the staged exact-ELF procedure
and operator authorization. Device evidence for this step is recorded in the
[evidence record](evidence/async-display/README.md): exact ELFs from source
`53484bc` passed panel-off blocking diagnostics and powered async
normal/invert/repeat with verified shutdown/Idle, 1,592 us max refill,
250 us min margin and 654 ms wait availability. PR #105 merged at
`b0e7d27` with final-head and post-merge CI green. On 2026-12-21 the
operator reported that the device still looks good; no new ELF hash or
separate optical measurement accompanied that report. A powered regression
of the final refactored blocking ELF remains unrecorded; track with #86.
Multicore qualification is #103; background scan concurrency is #90.
