# Explicit uniform logic-only qualification

Status: prepared on branch `experiment/explicit-uniform-logic`; **no routed
test is authorized by this document**. The operator must review the exact
commit, complete CI and independent Codex review, verify board/jumper
configuration and recovery backup, and explicitly authorize a logic-only
session before sending any `ARM UNIFORM` command.

This is a separate, single-core follow-up to the detached explicit-frame
experiments. It never enables bias, OE, GMODE or SPV and never starts a
refresh. It uses the existing checked board initialization/standby contract,
logic supply and clock gate only, and leaves the controller Faulted after
every attempt. The production transport remains the default/fallback.

## Datasheet timing review (ED052TC4 v2.0, 2017-11-30)

Source: E Ink ED052TC4 technical specification v2.0, pages 6–13, public
copy `ed052tc4_final_ver_2.pdf`. Pin 40 is XSTL (source start pulse), pin
45 is SPV (gate start pulse), pin 12 is XCL (source clock), pin 6 is CKV
(gate clock), pin 11 is XLE (source latch), pins 7–10/41–44 are D0–D7.
On this board GPIO33 `SPH` is the XSTL net, GPIO32 `CKV` is CKV, GPIO2
`LE` is XLE, GPIO0 `CL` is XCL, and D0–D7 are the eight data pins.

| Requirement | Datasheet | Current explicit word schedule | Assessment |
| --- | --- | --- | --- |
| XCL cycle `tcy` | min 16.67 ns, typ 50 ns, no max listed | 16 MHz requested = 62.5 ns | Above minimum; slower than typ; scope measurement still required |
| D0–D7 setup/hold | min 8 ns each | data held across the two FIFO halves; changes at pair boundary | Scope must measure setup/hold; not established by PCNT |
| XSTL setup `tstls` | 0.5–0.8 · tcy | SPH low starts before active clocks | Nominal setup fits, actual edge timing unmeasured |
| XSTL hold `tstlh` | 0.5 · tcy to 240 · tcy − tstls | SPH low for 320 XCL periods (~20 µs at 16 MHz) | **Exceeds datasheet upper bound** (240·tcy−tstls ≈ 14.95 µs); functional 336/320/1 counts and accepted optical output are not electrical compliance |
| XLE on delay / high / off | ≥3.5 · tcy (~219 ns), ≥300 ns, ≥200 ns | 1 µs CKV-low delay, 1 µs LE high, 1 µs low | Nominal minimums met; scope required |
| CKV `fckv`, `twL`, `twH` | max 200 kHz; low/high min 0.5 µs | ~21 µs high / 3 µs low per 24 µs row; ~41.7 kHz | Nominal limits met |
| SPV setup/hold | min 100 ns; max twH−100 ns | SPV not asserted in this row-only path | Vertical-start qualification remains a separate gate |
| Output setting time `tout` | max 20 µs (±30 mV, 200 pF) | back-to-back 24 µs row cadence in finite chain | Interpretation relative to XLE/row boundary is unresolved; do not claim compliance or grayscale exposure equivalence |
| Power order | VDD/VSS, VNEG/VPOS/VCOM and gate rails sequenced; 0.5 s discharge point | existing checked logic-only activation; no bias rails or OE | Digital indicators only; no analog rail measurement in this test |

The XSTL hold conflict is the concrete SPH/XSTL issue: our validated
pulse counts count 320 XCL periods with SPH low, while the datasheet limits
the XSTL low window to at most 240·tcy − tstls. These are not electrically
equivalent claims. Record the scope-measured low width and resolve with the
panel/vendor before claiming ED052TC4 timing compliance or changing the
production schedule. Likewise do not equate the finite 24 µs row cadence
with the vendor grayscale image cadence or optical exposure.

## Signal routing and lane map

Candidate word bits: D0..D7 = bits 0..7, SPH/XSTL = bit 8, LE = bit 9,
CKV = bit 10, CL/XCL = bit 11, remaining bits zero. In the classic ESP32
16-bit LCD mapping these become `I2S1O_DATA_8..DATA_19`:

- D0..D7: GPIO4, GPIO5, GPIO18, GPIO19, GPIO23, GPIO25, GPIO26, GPIO27
  -> `I2S1O_DATA_8..15`
- SPH/XSTL: GPIO33 -> `I2S1O_DATA_16`
- LE/XLE: GPIO2 -> `I2S1O_DATA_17`
- CKV: GPIO32 -> `I2S1O_DATA_18`
- CL/XCL: GPIO0 -> `I2S1O_DATA_19`

Ordering: board initialization performs checked standby and parks every
scan pad with output/input disabled, no pull and low latch. On an armed
command the controller enables the clock gate and 3.3 V logic supply via
`enable_for_refresh`, verifies bias/OE/GMODE/SPV/PWRUP/VCOM inactive via
`verify_refresh_logic`, applies the explicit local I2S profile while pads
remain detached, checks DMA quiescence, connects all routes with output
drivers disabled, then enables the drivers. On completion or any error it
suppresses display controls, stops DMA and detaches every pad before
checked recovery/shutdown. All outcomes leave `State::Faulted`.

## Commands and test paths

