# Architecture

Status: current single-board driver (2026-12-20). The explicit 16-bit I2S1
DMA full-grayscale refresh is the only supported display path; the native
8-bit transport and experiment surfaces were retired in the consolidated
integration tree. Historical rationale is in [HISTORY.md](../HISTORY.md) and
[archive](archive.md).

## Boundaries

- `Inkplate5V2` owns the display board I2C0/expander/PMIC, I2S1/DMA
  peripheral guards and all display pads. The application retains unused
  peripherals, initializes caller-owned PSRAM through the HAL using the typed
  `PsramProfile` helper, allocates the PSRAM framebuffer, owns `CPU_CTRL` and
  supervises watchdog/reset. The BSP verifies the applied Normal PSRAM
  readback once before initialization and never writes shared clock or sizing
  registers; the verified profile fixes the image cadence for the session and
  is not switched under bias or at runtime. `TIMG0` remains the HAL LACT
  monotonic timer.
  The application must not use the `TIMG1` watchdog when the selected HAL's
  cache-livelock workaround can run (PSRAM mapped and APP core running); the
  demo uses the independent RTC WDT instead.
- One internal I2C owner (400 kHz) and one expander/PMIC state machine; no
  raw bus, release or power API is public. `Expander<I>` serializes every
  bus transaction and tracks desired/confirmed/observed register state,
  invalidating on uncertain writes or faults; masked updates always read
  fresh and read back. Supplying the optional GPIO34/IO_MUX tokens selects the
  supported simple IRQ-supervised cached-SPV scan policy before bias;
  omitting them keeps the validated polled path. The recorded IRQ shadow,
  fixture and A/B surfaces remain diagnostics/archived comparisons, not the
  normal shipping default.
- `Framebuffer`/`Frame` are portable borrowed image views with no allocator.
- Blocking full refresh only: no partial refresh, async scan engine, other panels
  or generic transport abstraction. The opt-in `embassy` feature/example
  demonstrates a single-core Embassy runtime around the unchanged synchronous
  driver; the default BSP, blocking demo and core refresh path remain
  runtime-independent. Shutdown/containment and bias-ramp waits are factored
  into shared allocation-free resumable machines (`resume.rs`); the current
  public drivers use their blocking loops, while a host event driver and the
  future async adapter can honor the same wait points without duplicating the
  lifecycle. Scan/SPV/CKV/DMA/IRQ timing stays synchronous. `diagnostics` is an
  opt-in build surface, not a second driver.

## Timer, watchdog and interrupt ownership

| Resource | Owner | Notes |
| --- | --- | --- |
| TIMG0 / LACT | HAL monotonic timer | Backs `Instant`; not claimed by the BSP, demo or Embassy example. |
| TIMG1 timer0 | Embassy example (`embassy` feature) | Single-core esp-rtos scheduler/time-driver alarm, created once before PSRAM/APP-core start; timer1 and WDT unused; not claimed by the default BSP or blocking demo. |
| TIMG1 WDT stage 0 + CPU interrupt 24 | esp-hal 1.3.0 cache-livelock workaround | Active only while PSRAM is mapped and the APP core runs; 20 ms level-4 interrupt. The application must not use the TIMG1 watchdog in that mode. |
| RTC WDT | Application reset supervisor | Demo uses 30 s stage-0 `ResetSystem`, fed only at idle command boundaries. A reset is not proof of panel power-down. |
| FROM_CPU_INTR0 / FROM_CPU_INTR1 | esp-hal IPC + esp-rtos context switching | Reserved on Xtensa by esp-hal 1.3.0; the Embassy example uses the thread-mode executor only and never constructs an interrupt-mode executor. |
| GPIO34 / IO_MUX | BSP only when optional IRQ tokens are supplied | One HAL GPIO dispatcher at default priority 1 (CPU interrupt 1), not level-4 interrupt 24; IRAM sticky ISR clears only the owned status bit. The Embassy example's TIMG1 timer0 tick shares the HAL priority-1 dispatcher. |
| CPU_CTRL / PSRAM | Application | The BSP never starts or parks a core; it verifies the HAL-applied Normal clock/mapping readback and only borrows the framebuffer region. |
| I2C0, expander, PMIC | BSP | One serialized owner and checked power lifecycle. |
| I2S1 + DMA_I2S1 + display pads | BSP | HAL clock guards retained; register access isolated in the private transport. |

## Modules

