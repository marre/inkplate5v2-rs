> Archived from PR #66 (`docs/power-performance-audit` branch, head `637b19f4`,
> original path `docs/power-performance-audit.md`) when #65/#66 were carried
> forward under issue #87. Relative links are retained from the original
> document; see [archive/README](README.md) for the current canonical docs.

# Power lifecycle and performance audit

2026-12-17. Design/research proposal only. No timing guard, powered
authorization, register write or existing safety contract is changed.
Scope: stock Inkplate 5 Gen 2, ED052TC4, TPS65186, PCAL6416A,
classic ESP32; board resource map V1.1.0. Includes #65 device evidence.

## Comparison with Soldered

Original December 6 vendor probe serial report: white update returned
in 1566 ms; 49 uniform passes 853772 us (17419–17487 us each);
9 image passes 576206 us (63902–64933 us each). Sum 1429978 us.
Residual 136022 us is arithmetic, not an independently measured
power-up/down phase. The outer measurement's shutdown boundary and
leaveOn flag were not recorded. White output looked good; this is
not a matched normal/inverted grayscale chart test or analog qualification.
First uniform row at MCU pads: CL=366, SPH-low=315, LE=1. The BSP's
strict 336/320/1 contract is different. Do not equate exact clock counts
with optical equivalence. See performance.md for other historical runs.

| Case | Uniform | Image | Other scan | Ramp + shutdown | Total |
| --- | ---: | ---: | ---: | ---: | ---: |
| Soldered white probe | 853.772 | 576.206 | not separated | not separated | 1566 returned |
| BSP #58 ordinary | 1571.362 | 993.358 | 538.957 | 781.321 | 3885.075 outer |
| #65 ideal 16 MHz explicit CL, plus lean SPV estimate | 846.720 | 155.520 | ~387 | ~781 | ~2170 |

All times ms; vendor frame totals include frame boundaries, BSP row
times do not. #58 profile total=3884.998 ms; outer call differs by
77 us. The #65 table row is a projection. Assume 336 clocks
at 16 MHz plus 3 us latch guards, 720 rows x 58 passes, no gaps,
pre-encoded input and preservation of waveform exposure. #56's
lean SPV saves ~152 ms separately; additive combination untested.
The projected row floor is 1002.240 ms. With measured power overhead
alone, the blocking refresh floor is ~1783.6 ms before any frame
setup. Even retaining only 500 ms of analog dwell gives 1502.24 ms
before other costs. Do not promise 1.566 s fully-off parity.
Measure request-to-image, active scan, returned-to-caller, and
verified-off separately; include encoding in end-to-end comparisons.

### What the detached transport achieved

