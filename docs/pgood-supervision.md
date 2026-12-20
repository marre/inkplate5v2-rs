# Expander ownership and PGOOD interrupt-shadow supervision

Status: implementation verified on device for normal-path logic-only and
powered refreshes (exact `b4c27ce`; see
[device evidence](evidence/pgood-irq/README.md)). The follow-up experiment
source `8f74f1a` added a panel-off P1.7/GPIO34 safe fixture and a controlled
same-ELF POLLED-vs-IRQ A/B; both passed on device (see
[fixture/A-B evidence](evidence/pgood-fixture-ab/README.md)). The simple IRQ
scan policy is now the supported normal BSP path when the application
explicitly supplies the optional IRQ resources (`Inkplate5V2::initialize`);
omitting them retains the validated polled path. The recorded shadow,
fixture and A/B comparisons remain diagnostics/archived evidence. The
operator visually accepted the exact tested source `590b88d` (evidence head
`708cd34`); the final consolidated `3e5b475` ELF differed in API-selection
code/layout and was staged/powered-verified separately on the authorized unit
(see [simple-IRQ evidence](evidence/simple-irq-scan/README.md)). The
maintainer accepted the documented deferred-fault coverage trade-off and
declined any in-scan heartbeat or further routine scan reads. No
asynchronous mid-DMA event stimulus, analog rail/pulse measurement or
powered-panel fault injection has been run; no hardware interlock is assumed
or implemented.
The original #66 proposal is preserved
in [archive/pgood-supervision-pr66.md](archive/pgood-supervision-pr66.md);
the electrical and performance audit is in
[archive/power-performance-audit.md](archive/power-performance-audit.md) and
the #65 operator evidence in
[archive/pr65-pgood-shadow-evidence.md](archive/pr65-pgood-shadow-evidence.md).

## Scope and invariants

The consolidated implementation carries the #65/#66 material forward on
`main` and supports the verified startup -> cached-SPV/IRQ-supervised scan ->
verified final audit/shutdown policy as the normal IRQ path:

- One controller-owned `Expander<I>` serializes every board-bus transaction
  and tracks PCAL6416A register state as desired / confirmed / observed.
- The normal IRQ path keeps verified ramp, arm-before-OE, the fresh verified
  SPV plan, bounded IRQ line/pending/sticky checkpoints, one final full
  monitored audit, ordered disarm/shutdown, 500 ms dwell, 16 MHz CL,
  waveform, 58-frame plan, timing guards and deadlines; it writes one cached
  full-byte SPV value per transition with no intermediate frame audits or
  healthy-path input ACKs.
- Supplying `BoardResources.pgood_interrupt` (`IO_MUX` + `GPIO34`, JP6
  default) selects that simple IRQ path once before any power-up. Omitting
  the tokens leaves GPIO34 and the shared GPIO interrupt dispatcher with the
  application and selects the validated polled path (existing frame-boundary
  checks and six-transaction SPV transitions). No mode switches under bias.
- The recorded IRQ-shadow comparison, P1.7 fixture and A/B surfaces remain
  diagnostics/archived evidence (`initialize_shadow_irq`/`INIT SHADOW`,
  `ARM PGOOD FIXTURE`), not the normal shipping default.
- Supervision arms after verified stable bias and before OE, fails closed on
  any unexplained event or uncertainty, and disarms with configuration
  restore before shutdown and ordinary recovery snapshots.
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
state. The controller clears it on fault/cleanup/event and refuses SPV writes
when no plan exists. The normal IRQ path writes the verified cached byte once
per transition with line/sticky checkpoints; the polled fallback retains the
validated six-transaction path; the recorded shadow comparison uses its
diagnostic monitored transition.

## IRQ register and MCU ownership

Owned PCAL6416A bits for P0.7 (mask 0x80 only; all other bits preserved):

| Register | Address | Armed IRQ state |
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
   the normal simple IRQ path (or retained polled path when omitted) during
   board initialization; diagnostics may select the archived shadow
   comparison. No mid-session switch or silent fallback occurs.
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
5. **Scan checkpoint policy.** The normal IRQ path writes one verified cached
   SPV full-byte value per transition (116 writes, 2/frame) with line/sticky
   checks before/after, uses the existing bounded transport checkpoints, and
   performs no intermediate frame audits or healthy-path input ACKs. The
   validated polled fallback keeps full frame-boundary PMIC/expander checks
   and six-transaction SPV transitions; the archived shadow diagnostic retains
   its monitored frame/SPV checks for comparison evidence.
