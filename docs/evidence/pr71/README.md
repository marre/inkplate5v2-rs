# PR 71 hardware evidence

**2026-12-18 · Logic-only counts pass 1–720 rows on one ESP32 v3.1 board.
Physical timing and powered stages remain open.** Earlier trials counted
only one row for multi-row explicit chains. The cause was the classic
ESP32 `I2S_CONF1_REG` `TX_STOP_EN` auto-stop bit in the explicit 16-bit
profile: with multiple descriptors the parallel output froze after row 0
while the DMA continued through the chain at the programmed cadence.
Clearing `TX_STOP_EN` (CONF1 `0x189` → `0x89`) restored exact expected
counts. The native 8-bit transport/profile remains unchanged. See the
[qualification procedure](../../uniform-logic-qualification.md#2026-12-18-root-cause-and-resolution).

## Root cause evidence

| Build | Result | Logs |
| --- | --- | --- |
| `f5bfe86…` diagnostic, `TX_STOP_EN=1` | 3-row and 32-row chains failed with one-row counts. The 32-row end snapshot reached the final EOF descriptor while all 145 CPU pad samples saw no lane transitions (`saw_high=2`, `saw_low=29`, `transitions=0`) across ~834 µs. | [3 rows](f5bfe86-3.log), [32 rows](f5bfe86-32.log) |
| `a89372b…` control, `TX_STOP_EN=0`, same heavy diagnostics | Fresh-boot runs 1, 2, 2 AA, 2 REPEAT, 3, 4, 8, 16, 32 and 720 all returned Ok with exact expected counts; 3-row pad sample showed active lanes and 32-row tally recorded 145 samples, 89 transitions. | [1](a89372b-1.log), [2](a89372b-2.log), [2 AA](a89372b-2-aa.log), [2 REPEAT](a89372b-2-repeat.log), [3](a89372b-3.log), [4](a89372b-4.log), [8](a89372b-8.log), [16](a89372b-16.log), [32](a89372b-32.log), [720](a89372b-720.log) |
| `af6d141…` final lean candidate | All staged fresh-boot runs and repeats passed exact counts; progressive in-flight samples and active pad tallies for 4–720 rows. | see below |

## Final candidate staged results

Verified ELF SHA-256
`af6d141c070a4bfe204f40347f76082866e36f986f6284650b0752708f99e1e5`,
Cargo.lock SHA-256
`dfc1ea574a14384e0f3f0f3e222c94f8dc1e5e4c0d1851850429794eae7ada63`,
source HEAD `d4a2fe6` plus source-diff SHA-256
`b4e464dac3df244f27e5884a258c77f93874fb92b64139a8632be2e4d87e3c00`.
Each command ran on a fresh boot after `Initialize: Ok(()); state=Idle`;
all ended `state=Faulted`; Ok includes verified handover and digital
cleanup.

| Command | Rows | CL | SPH-low | LE | D0 high | D1 high | chain µs | Log |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| `ARM UNIFORM 1` | 1 | 336 | 320 | 1 | 320 | 0 | 225 | [af6d141-1](af6d141-1.log) |
| `ARM UNIFORM 1` repeat | 1 | 336 | 320 | 1 | 320 | 0 | 225 | [af6d141-1-repeat](af6d141-1-repeat.log) |
| `ARM UNIFORM 2` | 2 | 672 | 640 | 2 | 320 | 320 | 224 | [af6d141-2](af6d141-2.log) |
| `ARM UNIFORM 2 AA` | 2 | 672 | 640 | 2 | 0 | 640 | 225 | [af6d141-2-aa](af6d141-2-aa.log) |
| `ARM UNIFORM 2 REPEAT` | 2 | 672 | 640 | 2 | 0 | 640 | 226 | [af6d141-2-repeat](af6d141-2-repeat.log) |
| `ARM UNIFORM 3` | 3 | 1008 | 960 | 3 | 0 | 960 | 225 | [af6d141-3](af6d141-3.log) |
| `ARM UNIFORM 4` | 4 | 1344 | 1280 | 4 | 0 | 1280 | 248 | [af6d141-4](af6d141-4.log) |
| `ARM UNIFORM 8` | 8 | 2688 | 2560 | 8 | 0 | 2560 | 345 | [af6d141-8](af6d141-8.log) |
| `ARM UNIFORM 16` | 16 | 5376 | 5120 | 16 | 0 | 5120 | 537 | [af6d141-16](af6d141-16.log) |
| `ARM UNIFORM 32` | 32 | 10752 | 10240 | 32 | 0 | 10240 | 925 | [af6d141-32](af6d141-32.log) |
| `ARM UNIFORM 32` repeat | 32 | 10752 | 10240 | 32 | 0 | 10240 | 924 | [af6d141-32-repeat](af6d141-32-repeat.log) |
| `ARM UNIFORM 720` | 720 | 45312 | 33792 | 720 | 0 | 33792 | 17478 | [af6d141-720](af6d141-720.log) |

720-row totals are modulo 65536. `chain_us` includes diagnostic
polling/sampling overhead and is not a row-cadence measurement. Pad
tallies are CPU samples, not edge counters: 4–720-row logs observed both
lane levels and transitions, while 3-row had only four samples and
missed SPH-low despite PCNT counting 960. One/two-row chains record only
the completion sample. No scope or logic analyzer was available; physical
timing, rail/analog behavior, the XSTL 320-versus-240-cycle discrepancy,
trailing guard emission and optical equivalence remain unverified. Bias,
OE, GMODE, SPV, PWRUP and VCOM remained inactive; no refresh was
requested.

## Earlier qualification trials (superseded by resolution)

| Question | Evidence | Conclusion |
| --- | --- | --- |
| Was the extra clock observed during shutdown? | [Original release](2761882-1.log), [revised handover](a3f6eaa.log) | The first run changed from 336 to 337 during cleanup. The revised handover passed on short chains. |
| Did the 32-row operation finish as quickly as one row? | [Descriptor checks and timing](5e69421.log) | It took 889 µs versus 145 µs for one row. The difference matches 31 nominal row periods. |
| Were counts lost only at the final read? | [In-flight samples](86e8c59.log) | CL and LE were already at 336 and 1 at 162 µs and stayed there at 329 and 611 µs. |
| Did alternating addresses fix the 32-row failure? | [Alternating slots 0 and 2](e8e5ace.log) | No. The experimental change was reverted. |
| Can identical data or a repeated address work at two rows? | [Identical data](a9fa15a.log), [shared address](46b92c6.log) | Yes. Both short controls passed. |

## Verification

On the final source: rustfmt, Clippy `--all-targets -D warnings`, default
host tests (149 lib tests plus integration/doc tests),
`transport-profile,lean-transport` lib tests (152), uniform-feature lib
tests (149), ESP32 library check, and release builds for the CI demo
feature matrix plus `uniform_logic` passed. Cargo warned about the unused
`embedded-graphics-core` build dependency. CI and independent Codex review
on the exact final head remain required before merge. The complete
procedure and limits are in the
[qualification document](../../uniform-logic-qualification.md).