```
src/
  lib.rs             public exports; feature gating
  framebuffer.rs     Gray4 image views + embedded-graphics target
  resources.rs       typed board peripheral tokens
  board.rs           Initialize/Display/refresh/recover/state; diagnostics hooks
  waveform/          MIT-derived waveform table + positioned pair tables
  scanline.rs        row bit reversal + test reference packer
  explicit_frame.rs  row stream format, uniform/image plan, LUT4 fill
    cadence.rs       paced slots, progress watchdog, timing bounds
    word.rs          positioned LUT4 kernel/tables
  refresh_plan.rs    48 cleaning + 9 image + 1 park fixed plan
  timing.rs          vertical-start/row/settle step sequences
  dma_poll.rs        bounded DMA idle/EOF polling with finite cap
  power.rs           expander snapshot/observation/latch policy
    pgood.rs, cold_start.rs, standby.rs, logic.rs, bias.rs,
    containment.rs, discharge.rs, recovery.rs
    expander.rs      exclusive PCAL6416A owner, register state, SPV plans
    supervision.rs   portable PGOOD monitor state machine/ACK/race handling
    supervision_irq.rs  target GPIO34 line + bounded IRAM sticky ISR
    lifecycle.rs     controller state, preparation, cleanup/recovery
    lifecycle/optical.rs  explicit refresh orchestration + diagnostics
    resume.rs        shared wait phase/request/Step types
    containment.rs / bias.rs / discharge.rs / recovery.rs
                     resumable shutdown, settle/discharge and ramp machines
                     with blocking drivers preserving the existing API
  transport.rs       DetachedScan/ScanSlot, persistent session DMA state
    transport/pins.rs       board GPIO routing, CKV GPIO/I2S handover
    transport/registers.rs  I2S1 profile, stop/verify, IRAM clock helper
    explicit.rs             static DMA storage, descriptor chains, profiles
    stream.rs / optical.rs  paced slots, LUT4 fill, powered frame engine
```

## Explicit refresh path

`Controller::initialize` verifies retained power/standby and prepares the
detached transport. `Display::refresh` invokes the explicit lifecycle:
logic supply/clock gate activation -> expander checks -> explicit I2S
profile -> 12-lane route -> persistent DMA claim -> pre-roll idle word ->
checked bias ramp -> qualified IRQ arm when tokens are supplied (input
latch/mask/pull, bounded sticky GPIO34 ISR, verified line/status/input) ->
OE activation -> 58 frames -> final full audit (IRQ path) -> suppress/disarm
with unarmed config restore -> ordered shutdown -> `optical_end_session` ->
Idle.

When IRQ resources are supplied, the normal supported policy arms only after
verified stable bias and before OE, builds a fresh verified SPV high/low plan,
writes one cached full-byte SPV transition per slice with bounded IRQ
line/pending/sticky checkpoints (no I2C in row-critical fill) and no
intermediate frame audits, then runs one final full lifecycle audit and
ordered disarm/shutdown. Any event, uncertain access, plan invalidation, POR/
config mismatch or disarm failure fails closed; first evidence/read-to-clear
state is retained. Omitting IRQ tokens runs the unchanged validated polled
checks/six-transaction SPV path. No in-scan heartbeat or additional routine
register reads are implemented (maintainer decision; residual detected-late
POR/non-PGOOD risk documented in [PGOOD supervision](pgood-supervision.md)).
The diagnostics `initialize_shadow_irq` comparison retains the slower shadow
only for evidence, not as the production default.

- **Persistent DMA storage:** HAL static cells initialize one arena and
  descriptor array once per boot. A global `CLAIMED` guard holds ownership;
  an active-session flag gates reuse only after verified stop/detach and
  shutdown. Any fault retains Faulted and storage; reset is required.
- **Frames:** The normal IRQ path runs 58 frames with 116 cached one-write
  SPV transitions and line/sticky checkpoints, no intermediate frame audits,
  then one final full audit before shutdown. The polled fallback verifies
  fresh before frame 0 and after every frame; that post-check covers the next
  frame's pre-state because no expander/PMIC write intervenes. Uniform frames
  submit one 720-row finite chain. Image frames use two alternating 24-row
  slots with a shared timing filler; the selected startup profile sets the
  image cadence: 80 MHz Normal PSRAM default uses the measured conservative
  60 us row target (576 extra pairs, 1440 us blocks on 1649 us slots) and
  explicit 40 MHz keeps the existing 79.625 us target (890 extra pairs,
  1911 us blocks on 2120 us slots), with the 209 us nominal slot gap and all
  absolute guards unchanged. Progress is descriptor advance (including to 0),
  with the 500 us stall bound; total EOF/TX idle/stop/final-EOF are required
  completion evidence. The first image phase pre-fills both slots before
  vertical start and skips block-0 refill; the IRAM-resident fill wrapper and
  word kernel keep post-draw PSRAM cache work outside the selected producer
  window while progress and early-EOF checks still run. The default profile
  is selected before initialization after HAL PSRAM startup/readback
  verification; the legacy infallible constructor keeps the 40 MHz schedule
  so existing 40 MHz callers do not silently acquire the faster cadence.
