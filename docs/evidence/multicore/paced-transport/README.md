# LowHigh paced transport diagnostic (#124)

This is a focused diagnostics-only increment. It adds a bounded panel-off
operation that repeats the production paced image-phase transport while the
APP core renders, plus a separate `BOUNDED` render workload. It does **not**
qualify LowHigh multicore operation and does not satisfy the five-minute
sustained paced requirement: every paced attempt aborted on its first failure,
as required, before accumulating five minutes.

## Identity and layout

See [identity.txt](identity.txt) and [symbols.txt](symbols.txt). The exact
firmware ELF is `0995f85d00a0bee6b44fc16371a826c956fa7eac4f21968e6dd2fff4764a1de0`
with `Cargo.lock` `bc56f54c...`; source code is from the firmware commit recorded
in `identity.txt`; the archive is based on `a09b7f6`. Placement checks passed
for the archived symbol table; the ELF was flashed and each log is a fresh
boot. No powered test was performed.

## Diagnostic and bounded workload

`ARM <MODE> PACED [EVENODD|LOWHIGH]` and `ARM <MODE> PACED_INVERT
[EVENODD|LOWHIGH]` run one 60-second bounded paced diagnostic in a single
boot. `RENDER` remains the unrestricted control. `BOUNDED` is a separate
render-only workload: one-row draw/readback/restore chunks with a 100 ms
internal-RAM pause, distributed immutable-shared verification across chunks,
and no 2 MiB stress sweep. `STRESS` and `RENDER` are unchanged.

The operation starts the existing logic-only session once, repeats the
EXPLICIT image-phase sequence with the existing pad samples, cadence checks,
`CycleReport` maxima/minimum margin, and production launch/progress guards,
and calls a per-phase sample callback. At each verified five-second window it
checks APP progress and shared-memory integrity, verifies the shared region in
small chunks, and only then feeds the independent RTC WDT. Any error or false
window check aborts immediately, runs checked cleanup once, retains Faulted,
and never retries. Cleanup and all existing guards are unchanged.

## Short-test results (exact final ELF)

| Test | Command | Result |
| --- | --- | --- |
| Bounded NORMAL control | `ARM BOUNDED NORMAL LOWHIGH` | `operation_ok=true`; max refill 1627 us, min margin 213 us, max late 1 us, max handoff 184 us |
| Bounded INVERT control | `ARM BOUNDED INVERT LOWHIGH` | `operation_ok=true`; max refill 1628 us, min margin 213 us, max late 1 us, max handoff 186 us |
| Unrestricted RENDER paced control | `ARM RENDER PACED LOWHIGH` | Aborted at block 1, pre-start `Handoff` us=2140 (late 20 us); 2 completed phases had max refill 1674 us, min margin 209 us |
| Bounded paced NORMAL 1 | `ARM BOUNDED PACED LOWHIGH` | Aborted after 188 phases / 5640 blocks on `Handoff` us=57257 (late 17 us) |
| Bounded paced NORMAL 2 | `ARM BOUNDED PACED LOWHIGH` | Aborted after 35 phases / 1050 blocks on `Handoff` us=48771 (late 11 us) |
| Bounded paced INVERT 1 | `ARM BOUNDED PACED_INVERT LOWHIGH` | Aborted after 129 phases / 3870 blocks on `Handoff` us=33940 (late 20 us) |
| Bounded paced INVERT 2 | `ARM BOUNDED PACED_INVERT LOWHIGH` | Aborted after 20 phases / 600 blocks on `Handoff` us=59377 (late 17 us) |

Completed bounded paced phases all stayed inside the production limits:
max refill 1628-1629 us, min margin 205-207 us, max late 1-7 us, max handoff
186-191 us. Every failure was in the pre-start slot wait (`reason: Handoff`),
with `us = block * 2120 + late` and `late` 11-20 us: above the bounded
10 us spin limit and inside the 20 us ready-window lateness limit. No
`ProducerLate` or pad/memory failure occurred in the bounded paced runs.
Single-phase bounded controls were accepted by `check_probe.py`; see
[control-check.json](control-check.json). Raw normalized logs and the derived
summary are in [logs/](logs/) and [short-test-summary.json](short-test-summary.json).

## Handoff investigation

The logs report `APP observed HAL map episodes=50` and a pre-operation PRO
internal gap maximum of about 4738 cycles (~19.7 us at 240 MHz; unrestricted
RENDER probe 5538 cycles / four gaps >20 us). The documented WDT-3.15 level-4
handler runs every 20 ms, costs up to roughly 20 us per core, and preempts
level-3 critical sections. The failures match bounded handler preemption
during the launch slot spin: fill margins were healthy, no APP error was
recorded, and `frame_ok`, shared checks and final cleanup were healthy. An
exploratory IRAM-resident slot-wait helper (not retained in this ELF and
reverted) did not remove the Handoff overshoot. A 100 ms APP pause (this
`BOUNDED` mode) did not remove it either, so additional APP throttling alone
is not a fix. No interrupt masking, guard relaxation, clock/waveform change or
handler bypass was attempted.

Because the guarded launch still requires a bounded spin wait and the
mandatory level-4 service can preempt that wait, continuous five-minute paced
operation is currently a qualification blocker. The abort-on-first-failure
requirement was preserved; no retry/continue mode was added.

## Next steps

- Decide on an architectural handoff/launch change that meets the existing
  timing guards without a preemptible spin window, or obtain an explicit
  design decision on handler/guard interaction. Do not widen the guards.
  The origins of the 10/20 us bounds and a comparison of feasible options are
  in [launch-handoff-analysis.md](../../../launch-handoff-analysis.md).
- After that, run the required five-minute paced matrix across fresh boots for
  NORMAL/INVERT and establish the contention envelope (burst size, duty cycle,
  read/write mix, phase) with RENDER/STRESS retained as separate controls.
- `#124`, `#103` and `#108` remain open/blocked; no multicore qualification or
  powered testing is claimed.
