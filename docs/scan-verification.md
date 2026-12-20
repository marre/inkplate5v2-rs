> **Historical investigation plus implemented explicit-path optimization.** The generic multi-I2S/native proposals are archived; the six-transaction SPV path and shared frame-boundary check are in the current explicit driver. See [HISTORY.md](../HISTORY.md) and [panel timing](panel-timing.md).

# Scan verification investigation

Status: investigation 2026-12-16; explicit optical path optimization
implemented 2026-12-19. Generic production behavior and authorization rules
are unchanged. Current safety rules and staged validation continue to apply.

## Implemented explicit optical path optimization (2026-12-19)

The powered explicit optical path now applies the following changes. They are
opt-in with `explicit-optical-demo`; the native refresh path retains its full
per-frame pre/post checks and full checked power transitions.

- Frame boundary rail checks: the explicit loop keeps a fresh full
  `verify_output` before frame 0 and after every frame. The post-frame check
  of frame N also covers the pre-scan state of frame N+1 because no expander
  or PMIC write occurs between them; the previously repeated identical
  back-to-back snapshot is removed. Every checked field and the before/after
  ordering around PMIC reads are retained.
- SPV transitions: `set_scan_spv` now uses the documented six-transaction
  candidate: output pair, direction pair, input pair (including gate and
  PGOOD), masked port-0 write, output pair readback, input pair readback.
  It is a separate scan-only path; ramp, OE activation and all other
  transitions still use the full checked `transition` primitive. Polarity,
  latch and PGOOD pull configuration checks remain at every full frame
  boundary, so a configuration change between boundaries can escape
  detection until the next boundary. This is a real relaxation and requires
  independent review of the fault model and detection interval. Host tests
  cover exact transaction order, unrelated-bit preservation, both
  directions, bad pre-state, write/readback/input/gate/PGOOD failures and
  bus failures without retry; the explicit refresh tests inject a frame-1
  rail loss to confirm post-frame verification and cleanup.
- Shutdown: `settle_and_disable_logic` reuses the fresh inactive sample
  returned by `discharge::wait` as its pre-delay verification instead of
  sampling again with no intervening write. The 500 ms dwell, settled
  recheck, ENABLE clear and final off verification remain unchanged.
- No waveform, row cadence, CL/SPH/LE timing, frame plan, DMA deadline,
  shrink of the 500 ms dwell or reduction of the vertical-start guards is
  made. Hardware profile, optical and timing equivalence evidence for these
  changes is recorded separately when collected; host tests do not establish
  electrical behavior.