- **Vertical sequence:** GPIO CKV direct edges with shared-SPV transitions
  (one verified cached full-byte write per transition with IRQ line/sticky
  checkpoints on the normal path; six-transaction read/write/readback and
  full config checks at frame boundaries on the polled fallback), then
  checked switch of CKV from GPIO high to I2S DATA18 already high. Row stream
  uses 336 clocks (320 low SPH + 16 padding) and fixed LE tail. No waveform or
  row-timing changes.
- **Shutdown/faults:** suppression first, IRQ disarm/restore when armed, DMA
  stop/detach, ordered request/discharge/500 ms settle/ENABLE clear/PMIC
  sleep/clock gate, final snapshots. Recovery is explicit and never rearms.
  Primary and cleanup errors are retained.
- **Diagnostics:** `refresh_profiled` records phases after verified shutdown;
  `explicit_logic_check` performs a routed 30-block LUT4 frame with bias/OE/
  GMODE/SPV inactive and ends Faulted. The diagnostics-only counted variant
  accepts application-owned PCNT units through the HAL frozen read-only
  input route and validates exact per-block CL/SPH/LE/D0/D1 counts and refill
  distributions; its instrumentation/precomputation overhead is reported as
  diagnostic, not production cadence.

## Safety and verification

All hardware state is fail-closed: unknown controls/configuration are not
written; bounded I2C/DMA waits and finite poll caps apply; unverified
shutdown is not off; reset is not proof of power-down. PGOOD and PMIC checks
are digital, not rail-voltage measurements; the IRQ path is not a hardware
interlock. The 80 MHz profile's changed CKV-low dwell is not optically
qualified here; powered/optical qualification and #91 operating-profile
qualification remain separate gates. ## Async display ownership and wait points

The opt-in async display API is a runtime-independent worker/client layer over the same `Controller` and resumable power machines; it adds no executor, allocator or runtime dependency to the BSP. `DisplayWorker` owns the exclusive controller and is moved into a long-lived task or future that calls `run(&mut wait, &clock)`. `DisplayShared` holds a bounded single-operation command/completion slot and a four-entry event ring behind a short spin lock; `DisplayClient` submits, cancels queued work, polls status/events and awaits completions/frames. No lock is held across hardware I/O, timers or `.await`.

A refresh command transfers exclusive ownership of a static framebuffer into the worker; the worker treats it as immutable active image storage and returns it only in the terminal completion. Waiting is distinct from owning/executing: dropping a waiter future, client or consumer never cancels the operation, clears cleanup or releases the frame early. Event-ring overflow drops the oldest event and increments a counter; terminal completions and frames stay in the bounded completion slot, so worker safety progress never waits for a consumer. Submitting while a command, active operation or unclaimed completion occupies the slot returns Busy with the frame returned; there is no overlapping refresh or automatic retry. A Fault latches sticky fault status; `submit_recover` explicitly requests containment again (never rearms), and only verified shutdown plus clean final checks/session end yields `Ready`.

Wait points are the resumable ramp and shutdown waits only: ramp poll/settle/bias verify, containment gaps, discharge polling/settle and sleep guard. The worker awaits the supplied `DisplayWait` timer only between completed bus operations and never inside the scan engine: frame scanning and final audit are synchronous in one worker poll, preserving scan-time producer/IRQ timing and blocking other executor tasks for roughly the scan interval (~1.5 s). Initialization and logic-enable short waits remain synchronous `DelayNs` waits. Late wake is checked against absolute ramp/discharge deadlines; fixed dwells still run fresh post-wait checks. `ScanComplete` is an event/phase only, never a safe-release signal.

The maintainer/operator visually accepted the exact tested
`590b88d` optical normal path; final `3e5b475` API consolidation/ELF was
staged and powered-verified separately, and no powered-fault/analog
qualification is claimed. The accepted simple policy deliberately defers
non-PGOOD PMIC and expander POR/IRQ-mask faults to the final audit; no
heartbeat or further routine scan reads were added. The ED052TC4 XSTL hold
conflict is documented in [panel timing](panel-timing.md). Host tests cover
pure encoding/packing, power sequences, failure injection, SPV order, pacing
and session reuse; device evidence is in
[simple-IRQ evidence](evidence/simple-irq-scan/README.md),
[evidence/integration](evidence/integration/README.md) and
[HISTORY](../HISTORY.md).
