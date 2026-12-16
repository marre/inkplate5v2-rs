# Scan verification investigation

Status: proposed design, 2026-12-16. No production behavior or authorization
changes. Current safety rules and staged validation continue to apply.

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

No restricted implementation source imported. This investigation changes
documentation only, not the existing safety rules or code.

## Experimental implementation

The optional lean-spv feature implements the five-transaction candidate
for set_scan_spv only. It retains full frame-boundary checks, and
the original transition for startup/shutdown and default scans. The
feature is an isolated research mode, not a production safety contract.
A compile-time switch does not establish acceptable risk: with matching
observed levels, direction/polarity/latch/pull loss during a frame may
be detected only at the subsequent full check, after a whole frame of
rows. Host tests explicitly demonstrate this case and fault containment.
No scan timing guard is shortened. The shortened I2C dwell is itself a
timing change, requiring physical evidence before powering the panel.
Logic-only and bias-only tests do not exercise this SPV path.
