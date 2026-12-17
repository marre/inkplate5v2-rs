# Interrupt-driven power supervision

Design proposal, 2026-12-17. Stock Inkplate 5 Gen 2, ED052TC4,
TPS65186, PCAL6416A, classic ESP32. Follow-up to
[power-performance-audit.md](power-performance-audit.md).
No change to live code, authorization, normal shutdown or fault recovery.

## Decision and monitoring policy

Optimize request-to-image-complete (including preparation when measuring
end-to-end), not just time until the blocking API returns. A fast scan
of about 1.1–1.2 s is an unvalidated #65 target. Prefer a simple
session-level power supervisor instead of duplicate comprehensive
checks on every waveform phase.

Proposed eventual policy: detailed PMIC reads (PG, ENABLE, INT1/2)
at verified powered entry before OE/scan, and after the final valid
parking waveform before shutdown. Keep the existing ramp, OE transition
and shutdown verification independent of these two scan checkpoints.
During the scan, supervise PGOOD asynchronously and continue cheap
frame-boundary expander health/readback checks. Fault-triggered detailed
reads are additional, not restricted to the endpoints. Detailed PMIC
checks at the beginning and end are a design target, not an accepted
substitute for the current checks. Short duration alone is insufficient:
a fault early in a 1.2 s session can persist for almost all of it.

| Observation | Initially (shadow experiment) | Candidate final policy |
| --- | --- | --- |
| Full powered audit, qualified rails and control state | Existing before/after each frame | Session entry and exit, plus power transitions |
| PMIC PG/ENABLE/INT1/2 | Existing before/after each frame | Entry/exit and on fault; periodic fallback if required |
| PGOOD event | Capture IRQ evidence, fail on unexplained event | IRQ plus bounded software checkpoints |
| Actual PGOOD, latch/IRQ configuration, direction, polarity, pull and gate | Existing plus monitor configuration | Once at each frame boundary; merge with SPV readbacks where equivalent |
| SPV control change | Checked write | Checked write, monitor evidence before/after |
| DMA, timing and fault-event flag | Existing checks plus flag | Every bounded wait, block/row handoff and frame boundary |
| Verified-off state | Existing | Unchanged |

At main 0c51758, #58's 58 frame pairs cost 256.374 ms
for 116 comprehensive verify_output calls. Mean ~2.21 ms/check.
Two equivalent scan-endpoint calls would cost ~4.42 ms at that
rate: gross arithmetic saving ~252 ms, not net prediction.
Retained checkpoints, IRQ/status handling and existing entry/exit
checks affect real savings; avoid double counting #56 SPV work.
At nominal 400 kHz, even four independent one-byte PMIC register
reads need at least 4*36/400000 = 360 us on-wire per checkpoint
(excluding starts/stops, software and retries); 58 checkpoints
~20.9 ms lower bound. Keep a direct PMIC check once per frame
initially if its measured cost is small. Removing it should require
evidence that the extra risk is acceptable, not only a speedup.

## Hardware evidence and limitations

Board map: PMIC PWR_GOOD -> PCAL P0.7 -> PCAL INT -> JP6 ->
GPIO34. Verify actual PCB revision, jumper position, INT pull-up
voltage/resistance and input level. GPIO34 is input-only without
internal pulls on classic ESP32; INT is open drain and needs a
physical pull-up. Do not silently use GPIO34 if reserved by another
application. Do not assume TPS nINT is routed to a host pin.
Keep one shared GPIO interrupt dispatcher and one expander/I2C owner.

