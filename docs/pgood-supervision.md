# Expander ownership and PGOOD interrupt-shadow supervision

Status: implementation verified on device for normal-path logic-only and
powered refreshes (exact `b4c27ce`; see
[device evidence](evidence/pgood-irq/README.md)). No controlled INT/PGOOD
pulse, safe-fixture fault injection, ACK-race or fault-latency hardware
validation has been run. No hardware interlock is assumed or implemented.
The original #66 proposal is preserved
in [archive/pgood-supervision-pr66.md](archive/pgood-supervision-pr66.md);
the electrical and performance audit is in
[archive/power-performance-audit.md](archive/power-performance-audit.md) and
the #65 operator evidence in
[archive/pr65-pgood-shadow-evidence.md](archive/pr65-pgood-shadow-evidence.md).

## Scope and invariants

The implementation carries the #65/#66 material forward on `main` and adds
an initial IRQ shadow without removing any existing check:

- One controller-owned `Expander<I>` serializes every board-bus transaction
  and tracks PCAL6416A register state as desired / confirmed / observed.
- All existing ramp, frame-boundary PMIC/expander checks, six-transaction
  SPV transitions, 500 ms discharge dwell, 16 MHz CL, waveform, timing
  guards and deadlines are retained.
- IRQ shadow is selected once before any power-up from the optional
  `BoardResources.pgood_interrupt` tokens (`IO_MUX` + `GPIO34`, JP6 default).
  Omitting them leaves GPIO34 and the shared GPIO interrupt dispatcher with
  the application and selects the existing polled path.
- When selected, supervision arms after verified stable bias and before OE,
  fails closed on any unexplained event or uncertainty, and disarms with
  configuration restore before shutdown and ordinary recovery snapshots.
- The public API still exposes no raw bus, GPIO or power operations.

## Exclusive PCAL6416A owner

`power::expander::Expander<I>` is constructed once inside the power
controller and is the only path to the shared board bus. Every transaction:

- records `desired` when a full-byte write succeeds;
- records `observed` for every successful read byte and `confirmed` for the
  readback (or fresh observation);
- flags uncertainty when a read differs from a pending desired byte;
- invalidates confirmed/observed state on any failed bus transaction,
  because a failed write may already have taken effect;
- clears all register state on controller cleanup/fault invalidation.

`masked_update` always reads the current byte from the device, computes the
owned-bit change, writes only when it differs, and reads the full byte back.
Every change preserves unrelated bits. No caller writes from cached state
or assumes read-modify-write is atomic. A verified full audit calls
`mark_verified`; the next uncertain operation invalidates again.

### Verified-session SPV plan

`SpvPlan` stores precomputed full output bytes for SPV high and low. It can
only be opened when the owner has no uncertain state and has confirmed
output port-0/port-1 readbacks matching the controlled full-output display
state. The controller clears it on fault/cleanup and refuses SPV writes when
no plan exists. The production transition remains the validated
six-transaction path; the precomputed value is not substituted into the
write path.

## IRQ shadow register and MCU ownership

Owned PCAL6416A bits for P0.7 (mask 0x80 only; all other bits preserved):

| Register | Address | Armed shadow state |
| --- | --- | --- |
| Input port 0 | 0x00 | Read acknowledges input interrupts; read-to-clear evidence retained before/after |
| Output port 0 | 0x02 | Existing display controls; unrelated bits preserved |
| Polarity inversion 0 | 0x04 | P0.7 normal (0) |
| Direction 0 | 0x06 | P0.7 input (1) |
| Input latch 0 | 0x44 | P0.7 latch enabled (1) only while armed |
| Pull enable 0 | 0x46 | Existing qualified P0.7 pull-up (1) |
| Pull select 0 | 0x48 | P0.7 select (1) |
| Interrupt mask 0 | 0x4a | P0.7 unmasked (0) only while armed |
| Interrupt status 0 | 0x4c | Read-only; any unmasked status is conservatively an abort |

Unarmed configuration requires latch=0, mask bit=1, pull qualified,
direction input, no display latch/polarity inversions. `Snapshot::
observation_armed` permits exactly the owned P0.7 latch bit in a verified
armed session; ordinary snapshots retain the original stricter invariant.
No other display latch or polarity inversion is permitted.

Target line ownership (`power::supervision_irq`) consumes the optional
`IO_MUX` and `GPIO34` tokens, installs one shared GPIO interrupt handler and
configures GPIO34 as an input with no internal pull (board R48/JP6 supplies
the external pull-up on INT). The handler is IRAM-resident, performs no I2C
and no locks, checks only the owned GPIO34 status bit in `GPIO_STATUS1`, makes
one bounded compare-exchange attempt to update a saturating sticky count,
records the first-edge CCOUNT, and clears only the GPIO34 W1TC bit. A sticky
saturated or contended count remains non-zero. The line observation exposes
level high/low, hardware pending, sticky count, first-edge cycles and current
cycles. Only the BSP-owned P0.7 edge is armed; any line assertion is an
abort even if another expander source is unmasked (shared-source event).
Only one GPIO interrupt dispatcher can be registered; the token transfer is
explicit and omitting the tokens preserves polling and the application's
dispatcher.

