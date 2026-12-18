# PR 71 hardware evidence

**2026-12-18 · Blocked at 32 rows.** The latest [two-row run](46b92c6.log)
passed on one ESP32 v3.1 board. Both descriptors could use the same
0xaa buffer and still produce 672 CL, 640 SPH-low, two LE, zero D0-high
and 640 D1-high counts. The last [32-row run](e8e5ace.log) produced
only one row of counts before GPIO0 release.

## What the trials isolate

| Question | Evidence | Conclusion |
| --- | --- | --- |
| Was the extra clock observed during shutdown? | [Original release](2761882-1.log), [revised handover](a3f6eaa.log) | The first run changed from 336 to 337 during cleanup. The revised handover passed on short chains. |
| Did the 32-row operation finish as quickly as one row? | [Descriptor checks and timing](5e69421.log) | It took 889 µs versus 145 µs for one row. The difference matches 31 nominal row periods. |
| Were counts lost only at the final read? | [In-flight samples](86e8c59.log) | CL and LE were already at 336 and 1 at 162 µs and stayed there at 329 and 611 µs. |
| Did alternating addresses fix the 32-row failure? | [Alternating slots 0 and 2](e8e5ace.log) | No. The experimental change was reverted. |
| Can identical data or a repeated address work at two rows? | [Identical data](a9fa15a.log), [shared address](46b92c6.log) | Yes. Both short controls passed. Neither qualifies a longer chain. |

All sessions reported successful digital cleanup. The logs cannot resolve
whether the plateau originates in the output or counter path. Physical
timing, rail voltage and optical behavior remain unverified.

## Verification and next experiment

The 46b92c6 build passed 157 default tests, 162 transport-profile/lean
tests and 147 uniform library tests locally. Formatting, Clippy and the
ESP32 release link passed. Cargo warned about an unused build dependency.
[GitHub Actions run 50321126952](https://github.com/marre/inkplate5v2-rs/actions/runs/50321126952)
passed both host and classic ESP32 jobs on 6b553ea, which added the
hardware record to that build.

The next proposed control is three descriptors pointing to slot zero.
This is the shortest list where descriptor 1 links onward. Keep the 0x55
trap in slot one and EOF only on descriptor 2. Expected counts are 1008 CL,
960 SPH-low, three LE, zero D0-high and 960 D1-high. This control is
unimplemented and untested. Keep the 720-row and powered stages closed.
See the [qualification procedure](../../uniform-logic-qualification.md)
for build identities, authorization, shutdown and stop conditions.