References:
- [Board jumper settings](https://docs.soldered.com/inkplate/5v2/hardware/jumpers/),
  [board resource map](board-resources.md).
- [NXP PCAL6416A rev 7.1, pp. 11–14, 16, 21–22](https://www.nxp.com/docs/en/data-sheet/PCAL6416A.pdf):
  7.4.6 input latch, 7.4.7–8 pulls, 7.4.9 mask, 7.4.10 status,
  7.6/7.7 reset, 7.8 INT, input-port read diagrams. Latch can
  retain a short excursion; input read acknowledges it. ACK/NACK
  edge is a documented lost/short-interrupt window. Masked status
  bits return zero. Reset masks IRQs and loses configuration.
- [TI TPS65186 SLVSB04A, p. 21, 8.3.7–9](https://www.ti.com/lit/ds/symlink/tps65186.pdf):
  four direct regulation checks (source and gate supplies). Thermal,
  boost undervoltage and input undervoltage can autonomously
  shut down rails; VCOM fault causes immediate shutdown. These
  faults assert PGOOD/nINT. Source/gate undervoltage can assert
  PGOOD while remaining active and recovering autonomously.
  nINT indicates INT1/2 events, which are cleared by reading
  their registers; persistent faults reassert. PGOOD is not a
  direct independent check of VB, VN, ENABLE, analog VCOM or
  every diagnostic condition. Preserve fault evidence before
  reads or sleep. No proof of minimum fault pulse width or
  safe host response time on our board.

## Register ownership

PCAL P0.7 mask 0x80 only: direction 0x06 bit=1, polarity 0x04
bit=0, input latch 0x44 bit=1 when supervising, pull enable 0x46
bit=1, pull select 0x48 bit=1, interrupt mask 0x4A bit=0 when
armed (1 means masked), status 0x4C read-only, input 0x00.
Preserve all other bits and port 1; full readback after changes.
Input and status pairs are distinct register pairs, not a bulk
arbitrary auto-increment range.

Important existing incompatibility: Snapshot::observation in
src/power.rs currently rejects any latched PGOOD as Unreliable.
Do NOT just set the latch bit or globally relax that invariant.
Separate monitor-mode observations (historical latched evidence)
from normal fresh physical input semantics. Permit exactly the
owned PGOOD latch only in a verified armed session; no other
display input latches or polarity inversions allowed. Recovery
must explicitly disarm, preserve event evidence and verify
unlatched configuration before using ordinary inactive snapshots.
A latched high is not necessarily a current high. A failed
read can already have acknowledged the interrupt, so fail closed.

## State machine and race handling

- Disarmed: existing cold-start/standby/ramp checks unchanged.
  Mask only PGOOD during expected transitions; coordinate shared
  INT ownership. Prove interrupt path on a safe logic-only fixture
  and characterize expected power-good transitions in separately
  authorized bias tests; never create a rail fault intentionally
  on a powered panel for testing.
- Arming: before OE, after verified stable bias, qualify physical
  PGOOD high using unlatched reads; record existing status and
  resolve any stale/shared event. Clear software flag only in
  this controlled disarmed stage. Enable MCU interrupt handling,
  configure latch and unmask PGOOD with verified writes. Check
  status/input, fresh line level and CPU flag before publishing
  armed state; repeat checks through OE activation. A low INT
  at entry, pending edge, unexpected PGOOD or uncertain I2C
  result aborts, never cleared just to start a refresh. Prove
  no blind transition during arming. IRQ not available -> retain
  existing polled mode selected before powering, or refuse start.
- Armed: MCU handler is a bounded IRAM-safe event recorder
  (atomic sticky event, optional timestamp/counter, acknowledge
  MCU interrupt without I2C; prevent level-trigger storm).
  Any unexpected shared INT assertion is conservatively an
  abort in the initial implementation; later a proven dispatcher
  can attribute other sources without losing PGOOD. Never clear
  event flag during a scan. Poll GPIO34 level AND sticky flag at
  bounded transport checkpoints and before/after every input
  read or SPV transaction. Centralize all expander input reads:
  observe event/status before acknowledging input; preserve
  returned latched evidence, recheck flag and INT after read.
  No healthy return if event/uncertainty arose during read.
  A second read may yield fresh state but cannot erase the
  first captured event. Even this does not eliminate NXP's
  documented ACK/NACK loss window. Do not add I2C to ISR or
  row-critical code. Ensure ISR and DMA coexist, and do not
  add unbounded waiting for shared IRQ attribution.
- Frame checkpoint: validate live input/control and gate plus
  owned direction, polarity, latch, mask, pull state with
  bounded I2C, since POR can silently disable the monitor.
  Verify SPV write/readback; no independent expander writers.
  Combine checks only with proven ordering and coverage.
  In initial comparison also retain full PMIC checkpoint each
  frame. If shortened policy detects a mismatch, no next frame
  starts. Do not silently degrade to unchecked scanning.
- Fault: latch first cause/time. Stop issuing new work immediately
  and invoke existing containment: suppress OE/GMODE, bounded
  stop/detach with DMA ownership retained on uncertainty, ordered
  rail shutdown. No diagnostic I2C sequence may delay urgent
  suppression; collect PMIC/PCAL evidence where it does not
  interfere with containment or while safely awake. Report primary
  and cleanup failures. No retry on transient recovery of PGOOD.
  Do not reset expander while powered merely to recover interrupt.
- Finish: after final waveform and complete transport, do a
  final full live audit and check event flag, suppress output
  promptly, record any event before and during disarming.
  Mask PGOOD and restore its normal unlatched mode with readback
  before expected power-down; preserve unrelated IRQ sources.
  Existing ordered shutdown, 500 ms dwell, final verification and
  deep-sleep eligibility unchanged. No refresh success if final
  audit or prior event failed; no verified-off result until
  shutdown succeeds. IRQ may be useful for discharge wake later
  but falling PGOOD is not proof of discharged rails.

## Acceptance and timing

Nominal #65 block interval = 8*24 us = 192 us. A full frame
at 720*24 us = 17.28 ms plus setup/settle. Measure IRQ-to-flag,
flag-to-stop-new-work, fault-to-OE-low and fault-to-safe-off
separately, with worst-case interrupts, cache/PSRAM access,
bounded I2C timeout and DMA faults. Engineering target: flag
observed by next bounded block checkpoint (nominal <~200 us
if uninterrupted, not yet proven), actual abort latency includes
waits and bus transactions. Set acceptable worst-case latency
from electrical validation, not from nominal row duration.
No hardware interlock; I2C failure can prevent OE suppression.
Preserve independent watchdog and overall powered-session budget.

Test progression:
1. Host mocks: state transitions, bit preservation, rejected
   normal observation with latch, arm/disarm errors, event
   between every operation (including ACK/NACK and failed reads),
   transient/recovered PGOOD, line stuck low/high, masked IRQ,
   POR, shared-source event, PMIC-only fault, final audit failure,
   DMA timeout and failed containment. No next start on any
   event; retain all error evidence. Test the endpoint policy's
   detection gap explicitly, including PMIC-only faults that do
   not assert PGOOD.
2. Detached fixture/logic-only: verify actual INT electrical
   path and pulse/ack capture limits. No panel bias/OE. Establish
   timestamps and IRQ reliability; do not claim a simulated
   transition is an actual PMIC protection event.
3. Separately authorized bias/optical validation with all existing
   checks retained; compare IRQ flag, pin, PMIC evidence and
   actual timing. Confirm frame dwell/optical output with the
   new transport. Fault tests on safe fixture, not deliberate
   powered-panel brownouts. Long-run test and restart checks.
4. Compare full per-frame audits with one lightweight checkpoint
   per frame and full PMIC once per frame; measure actual savings.
   Only then evaluate detailed PMIC entry/exit-only if all
   relevant uncovered faults have acceptable bounded detection
   latency, interrupt failure is detected by checkpoints,
   and evidence supports the shorter policy. Keep more frequent
   direct status reads if gaps remain or cost is negligible.
5. Separate experimental feature/PR, review before hardware
   gates, green CI and independent exact-head Codex review
   before merge. Existing checked refresh is fallback. No
   shutdown timing changes in this work.

No new hardware measurements, no established IRQ response bound,
no evidence of gapless #65 scan yet. No source code imported.