6. **Transport checkpoints.** `optical_run_rows` receives a cheap callback
   that checks GPIO34 level/pending/sticky without I2C at image block
   handoffs, after launch, and every 64 completion-poll iterations. A `true`
   result stops new work and returns a transport supervision error; cleanup
   suppresses outputs, stops/detaches DMA with ownership retained on
   uncertainty and shuts down. No callback runs inside the paced fill or
   changes waveform/timing constants.
7. **Finish/cleanup.** On the normal IRQ path one final full monitored audit
   runs after the last frame; the polled fallback's final frame post-check is
   its final full audit. A cheap line/sticky check runs immediately before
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

## Safe fixture and controlled A/B evidence (`8f74f1a`)

The focused experiment branch `experiment/87-irq-safe-fixture-ab` (source
`8f74f1a`, based on PR #95 head `8418b62`, superseding initial `5ba48f7`
after the Codex fixture error-retention fix and regression test) added a
diagnostics-only fixture and measurement surface without changing the
production refresh policy or removing any check:

- `ARM PGOOD FIXTURE` uses the unconnected expansion input P1.7 (GPB_7) and
  only its pull-select/pull-enable and interrupt-mask bits to generate short,
  electrically safe PCAL INT transitions through the production GPIO34
  handler. It runs in Idle with panel bias/OE/GMODE/SPV inactive, requires
  unarmed/prepared state and full masks, checks status before input ACK,
  exercises short-pulse sticky retention and mask-while-listening disarm,
  verifies full-byte/register and prepared-state restoration, and then runs a
  logic-only stage that exercises the production transport callback and
  cleanup with the retained sticky event. On success it ends Faulted with
  verified cleanup; errors retain the primary/restoration outcome and leave
  Faulted (reset required). It is unavailable when polled mode is selected,
  when armed, or outside Idle.
- The diagnostics demo accepts `INIT POLLED` or `INIT IRQ` before
  initialization (2,000 ms default IRQ). This is demo-only; the public API
  still selects once through `BoardResources.pgood_interrupt`, with no live
  mode switch or fallback. The diagnostics report gained per-phase I2C
  transaction counts and measured arm/disarm timing.

Device results on two fresh boots (exact diagnostics ELF
`7c621c09…`, lock `dfc1ea57…`, flash backup `3362e683…`):

- Both P1.7 low and high transitions read status `[0, 0x80]` before input,
  returned the expected input bit, read status `[0, 0]` after input ACK, and
  retained sticky count 1 while the line returned high. ISR CCOUNT
  edge-to-observe intervals were 40,032 cycles (~166.8 us) for low and 34,054
  cycles (~141.9 us) for high at 240 MHz; these start at handler entry and
  are not physical edge-to-pin latency. Software select-write-to-ACK
  intervals were 980/871 us (run 2: 980/870 us). Mask-while-listening,
  post-disarm sticky retention, transport abort/event observation and
  cleanup/restoration all passed; command duration was 619,421/619,422 us.
- Same-ELF POLLED vs IRQ A/B (fresh boot each, same board/clocks/PSRAM/chart/
  toolchain, normal/invert/repeat in one boot per mode; all Ok, verified
  shutdown, Idle, events 0): POLLED 2,517,601/2,517,769/2,517,757 us
  (scan 1,735,416/1,735,516/1,735,509; max refill 1,588 us, min margin
  255 us, max late 1 us, max handoff 190–191 us); IRQ
  2,657,478/2,657,614/2,657,600 us (scan 1,865,781/1,865,905/1,865,895;
  max refill 1,588 us, min margin 253 us, max late 1 us, max handoff 191 us).
  Repeat-run delta: +139,843 us total (+5.55%), +130,386 us scan (+7.51%).
- Transaction profile: POLLED 2,626 total; IRQ 3,507 total (+881). Deltas:
  +464 setup/SPV transactions (8/frame), +348 post-frame rail checks
  (6/frame), +27 arm (4.29 ms), +15 disarm (2.13 ms), +6 frame-0 check and
  +21 other power-up/shutdown. The extra I2C reads account for ~96% of the
  139.8 ms delta; the existing 48,355 GPIO line checks and ISR add ~35 us of
  row time across the scan and leave refill/handoff timing unchanged.