- Measured on `1128ac1` / ELF `c2e9af2c…` (powered normal/inverted, fresh
  boots, verified digital shutdown): scan 1,734.4 ms versus 2,008.4 ms on
  `c69be52` (-13.6%), SPV 96.4 ms versus 234.9 ms, summed frame-boundary
  rail checks 147.0 ms versus 282.7 ms, rows ~1,423.9 ms unchanged, full
  refresh 2,519.8 ms versus 2,795.9 ms (-9.87%). Operator visual
  confirmation of the new outputs, physical timing/rail measurements and
  independent review of the SPV check-frequency reduction remain open; see
  [optimized evidence](evidence/explicit-optical-poc/README.md#optimized-explicit-refresh-results-1128ac1-2026-12-19).
- Final build `66e058b` / ELF `60a0456d…` adds in-boot repeatable sessions:
  HAL static-cell storage is initialised once per boot and reused behind an
  active-session flag only after verified stop/detach and shutdown. The
  explicit-build microsecond clock is in IRAM to keep bounded launch-spin
  timing independent of flash instruction-cache misses (same HAL LACT
  clock, no bound change). Fresh-boot non-powered stages passed and two
  powered refreshes (normal then inverted, no reset) completed in one boot
  at 2,519,920 / 2,519,876 us serial with verified shutdown/Idle; see
  [final evidence](evidence/explicit-optical-poc/README.md#repeatable-explicit-refreshes-66e058b-2026-12-19).
  Operator visual confirmation, SPV review and physical/XSTL measurements
  remain open.

## Scope and evidence

Baseline main b43b932cb63e8a0f1d1680a2553c63ef8402bfc2 includes #53.
The [final #53 hardware report](https://github.com/marre/inkplate5v2-rs/pull/53#issuecomment-7775379410)
reports ordinary Gray4 refresh 4019087 us (SPV 231837 us across 58 frames);
the preceding encoded test reported 3474147 us, excluding image preparation.
Physical measurements and exact running ELF identity remain unverified.

Sources: [NXP PCAL6416A Rev. 7.1](https://www.nxp.com/docs/en/data-sheet/PCAL6416A.pdf),
sections 7.4.1–7.4.4, 7.4.6–7.4.8 and 8.2; [TI TPS65186 SLVSB04A](https://www.ti.com/lit/ds/symlink/tps65186.pdf),
pin functions and sections 8.3–8.4; [board resources](board-resources.md),
[panel timing](panel-timing.md), and existing power/bias.rs. Peer libraries
provide comparison only, not a safety specification or implementation source.

## Scope of verification

- Power-cycle entry/exit: retain comprehensive configuration and rail
  qualification, startup sequencing, suppression, quiescence, discharge,
  shutdown verification, fault latching and resource retention.
- Frame boundaries: retain both current full checks, including expander
  configuration, PGOOD, PMIC PG/ENABLE and fault registers, for the first
  experiment. Consolidation is separate and not approved here.
- SPV transitions: investigate a narrower operation specific to scan signals.
  No generic reduction to the checked power transition primitive.
- Rows: retain fresh EOF, distinct transmitter drain, bounded waits,
  ownership, error containment and every existing timing guard.

The controller owns the expander and bus during the blocking frame; no
application callback may change the configuration. Hardware reset, brownout
and I2C error remain possible. Ownership is not proof of hardware state.
PCAL6416A resets its output latch to all ones and directions to inputs;
output-register readback is not a measurement of pad state. PGOOD is
open drain and requires verified direction/polarity/latch/pull settings;
it does not report every PMIC fault (notably VCOM). Preserve full frame
checks and assess the increased interval for detecting configuration loss.

## SPV transaction alternatives

Currently set_scan_spv uses transition(), with two seven-transaction
snapshots and one output write. Each snapshot reads two single-byte pull
registers and five two-byte register pairs. The candidate uses only the
already validated independent register reads and a single-byte port 0
write. No alternating grouped I2C transaction: #54 timed out, and its
follow-up remains unvalidated.

Four-transaction candidate:
1. Read output pair and verify expected starting display bits and gate latch.
2. Write only SPV in the fresh port 0 latch, preserving every other bit.
3. Read output pair and require full port 0 readback and gate latch.
4. Read input pair and require expected controls, gate level and PGOOD.

This loses immediate pre-write input and PGOOD evidence. A valid earlier
frame check does not prove PGOOD remained valid between that check and
the SPV write. A different four-transaction version that adds pre-write
inputs but omits latch readback loses confirmation of the commanded
latch including unrelated bits. Do not select either just to reach four.

Five-transaction candidate adds the input pair check before the write:
verify expected starting controls, gate and PGOOD. Preserve all output
and input checks in the four-transaction proposal. No persistent cache.
The direction, polarity, input latch and pull configuration are checked
at existing frame boundaries rather than each SPV transition. This is
a real relaxation: a reset or configuration change could escape immediate
detection if readback happens to look correct. A six-transaction variant
also reads and validates the direction pair before writing, reducing that
specific risk but not proving all configuration. Choose a candidate only
after review of fault coverage and acceptable detection latency; five is
the minimum preferred for investigation, not an electrically proven policy.

## Calculated wire-time comparison

At 400 kHz, a single-register pointer write/read takes 36 SCL periods,
a paired read 45 periods and a register data write 27 periods. This counts
address, register, data and ACK/NACK clocks, excluding START/STOP timing,
bus gaps, clock stretching and software overhead. There are 116 SPV
transitions per full refresh.

| Candidate | Transactions per transition | SCL clocks per transition | Total SPV wire time (ms) | Reduction (ms) |
| --- | ---: | ---: | ---: | ---: |
| Current | 15 | 621 | 180.09 | 0 |
| Four | 4 | 162 | 46.98 | 133.11 |
| Five | 5 | 207 | 60.03 | 120.06 |
| Six (direction check) | 6 | 252 | 73.08 | 107.01 |

Five retains immediate pre-write pin checks for only 13.05 ms ideal wire
time above four. These are arithmetic estimates, not measured gains.
Shortening I2C changes CKV high dwell during vertical start and thus
may affect physical waveform behavior even with unchanged programmed guards.

## Required validation before changing production

- Independently review the proposed fault model and minimum checks.
  Establish that the configuration-loss detection interval is acceptable
  with board evidence; otherwise retain the current configuration checks.
- Test exact transaction order, both directions, every unrelated latch bit,
  wrong starting state, lost PGOOD/gate, bad input/output readback, direction
  reset, polarity/latch/pull loss and a failure before or after an effective
  write. Explicitly document which faults can escape until the next boundary.
- Verify integration aborts before subsequent scan operations on error,
  attempts existing cleanup, retains primary and cleanup errors, and cannot
  retry from Faulted. No new public raw power API.
- If an experiment is implemented, keep it opt-in and test logic-only first.
  Capture I2C and vertical-start physical timing and qualified rails before
  separately authorized powered regression. Require exact-head CI and
  independent Codex review; compare normal/inverted output, rail evidence,
  strict counts, shutdown, and complete performance profiles. Do not infer
  electrical safety from host tests or digital PGOOD.
- Do not change shutdown dwell, pulse guards, frame-boundary check frequency
  or DMA deadline policy in the same experiment.

Original investigation followed no restricted implementation source and
changed documentation only. The 2026-12-19 explicit optical path changes are
recorded above and remain gated by review and device evidence.