[Two #65 runs on c85fcb9](https://github.com/marre/inkplate5v2-rs/blob/f4a9347e82b0d4b42809ef6d52941a3caffcf100/docs/dma-panel-timing.md#detached-device-results)
completed 5760 finite transfers. Prefilled throughput was about 30 MB/s.
The retained 32 MHz MCLK implies 16 Mword/s in the HAL model. Two words
per explicit CL period would yield 8 MHz CL. The ideal table row assumes
twice that rate. CPU-observed finish/wait times averaged 383.8–384.3 us
per eight rows, consistent with the model. Physical cadence remains open.

Cached overlap took 365.400 ms versus 634.669–635.059 ms sequential
for eight image-dependent phases. Both overlap modes found DMA idle
after every refill. The comparison excludes 819.804 ms preparation,
uniform passes, power and physical panel operation. Do not extrapolate
a gapless refresh from it. See [supervision costs](pgood-supervision.md#measured-bias-checks)
for the separate bias-only measurements.

## Primary electrical constraints

- [ED052TC4 v2.0, 2017-11-30, section 7 pp.12–13](https://www.laskakit.cz/user/related_files/ed052tc4_final_ver_2.pdf#page=12).
  Power-on diagram: logic VDD precedes source/gate rails, negative
  rails precede positive counterparts; VCOM after source and gate
  supplies, data after VCOM. Power-off: Tdv >=100 us before VCOM
  decay; VGH then VPOS then VNEG, VGL decay last; VDD stays present
  through discharge as drawn. Ted >=0.5 s from beginning VGL
  decay to -7.4 V crossing; VGL must stay more negative than VCOM,
  and source rails must be at or near ground before VGL decay.
  The half-second is a minimum **analog decay interval**, not a
  software delay from PG=0. Delaying VDD removal alone does not
  guarantee this slope or ordering. Do not remove the 500 ms
  dwell, or claim it proves compliance. Audit board RC and capture
  panel connector waveforms; obtain E Ink clarification if needed.
- [TI TPS65186 SLVSB04A, revised Aug 2015](https://www.ti.com/lit/ds/symlink/tps65186.pdf),
  sections 8.3.1–8.3.3 pp.17–18: programmable power-down strobes;
  VN converter continues 50 ms beyond final strobe. The PMIC can
  automatically enter standby on some faults; others can leave it
  active. Section 8.3.5 p.19: sleep disables V3P3; section 8.4
  pp.24–25: sleep resets registers and prevents I2C. Section 8.6.13
  p.39: nominal default strobe sum 3+6+24+48=81 ms; plus VN
  interval 131 ms, not a universal bound (EEPROM configuration,
  oscillator/timing tolerance). Current 2500 ms timeout covers
  nominal programmable worst case 6+3*48*16+50=2360 ms plus
  margin, not proven worst-case tolerance. Read actual UPSEQ/DWNSEQ
  after wake, record and validate against panel sequence; no EEPROM
  or VCOM changes. Section 8.6.16 p.42: PG=0 means out of regulation
  or disabled, not zero voltage; PG pin covers four source/gate
  rails, not VB/VN/VCOM. 0xFA includes six monitored rails; 0xA0
  means VB and VN only. No specification of per-frame host polls
  found. A healthy digital status is not a measurement of VCOM.
- [NXP PCAL6416A rev 7.1, 2022-08-30](https://www.nxp.com/docs/en/data-sheet/PCAL6416A.pdf),
  sections 7.4.6–7.4.10, 7.7: latching, pull qualification,
  interrupt mask/status and input-read acknowledgement. PGOOD is
  open drain; preserve the qualified pull-up while awake. Board
  map has PGOOD P0.7 and expander INT GPIO34 via JP6; verify actual
  jumper, pull and routing. Do not claim PMIC nINT is routed to
  the CPU; check P0.6 schematic. PCAL input changes can be observed
  asynchronously, but latch/ack races, missed pulses, reset and
  unrelated inputs require an explicit shared-owner design. Not
  a hardware shutdown interlock.

## Reference implementations and failures

- [Arduino 5V2 driver, pinned 6bdf5d5](https://github.com/SolderedElectronics/Inkplate-Arduino-library/blob/6bdf5d5c6d74c2d12e2390a5273e3371407a0f61/src/boards/Inkplate5V2/Inkplate5V2Driver.cpp#L591)
  and [TPS65186.cpp](https://github.com/SolderedElectronics/Inkplate-Arduino-library/blob/6bdf5d5c6d74c2d12e2390a5273e3371407a0f61/src/features/TPS65186/TPS65186.cpp#L54):
  powerUp programs UPSEQ0 E4/DWNSEQ0 1B, polls PG, enables VCOM;
  einkOn cached panelState shortcut. No equivalent full per-frame
  audit in display3b. Shutdown suppresses outputs, drops VCOM and
  PWRUP, polls PG for up to 250 ms, drops WAKEUP then writes
  ENABLE=0 without propagating the outcome. The latter write can
  occur after sleep has begun, when the PMIC may not ACK.
  Timeout is not distinguished from confirmed off; no explicit
  500 ms panel dwell in this path. This is not a safe template.
- [MicroPython TPS65186.py, pinned 7496fca](https://github.com/SolderedElectronics/Inkplate-micropython/blob/7496fca35f6ccce1acccb6efdf4bce5a15e42df9/shared/drivers/tps65186.py):
  shared PMIC code uses essentially the same sequencing/polling
  and WAKEUP-before-ENABLE order. A transport port does not
  independently validate power safety.
- [EPDiy v6, pinned 42c1612](https://github.com/vroland/epdiy/blob/42c16127dc5d4bca15e830624f22666ad914575f/src/board/epd_board_v6.c):
  TPS65185 on a different board; groups control deassertions,
  delays one RTOS tick then drops wake, detaches I2S. Not an
  ED052TC4 discharge qualification.
- [ESPHome TPS65185, pinned 3f90428](https://github.com/esphome/esphome/blob/3f904284f9b763888eeded28d62803c8e4b1b118/esphome/components/tps65185/tps65185.cpp):
  explicit wake/start/active/down/sleep state machine, 81 ms
  strobe and 181 ms sleep-entry delay assumptions for TPS65185,
  reports startup failure, no constant active polling in its
  active state. Distinguishes requested power from chip state
  imperfectly (off when not requested). Architectural precedent
  for timed nonblocking state transitions, not timing evidence
  for TPS65186 or this panel. No external code imported.
- [Arduino issue #297](https://github.com/SolderedElectronics/Inkplate-Arduino-library/issues/297):
  persistent partial-power wedge on 5V2; maintainer confirmed
  reproduction [Apr 15 2026](https://github.com/SolderedElectronics/Inkplate-Arduino-library/issues/297#issuecomment-4250592188).
  Other board captures PG A0, ENABLE 20 or 00, INT1/2 zero,
  sometimes only VIN removal recovers. [Nov 30 bench report](https://github.com/SolderedElectronics/Inkplate-Arduino-library/issues/297#issuecomment-7291891914)
  Inkplate10V2 reproduces after 7157 power cycles; longer
  3 s drain and prior logic-first ordering did not cure it.
  Correct PG bit interpretation from TI, not earlier mistaken
  issue descriptions. Root cause unresolved; not proof of
  I2C glitch or of a reliable software fix.
  [Forum discussion Nov 2026](https://community.soldered.com/t/tps65186-locks-up-half-on-in-always-on-use-only-power-removal-recovers/1991):
  vendor shared test patch for signal ordering; no established cure.
- [Arduino #308](https://github.com/SolderedElectronics/Inkplate-Arduino-library/issues/308#issuecomment-4776074215):
  maintainers caution against inserting variable-latency I2C
  operations inside a vertical scan. Use deterministic row/frame
  timing; don't trade arbitrary delays for apparent monitoring.

## Existing BSP overhead and coverage

At main 0c51758, Controller::scan_frame calls bias::verify_output
before and after each of 58 frames. verify_live brackets PG, ENABLE,
INT1/2 with snapshots; snapshots qualify PGOOD pull, configuration,
pin/latch state and gate. Each SPV transition separately brackets
a masked expander write. Before/after checks cost 280.332 ms in
#53, 256.374 ms in #58; SPV 231.737 ms in #53 and 231.795 ms
in #58 (included in setup). #56 lean SPV separate A/B saves
~152 ms but changes vertical dwell and coverage. See #56 and
docs/performance.md. Do not add savings twice.

There is no physical reason to re-read unchanged configuration
twice per pass solely because a new waveform phase starts. But
exclusive software ownership cannot exclude expander POR, bus
faults, PMIC autonomous shutdown, loss of regulation or transients.
Current audits are discrete observations, not continuous protection.
INT1/2 reads may acknowledge events; retain evidence before
reading again or sleeping. Distinguish configuration invariants,
live health, timing/transport completion, and transition readbacks.

Candidate design, subject to safety review:
- Full snapshot and configuration qualification at entry, each
  power transition and terminal shutdown; cache verified configuration
  only within a single exclusive powered session. Preserve unrelated
  latch bits; invalidate on any uncertainty/reset/error.
- Keep a bounded health checkpoint at each frame boundary initially:
  fresh actual expander input/control (not cached PGOOD), PG, ENABLE,
  fault registers, and enough latch/gate evidence to catch POR.
  Combine prior frame exit with next frame entry only if no intervening
  operation invalidates the observation. Validate all required
  coverage against the current before/after path, not merely counts.
  Recheck SPV readback and phase dwell for each write. Full config
  check at selected checkpoints or on deviation; never silently
  drop safety detection. No blind batched cross-register assumptions.
- Investigate GPIO34 expander INT as an event flag, no I2C in ISR.
  Single owner drains status and records events; preserve masks,
  latch settings and other clients. Measure worst-case detection
  latency and pulse/ack races (including a change during SPV input
  read), prove fail-closed behavior if IRQ unavailable/stuck.
  PG pin alone misses VB/VN/VCOM and expander configuration errors.
  Retain periodic direct PMIC checks, watchdog, finite DMA deadlines.
  Start with frame-boundary polling; interrupt enhancement is optional
  and must earn its complexity. Do not perform I2C in row-critical
  code or introduce uncontrolled frame jitter.

## Greenfield architecture (same stock hardware)

One private power supervisor with typed internal states: Unknown,
VerifiedOff, LogicReady, BiasReady, Scanning, Discharging, Faulted.
One board/I2C/expander owner, one DMA owner, explicit transitions
and bounded deadlines, no implicit power operations on Drop.
Separate known successful normal shutdown from unknown-state recovery
policy, while sharing ordered deassertion primitives and fault evidence.
No automatic retry. Keep public blocking refresh semantics by default.
Potential future explicit nonblocking Discharging handle retains
ownership, prohibits refresh/reinit/deep sleep/resource release until
completed, with independently enforced supervision; merely moving the
wait outside an API return is not faster safe-off. Never let a user
forget a required shutdown. On this board no independent rail cutoff
is established, so hardware wedge may require physical VIN removal.

Normal shutdown concept (not an approved new timing procedure):
finish/park validated last waveform, suppress OE/GMODE, stop and
verify finite DMA and detach pads, establish data-off to VCOM
guard, drop VCOM, request PWRUP low while WAKEUP remains asserted.
Read back request, poll PG/ENABLE and qualified pin within a
bounded sequence deadline, collect faults. Retain logic until
the validated panel-specific discharge schedule is complete;
keep 500 ms dwell for now. Verify again, clear V3P3 while awake,
verify ENABLE and inactive controls, then sleep and release
GPIO0/clock gate with final checks. Audit the existing 50 ms
post-sleep guard independently: TI's 50 ms VN interval is tied
to last strobe, not WAKEUP falling after verified PG=0. Cannot
automatically subtract 50 ms; scope and reset/restart evidence needed.
Failure retains primary and cleanup results, attempts safe
containment without waking a sleeping PMIC or returning DMA
ownership on timeout. No release of verified-off state if
evidence is incomplete.

For a new PCB (not required for this BSP), route direct qualified
PGOOD/nINT and hardware interlocked OE, controlled PMIC VIN
isolation with safe discharge path, appropriate reset/pull defaults,
and rail monitoring test points. Select discharge resistor/RC and
rail order against panel Ted and crossing requirements; validate
brownout/reset and arbitrary MCU failure with hardware. Don't
infer this protection exists on the stock board.

## Work plan / gates

1. Documentation only now; do not merge changes to power or #65
   based on this audit. Preserve 500 ms and existing frame checks.
2. Instrument unmodified normal shutdown and frame checks with
   transaction counts/time, actual register values after WAKEUP
   (UPSEQ/DWNSEQ, REVID, PG/ENABLE, INT1/2 and configuration),
   no extra live polling during row timing. Get matched Soldered
   full refresh with leaveOn=false, white/normal/inverse and
   explicit power/scan/return/verified-off boundaries. Do not
   use vendor timeout as an electrical acceptance criterion.
3. Independently scope VDD/VGH/VGL/VPOS/VNEG/VCOM and control
   transitions at connector using suitable voltage-rated probes;
   establish Ted crossing, decay ordering and restart safe point
   over voltage/temperature and multiple units if possible.
   Check exact schematic discharge circuitry and board revision.
   Do not attempt arbitrary shorter powered delays or EEPROM writes.
4. Host fault injection: POR/config corruption between frames,
   missing/stuck PGOOD, PG A0, latched fault followed by clear,
   failed/uncertain SPV/OE/PWRUP writes, lost WAKEUP, I2C timeout,
   DMA timeout and reset during every shutdown state. Compare
   detection coverage and measured maximum latency. Separate
   no-panel/bias logic tests from explicitly authorized analog and
   optical tests. Long-run supervised power-cycle testing only
   with specified safe dwell and stop on first anomaly; no
   automatic recovery/retry on uncertain rails.
5. First implement cheaper equivalent frame checkpoints and
   instrumentation behind a separate experiment, only after review.
   Only revisit normal shutdown timing after physical qualification.
   Green CI and independent Codex review on exact final head before
   merge. #65 still needs sustained DMA, gapless handoff and optical
   evidence; preserve the validated fallback and 16 MHz target.

Limits: public issue reports are observations not root-cause analysis;
other panels and PMIC variants differ. No exact board RC audit,
analog decay capture or validated fast-off delay. No
external source code or specification diagram reproduced.

## Interrupt-supervision follow-up

See [interrupt-driven power supervision](pgood-supervision.md) for the
proposed session-level entry/exit PMIC audit, intermediate health
checkpoints, IRQ register ownership, race analysis and validation gates.
Entry/exit-only detailed PMIC reads are conditional on evidence;
initially retain direct PMIC checks at least once per frame while
comparing coverage and cost. No live behavior changed.