- Limits: the fixture event was generated while armed in the panel-off stage
  and consumed by the real transport callback in the following logic-only
  stage; it was not an asynchronous event arriving during DMA rows. Events
  inside the host-I2C arm sequence are covered by host injection, not
  device fixture. No external signal generator is available; no analog rail,
  optical or powered-panel fault validation was performed, and no visual
  confirmation is recorded for this A/B.

Full identities, logs, profiles and breakdown:
[evidence/pgood-fixture-ab](evidence/pgood-fixture-ab/README.md).

## Supported simple IRQ scan policy (normal IRQ path, consolidated)

Maintainer decision consolidated #95/#98/#99 into the single integration PR:
the normal `Inkplate5V2::initialize()` selects this verified startup -> cached
SPV/IRQ-supervised scan -> verified final audit/shutdown policy whenever
optional `BoardResources.pgood_interrupt` tokens are supplied, and retains the
validated polled path when they are omitted. Selection is fixed before any
power-up; there is no live switch, fallback or mode proliferation. Diagnostics
`initialize_shadow_irq()` / demo `INIT SHADOW` retain the recorded IRQ-shadow
control only for comparison/archived evidence, and the fixture/A-B commands
remain useful diagnostics. Exact device evidence:
[simple-IRQ evidence](evidence/simple-irq-scan/README.md), including operator
visual acceptance of tested source `590b88d` and staged/powered verification
of the final consolidated `3e5b475` ELF.

Implementation reuses the existing owner, supervision, transport, fixture
and lifecycle machinery:

- **Before scan:** preflight/standby, verified refresh logic, bias ramp,
  qualified IRQ arm, OE activation bracket and fresh verified SPV high/low
  full-byte plan are unchanged. The plan is built only from verified
  confirmed output state; an uncertain session cannot start.
- **During scan:** each of the 116 SPV transitions (2/frame for 58 frames)
  performs one cached full-byte port-0 output write with IRQ line/sticky
  checks before and after. There is no routine SPV pre-read/readback, no
  input ACK on the healthy path and no intermediate frame audit. The
  existing transport line/pending/sticky checkpoints remain in place. On a
  pre-write event, post-write event or bus write error the plan is
  invalidated, the expander is marked uncertain, the first supervision
  evidence and primary error are retained, no further frame work starts,
  and the existing ordered cleanup runs. Existing waveform, 58-frame plan,
  16 MHz CL, row cadence, timing guards, progress watchdog, 15 s scan budget
  and urgent suppression are unchanged.
- **After scan or fault:** one final full monitored lifecycle audit runs
  after the last frame before the final line check and cleanup; then the
  existing suppress-OE/GMODE-first, disarm-before-PGOOD-fall, 500 ms dwell
  and verified-shutdown sequence remains. Primary and cleanup errors are
  preserved, no retry/rearm occurs, and uncertainty never returns Idle or
  reuses DMA. A failure in the final audit or cleanup still enters cleanup
  and leaves Faulted.

Host tests (`153` library + `8` integration, `161` per feature run) cover
the exact healthy transaction sequence (116 SPV setup writes, zero
rail_before/rows/settle frame transactions, one 24-transaction final audit
in the simulated session, exact sum and repeatability across two refreshes),
cached-plan invalidation on SPV line event and write error, event-evidence
retention through cleanup, bounded transport abort, failure/cleanup paths,
final-audit late-fault detection and default board IRQ-vs-polled selection.
Fmt, Clippy and target debug/release builds pass. Exact tested `590b88d` and
final consolidated `3e5b475` device evidence is recorded in
[evidence](evidence/simple-irq-scan/README.md) (no powered-fault benefit or
safety claim).

### Credible failure modes, consequences and bounds

The policy intentionally removes intermediate complete audits. It is not
equivalent to the old policy for non-PGOOD or expander-reset faults; the
maintainer accepted this documented coverage trade-off for the normal path,
including the residual expander-POR/IRQ-loss gap and possible missed
non-PGOOD faults, with no in-scan heartbeat or further routine reads:

| Credible fault | Detection under this policy | Consequence / containment bound |
| --- | --- | --- |
| PGOOD drop or TPS rail fault asserting PGOOD | Production IRQ sticky captures the falling edge; next existing transport or SPV line checkpoint aborts new work. If IRQ is lost/stuck-high/masked (including expander POR), only the final audit sees the fresh PGOOD input/rail state. | Host response is required for faults that only assert PGOOD/nINT; TPS65186 has autonomous protections (including thermal/undervoltage/VCOM fault behavior described in its datasheet), but PGOOD is not a comprehensive or minimum-pulse-width guarantee and source/gate undervoltage can remain active/recovering while PGOOD is asserted. Image may be corrupted/incomplete; the host still aborts and runs urgent suppression/ordered shutdown. Worst-case with working IRQ is the next bounded checkpoint; with lost IRQ it is the bounded scan plus final audit. No hardware interlock is assumed. |
| Non-PGOOD PMIC fault (INT1/2 latched, PG/ENABLE mismatch without PGOOD) | Persistent state is read only by the final audit (PG/ENABLE/INT1/2), after up to the bounded scan; transient faults that clear before the audit are missed. | Rails may be out of regulation or latched for up to the bounded scan (nominal target ~1.50 s; hard scan budget 15 s) before the final audit fails and cleanup/shutdown runs. TPS internal protections may limit some faults, but PGOOD does not cover every diagnostic/analog condition; a 1.5 s faulty scan is not claimed harmless. |
| Expander POR/reset, IRQ mask loss, stuck-high INT | PCAL POR resets output/direction/latch/pull/mask and masks INT; cached SPV writes alone cannot restore direction; the IRQ path is blind and line checks see no event. Final audit catches the configuration mismatch only after the scan. | Display controls may stop being driven/high-Z for the remaining bounded scan; paged image is corrupted. Cleanup sees untrusted config and refuses blind suppression writes; it still attempts containment/disarm/shutdown but cannot guarantee urgent OE/GMODE suppression, and verified shutdown fails. This is a serious unbounded-relative-to-frame gap under the bare policy. |
| Stuck-low INT line | Next line checkpoint sees low/pending against baseline and fails closed immediately. | No new work; cleanup/disarm/shutdown attempted; no healthy return. |
| Write accepted despite bus error | The SPV write error invalidates the plan/owner state and aborts; no further writes/scan frames occur. | Unknown SPV byte may have landed; image incomplete; cleanup attempts suppression/disarm/shutdown and preserves primary+cleanup; verified shutdown is required for Idle/reuse, otherwise Faulted. |
| DMA deadline/progress/transport failure | Existing bounded transport/progress/deadline checks fail closed and invoke cleanup. | Same ordered containment; no plan reuse or retry; Faulted on uncertainty. |
| Selected image/waveform fault | Not prevented by supervision; only power/IRQ safety is in scope. | A corrupted/incomplete image is acceptable on a fault; indefinite energized operation or success-with-uncertain-shutdown is not. |

**Worst-case bounds.** With a functioning IRQ, asynchronous PGOOD/sticky
events are detected at the next existing bounded checkpoint (host tests and
the P1.7 panel-off fixture verify the path; asynchronous mid-DMA/pedge
latency remains device-unmeasured). A missed/lost IRQ, non-PGOOD PMIC state
or expander POR is detected at the final audit after the bounded scan
(nominal ~1.50 s measured on this unit, hard 15 s scan budget plus bounded
frame/DMA progress and the independent watchdog). Expander POR can therefore
leave display controls undriven and prevent guaranteed urgent suppression
until final audit; this is explicitly not bounded to a single frame. A
3-transaction frame-boundary heartbeat (mask/latch/status read, no input ACK)
was identified as the smallest targeted check, but the maintainer explicitly
declined it and any further routine in-scan register reads; the accepted
residual gap is documented here rather than silently hidden. The policy
retains ordered shutdown, urgent suppression where config is trusted,
verified Idle/recovery only on clean shutdown and fail-closed Faulted
otherwise; no hardware interlock or powered-fault containment guarantee is
claimed.

### Healthy transaction budget and measured A/B