## Lifecycle sequence

1. **Mode selection before bias.** `BoardResources.pgood_interrupt` selects
   IRQ shadow or polled mode during board initialization. No mid-session
   switch or silent fallback occurs.
2. **Pre-arm (after stable bias, before OE).** Read an armed-safe unarmed
   configuration view, observe line/status before any input ACK, require
   line high, no pending/sticky, status zero, PGOOD input high, no latch,
   masked PGOOD, qualified pull and input direction. Any event, low line or
   uncertain read aborts.
3. **Arm.** Masked latch write (set P0.7) then masked mask write (clear
   P0.7), each with fresh read/readback. Recheck line/status; enable MCU
   listening with stale status cleared only in this controlled disarmed
   stage; run a full monitored checkpoint; publish armed state. Any failure
   restores mask/latch unarmed, disarms the line and reports primary plus
   restore outcomes.
4. **OE activation.** Monitored bias/output checks bracket the OE write;
   unrelated bits are preserved. Arm data is published only before this
   step.
5. **Armed checkpoints.** Every frame-boundary check is still performed:
   full PMIC PG/ENABLE/INT1/2 reads plus a monitored expander snapshot that
   validates output, direction, polarity, latch, mask, pull, current line,
   sticky flag, status and input. SPV transitions use the baseline
   six-transaction path in polled mode and a monitored variant in IRQ mode:
   line check before/after and central monitored input reads (status before,
   ACK input, status and line after) before and after the write.
6. **Transport checkpoints.** `optical_run_rows` receives a cheap callback
   that checks GPIO34 level/pending/sticky without I2C at image block
   handoffs, after launch, and every 64 completion-poll iterations. A `true`
   result stops new work and returns a transport supervision error; cleanup
   suppresses outputs, stops/detaches DMA with ownership retained on
   uncertainty and shuts down. No callback runs inside the paced fill or
   changes waveform/timing constants.
7. **Finish/cleanup.** The final frame's post-frame check remains the final
   full live audit; a cheap line/sticky check runs immediately before
   cleanup. Cleanup order: suppress OE/GMODE using a minimal cleanup-trust
   check (display controls still outputs, no display latch/polarity inversion;
   PGOOD latch/input state is deliberately ignored so an armed or partially
   configured monitor cannot delay urgent suppression, while POR/unknown
   configs still refuse writes; a failed cleanup status read is recorded as
   an event plus a retained cleanup error so urgent suppression/shutdown can
   continue while `verified` stays false), mask P0.7 then clear the P0.7
   latch with readback and verify unarmed configuration while MCU edge
   capture remains active, retain the final pending/sticky/line evidence,
   then unlisten/clear the MCU line, quiesce transport, ordered
   recovery/shutdown. Events before
   or during disarming are retained; any event, failed disarm restore or
   failed audit prevents refresh success. Recovery still attempts shutdown
   after a failed suppression; a failed disarm leaves ordinary snapshots
   untrusted and therefore fail-closed rather than masking config uncertainty.

## Status/input ACK race and POR handling

PCAL6416A input reads acknowledge latched interrupts; the NXP datasheet
documents an ACK/NACK edge where a short event can be missed. The design
cannot eliminate that hardware window; it fails closed and retains evidence:

- Status pair is read before input ACK. A non-zero status or line/sticky
  event aborts without reading input, preserving read-to-clear evidence.
- A successful read captures returned input, then re-reads status and line;
  any event/status/line change during or after the read fails closed.
- The first event evidence (phase, line before/after, status before/after,
  input, latch/mask bytes) is latched and never overwritten by later reads;
  a second read cannot erase a first captured event.
- POR resets expander configuration (latch/pull/mask/direction/output).
  Armed checkpoints require latch=1, mask bit=0, pull qualified, direction
  input, no inversion and expected controls, so POR is detected; SPV pre-read
  catches POR output/direction changes before the baseline write. Cached
  write-only comparison shows why it is not adopted: it can overwrite POR or
  stale configuration and report success from its own post-write sync.

## Fault matrix and coverage comparison

Host-injected at transaction boundaries in
`src/power/supervision/tests.rs` and lifecycle mocks:

| Fault / race | Detection and containment | Host evidence |
| --- | --- | --- |
| POR / reset during armed session | Monitored checkpoint rejects latch/mask/pull/direction/output; no healthy return | `checkpoint_validates_armed_configuration...`, SPV matrix |
| Stale pending status, low line, sticky flag at arm | Pre-arm/arm check aborts before any expander write; restores unarmed state | `arm_rejects_stale_state...` |
| PGOOD drop before/at/after input ACK | Line/sticky/status before and after input; first evidence retained; no input read before aborted pre-check | `event_before_input_ack...`, `event_during_input_ack...` |
| Event during arm after unmask | Recheck before MCU listen and post-arm checkpoint; disarms and restores unarmed config; host injection covers every transaction through the full arm sequence | `event_during_arm_after_unmask...`, arm failure at every transaction |
| I2C failure on every arm/checkpoint/disarm transaction | Fail closed; uncertain writes invalidate owner state; disarm attempts every restore and retains errors; verified shutdown requires restored config and status reads | `arm_bus_failure...`, `checkpoint_rejects...`, `disarm_attempts...` |
| Output/direction/input mismatch, unqualified pull, other latch/polarity bits | Armed config validation and controls match; `observation_armed` permits only owned PGOOD latch | `checkpoint_validates...`, `arm_rejects...` |
| Shared-source / unexpected IRQ | Any line edge/status aborts; no attribution without proven dispatcher | event tests plus line event check tests |
| Event during scan/frame/transport | Post-frame checkpoint or transport callback fails; cleanup suppresses, disarms and attempts shutdown; no success | `supervised_event_during_scan...`, `supervised_transport_event_aborts_rows_contains_and_blocks_reuse` |
| Concurrent unrelated output change during SPV | Changes before the fresh output read are preserved; changes inside the read-to-write window are overwritten even by baseline; guarded rejects pre-read mismatch; write-only stale plan overwrites | `cached_write_overwrites_concurrent_change...`, `spv_fault_matrix...` |
| Disarm restore/write uncertainty | Both mask and latch restore attempted with readback; failed verification prevents `verified`/refresh success | `disarm_attempts...` |
| Polled mode / missing tokens | No bus access by supervisor; existing checks unchanged | `polled_supervision_never_touches_bus`, lifecycle polled tests |

### Six-transaction baseline versus cached SPV candidates (host comparison)

| Variant | Transactions | POR/direction/input pre-state | PGOOD drop at boundaries | Concurrent unrelated change | Result |
| --- | ---: | --- | --- | --- | --- |
| Baseline six-transaction | 6 | Output/direction/input pre-read and output/input post-read. Catches faults present at the first pre-read; faults injected after the corresponding read (e.g. POR at offsets 3–4, direction/input mismatch after their reads) escape this transition and rely on the retained frame checkpoint | Caught at every boundary | Preserved if present before the fresh output read; a concurrent change between that read and the write is overwritten by the transition | Production path retained |
| Cached guarded (pre-read verifies plan, write, post output read, no post input read) | 5 | Pre-read rejects POR/mismatched output/direction/input present at its read (POR offsets 1, 2, 5); post-read faults at offsets 3–4 escape to the frame checkpoint | Escapes at write/final-output-read boundaries (offsets 4–5) | Detected before write as full-byte mismatch; a race after that read can still overwrite | Not adopted |
| Cached write-only (write plan, output readback, input readback) | 3 | Can report success over POR at offset 1 and mismatched direction/input because it never pre-reads them | Caught at its 3 boundaries | Overwrites intervening unrelated change before its write | Not adopted |

`spv_fault_matrix_at_every_transaction_boundary` injects POR, stale latch,
mismatched direction/input and concurrent output changes at every transaction
boundary of all three variants, in addition to the per-boundary I2C failure
and PGOOD-drop loops. This matches #87's requirement to compare conservative
cached variants rather than assume cached writes are atomic. Even the
baseline read-to-write window is not atomic, so the retained full
frame-boundary audits remain essential; stale latch/pull/mask configuration
passes all SPV variants until the frame checkpoint. Removing audits or
adopting a cached write path is not authorized by this work, and the
unqualified #56 five-transaction proposal remains unmerged.

## Measurement and validation gates

Normal-path device verification on exact `b4c27ce` passed: fresh-boot logic
checks normal/invert, three same-boot diagnostics powered refreshes
(`mode_irq: true`, zero events, 125 checkpoints, 232 monitored input checks,
48,354 line checks per session, verified shutdown) and ordinary normal/
invert refreshes. Observed full-refresh overhead versus prior `a7e70e3` was
+122.5 ms diagnostics / +131.6 ms ordinary (separate builds/runs; includes
the IRQ shadow and code changes). See
[evidence/pgood-irq](evidence/pgood-irq/README.md).

Host-only and normal-path device checks are not complete hardware evidence.
Diagnostics `ExplicitRefreshReport.supervision` reports mode, arm/disarm
counts, checkpoint/input/line-check counts and event counts; `LineObservation`
records first-edge and observation CCOUNTs, and failure evidence retains
them. These fields support, but do not replace, staged device measurement:

1. Host green CI on the exact head plus target debug/release builds.
2. Detached logic-only/safe fixture (no panel bias/OE): verify GPIO34/JP6
   pull-up level and controlled INT pulse capture, latch/status ACK behavior,
   sticky saturation/clear, arm failure restore and DMA/idle coexistence;
   measure ISR-to-flag, flag-to-checkpoint and arm/checkpoint overhead.
   Do not claim actual PMIC protection events from a simulated line.
3. Separately authorized bias then powered regression with all existing
   checks retained: compare polled versus IRQ diagnostics profiles, verify
   event abort/ordered shutdown on safe fixture-only faults and record
   exact source/ELF/lock hashes, timing overhead and margin. Long-run and
   interrupt/cache contention tests follow.
4. Only after evidence and review, evaluate reducing any polling/check
   frequency. Until then all full audits, frame checks, SPV checks and
   shutdown dwell stay unchanged. No deliberate powered-panel brownout is
   authorized.