One command per fresh boot/reset; after any attempt the controller is
Faulted. `STATUS` is read-only and `RECOVER` attempts containment without
rearming. No command is accepted while Faulted.

| Command | Rows | Descriptor/data plan | PCNT expected (16-bit) |
| --- | ---: | --- | --- |
| `ARM UNIFORM 1` | 1 | slot 0 = 0x55; slot 1 = 0xaa unused slot trap; one descriptor, EOF only | CL=336, SPH-low=320, LE=1, D0=320, D1=0 |
| `ARM UNIFORM 2` | 2 | two distinct staged rows: slot 0 = 0x55, slot 1 = 0xaa; descriptor 0→slot 0, 1→slot 1, EOF last only | CL=672, SPH-low=640, LE=2, D0=320, D1=320 |
| `ARM UNIFORM 32` | 32 | 32 descriptors all → slot 0 = 0xaa; slot 1 = 0x55 unused trap; EOF last only | CL=10752, SPH-low=10240, LE=32, D0=0, D1=10240 |
| `ARM UNIFORM 720` | 720 | 720 descriptors all → slot 0 = 0xaa; slot 1 = 0x55 unused trap; EOF last only | modulo 65536: CL=45312, SPH-low=33792, LE=720, D0=0, D1=33792 |

The unused slot-one pattern exposes a descriptor that points at the wrong
slot in the uniform cases (D0/D1 counts change). The two-row case validates
distinct staged row buffers and descriptor boundary/EOF placement; scope
must confirm the actual row order because total D0/D1 sums cannot prove
order. `UniformCounts` uses the classic ESP32 16-bit PCNT wrap; for the
720-row case PCNT values are compared modulo 65536, while the scope plan
must independently count exact edges (raw CL=241920, SPH-low=230400,
LE=720, D0=0, D1=230400). Host tests decode the emitted wire rows and
verify every expected count and Plan entry/boundary.

## Operator scope and counting plan

PCNT units count CL rising edges, CL rising edges with SPH low, LE rising
edges, and CL rising edges with D0 high or D1 high. Connect a multi-channel
scope before arming, with D0–D7, CL/XCL, SPH/XSTL, CKV, LE/XLE, SPV and
(the expander/PMIC digital points as accessible) OE, GMODE, PWRUP, VCOM.
Trigger on CKV/CL for each command and capture:

1. Idle/detached baseline: no pad drive, no clock, no high controls.
2. Route assertion: no unexpected high on CL/SPH/LE/CKV/data; verify all
   12 lane mappings match the table above; confirm SPV/OE/GMODE/PWRUP/VCOM
   remain inactive.
3. Every row: exact 336 XCL rising edges, 320 XCL edges with XSTL/SPH low,
   one XLE pulse; measure XSTL low width and setup/hold against the
   datasheet caveat above; measure XLE delay/high/off; CKV frequency and
   pulse widths; data D0..D7 levels/setup/hold; observe row/descriptor
   boundaries and the 1-row vs 2-row asymmetric boundary; verify the
   32/720 uniform chain repeats one row and does not jump to the unused
   slot pattern.
4. End of chain and route release: capture the final LE/CKV/SPH edge,
   DMA stop, output disable and route disconnect; verify no trailing clock
   or data burst, no unexpected drive, pads return low/high-impedance, and
   OE/GMODE/SPV/PWRUP/VCOM never assert. This physical route-release
   behavior is not observable by PCNT windows and must be checked by scope.
5. Shutdown: confirm digital shutdown evidence in serial and, where
   accessible, rail decay after the guarded dwell. Digital indicators are
   not analog rail measurements.

## Staged authorization procedure

1. Verify exact commit, green CI and completed independent Codex review;
   confirm board revision/jumpers, backup/recovery, and that the operator
   explicitly authorizes logic-only routed testing. Do not run any test
   from an unreviewed build or without the scope plan.
2. Build and record ELF identity:

   ```sh
   cargo +esp build --release --example uniform_logic --features explicit-uniform-logic --target xtensa-esp32-none-elf -Zbuild-std=core
   espflash flash --port /dev/ttyUSB0 --baud 115200 --monitor --log-format serial <ELF>
   ```

3. Confirm `Initialize: Ok(()); state=Idle`, PSRAM not used, no panel
   power action at boot, and the command menu. Do not send any ARM command
   until the scope is connected and armed.
4. Run `ARM UNIFORM 1` first. Stop immediately on any count mismatch,
   scope violation, unexpected clock/control level, fault or uncertainty.
   Record serial report, ELF hash, toolchain/lockfile and full scope
   captures. Do not retry an uncertain operation.
5. Reset before each subsequent row count; run 2, 32 then 720 only after
   the previous path passes. For 720, compare PCNT modulo 65536 and exact
   scope edge totals. A successful command reports the `UniformLogicReport`
   counts and ends `state=Faulted` with verified digital shutdown; reset is
   still required before another run.
6. Only after logic-only counts, route assertion/release, physical timing
   and shutdown evidence are reviewed may a separate bias/OE/SPV vertical
   start stage be proposed. This document grants no bias, OE, SPV,
   powered-refresh or optical authorization. Preserve the existing
   production transport as the fallback; do not merge this experiment on
   detached/benchmark evidence alone.