Device A/B on exact `590b88d` (ELFs `8fb2a97c…`, lock `dfc1ea57…`, backup
`113fd479…`) measured POLLED repeat full 2,514,340 / scan 1,728,457 us
vs SIMPLE 2,296,480 / 1,497,639 us (-217,860 full, -230,818 scan; -13.35%),
invert/repeat repeatable within ~5 us; producer margins stayed healthy
(max refill 1,590 us vs 1,625, min margin 253 vs 251, max late 1, max
handoff 184 vs 188). SIMPLE I2C transaction counts were 1,087 vs POLLED
2,642: power_up 536 (arm 27), setup/SPV 116/116, rail_before 0, rows/settle
0, final-audit rail_after 24, shutdown 411 (disarm 15). Zero events and
verified shutdown/Idle on all refreshes; `SupervisionReport { mode_irq: true,
simple_scan: true, checkpoints: 9, input_checks: 0, line_checks: 48120 }`.
The 116 routine scan writes plus one 24-transaction final audit replace
polled setup/SPV 696 and rail checks 1,044+18, meeting the ~1.50 s scan /
~2.29 s full target on this unit (~230 ms scan gain; normal supported path
with IRQ tokens, not a safety acceptance criterion). Staged panel-off fixture
(ISR CCOUNT 37,998/32,716 cycles; select-to-ACK 959/863 us) and logic-only
normal/invert also passed; logs in
[evidence](evidence/simple-irq-scan/README.md).

Operator optical acceptance applies to that exact tested `590b88d` source
(evidence head `708cd34`). The final consolidated code source `3e5b475`
changed normal API selection (IRQ tokens -> normal simple path, omitted ->
polled, shadow diagnostics-only) and produced a different ELF
`0904f22e…` (backup `a42561de…`, app 213,072 B), so it was staged and
powered-verified separately on the authorized unit: fixture Ok/Faulted with
ISR CCOUNT 37,486/32,176 cycles and select-to-ACK 949/883 us; logic
normal/invert Ok/Faulted masks `2/2/10/10/2/2`, max refill 1,637 us, min
margin 238/239 us; normal-API IRQ repeat 2,297,286 us serial / 2,297,152
profile / 1,498,281 us scan, 1,087 I2C, max refill 1,591 us, min margin
255 us, max late 1 us, max handoff 188 us vs POLLED 2,514,479 / 2,514,347
profile / 1,728,421 us scan and 2,642 I2C (delta -217,193 us full /
-230,140 us scan). No new visual observation was recorded for the `3e5b475`
ELF; no powered fault/POR/brownout or asynchronous mid-DMA/analog evidence
was obtained. The policy's residual deferred-fault gap remains documented
above and accepted without heartbeat.

## Earlier proposed hybrid policy (not implemented; superseded, historical)

The `8f74f1a` A/B showed the IRQ shadow's cost was extra I2C communication,
not the interrupt/GPIO checks. This earlier every-frame/guarded-SPV hybrid
proposal is retained only as design history; the supported simple IRQ policy
above superseded it, with the maintainer accepting its deferred-fault bounds
and declining an in-scan heartbeat:

1. **Unchanged invariants.** Keep startup/preflight, verified bias ramp,
   OE activation bracket, final full live audit, ordered shutdown/recovery,
   500 ms discharge dwell, 16 MHz CL/waveform/row cadence, timing guards,
   deadlines, urgent OE/GMODE suppression, one board/I2C/expander owner,
   mode selection before bias, and no silent energized fallback. Keep the
   validated polled path available.
2. **Scan-time event checks.** Keep sticky IRQ/line/pending checks at every
   existing bounded transport checkpoint and SPV boundary with no I2C. On
   any event, latch the first sticky/CCOUNT evidence, stop new work, and run
   the existing containment/disarm/shutdown sequence. No event flag may be
   cleared to obtain a healthy result; status-before-input ACK ordering is
   retained on every audit/event path that acknowledges input.
3. **Guarded cached SPV plan.** During a verified session with exclusive
   ownership, precompute the full high/low port-0 output bytes. Replace the
   per-transition monitored sequence with a guarded cached transition:
   line/sticky check, one fresh full-byte output read verifying the expected
   `from` controls and unrelated bits, masked/full output write, one fresh
   output read verifying `to`, line/sticky check. This is 3 transactions per
   transition versus 6 polled / 10 armed-shadow; it is not the rejected
   write-only 3-transaction candidate because it pre-reads the live full
   output byte and checks the complete expected/unrelated-bit plan, and it
   does not replay a cached value blindly. No input ACK occurs at SPV, so no
   read-to-clear evidence can be erased there. As with the current
   six-transaction baseline, a hardware change between the pre-read and write
   is still overwritten; exclusive ownership excludes competing legitimate
   software writers, not hardware changes, and the pre-read is a guard, not
   an atomicity assumption. A fresh read is kept only where it performs a
   real hardware check; it is not retained merely to simulate atomicity.
4. **Single fresh frame audit at a defined interval.** Start with one fresh
   audit per frame boundary (measured interval ≤ ~75.6 ms longest image
   frame; uniform frames ~22–28 ms), not paired expander snapshots around
   PMIC reads: one fresh expander configuration/output/polarity/latch/pull/
   mask/POR read, one status-before/input/status-after sequence preserving
   read-to-clear evidence, and fresh PMIC PG/ENABLE/INT1/INT2 reads. This is
   14 transactions/frame versus 24 armed-shadow / 18 polled. The cadence is
   the defined interval; changing it later requires a separate quantified
   gap decision.
5. **IRQ failure behavior.** An unavailable GPIO34/IRQ selects the validated
   polled path only before bias; never switch mid-session. A masked/reset/
   misconfigured monitor is caught by the fresh frame audit (≤ one frame);
   a stuck-low line fails closed at the next checkpoint; a stuck-high line
   relies on the fresh frame audit/PGOOD input read. No hardware interlock or
   silent fallback is assumed.

Non-PGOOD detection gaps to quantify in the follow-up host matrix and device
A/B (before any promotion): a direction/input/POR/polarity/latch/pull change
between frame audits can escape the guarded SPV pre-read until the next frame
audit (≤ ~75.6 ms image, ≤ ~28 ms uniform); a PMIC PG/ENABLE/INT1/2 fault is
read at the next frame audit (≤ ~75.6 ms), and a config/PGOOD change during
the single PMIC-read window is caught at the next audit rather than a paired
snapshot. PGOOD drops remain covered asynchronously by the sticky IRQ at the
next bounded line checkpoint, with the masked/stuck cases above. Estimated
I2C budget using the measured ~0.12–0.16 ms/transaction cost: SPV saves ~14
tx/frame (~101 ms IRQ / ~43 ms polled projected) and the single audit saves
~10 tx/frame IRQ (~85–92 ms) / ~4 tx/frame polled; these are projections,
not measured results. Before promotion, compare six-transaction baseline,
the rejected 3-/5-transaction candidates and this guarded plan at every
transaction boundary; verify first-event evidence, ACK ordering and all
mask/pull/direction/POR/PGOOD/I2C-failure gaps; then run exact-ELF CI,
independent review, staged safe fixture/logic-only checks and separately
authorized powered A/B. Do not merge automatically; stop optimizing if the
measured improvement is not meaningful.

## Measurement and validation gates

Normal-path device verification on exact `b4c27ce` passed: fresh-boot logic
checks normal/invert, three same-boot diagnostics powered refreshes
(`mode_irq: true`, zero events, 125 checkpoints, 232 monitored input checks,
48,354 line checks per session, verified shutdown) and ordinary normal/
invert refreshes. Observed full-refresh overhead versus prior `a7e70e3` was
+122.5 ms diagnostics / +131.6 ms ordinary (separate builds/runs; includes
the IRQ shadow and code changes). See
[evidence/pgood-irq](evidence/pgood-irq/README.md).

The follow-up safe fixture and controlled A/B on `8f74f1a` (above) confirmed
P1.7/GPIO34 delivery, status-before-input ACK, sticky retention, arm/disarm
masking capture, restoration and the production transport-abort path, and
quantified POLLED vs IRQ behavior on one unit. Remaining gates are:

1. Exact-head host/ESP32 CI and independent Codex review on the final
   consolidated head against `main`.
2. An independent safe asynchronous mid-DMA stimulus and ISR-to-transport
   abort/stop latency under DMA/cache-interrupt load; no external fixture is
   available and firmware I2C cannot safely inject a mid-row event.
3. Analog rail behavior, physical pulse timing and the #85 XSTL hold-upper-
   bound question (separate scope). The operator visually accepted the exact
   tested `590b88d` optical normal path; the final consolidated `3e5b475` ELF
   was staged and powered-verified separately without a new visual observation.
4. The supported simple IRQ policy is consolidated as the normal path when
   IRQ tokens are explicitly supplied; omitting tokens retains validated
   polling, and the shadow remains diagnostics/archived comparison. The
   maintainer accepted the documented expander-POR/IRQ-loss and deferred
   non-PGOOD coverage trade-offs and explicitly declined the 3-transaction
   heartbeat or any further routine in-scan reads. The earlier every-frame
   hybrid remains unimplemented. No deliberate powered-panel brownout, POR or
   fault injection is authorized or claimed.
