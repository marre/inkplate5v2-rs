# Panel timing and provenance

This original Apache-2.0 timing representation specifies the fixed ED052TC4 control sequence. It is not a hardware transport or a license to energize the panel.

Sources:

- Official MIT [Inkplate MicroPython epd_control.c](https://github.com/SolderedElectronics/Inkplate-micropython/blob/7496fca35f6ccce1acccb6efdf4bce5a15e42df9/firmware/usermods/inkplate/display/epd_control.c#L10): vertical-start edges, nominal 7/10/8/10/18/18 us high intervals, four explicit 1 us low guards. The source documents the issue caused by relying on incidental overhead for nominal zero-duration delays.
- [EPDPi hardware baseline](https://github.com/marre/epdpi/pull/5): observed successful monochrome and grayscale output after explicit CKV low guards; three 1 us latch guards, 230 us inter-pass settle, and DMA EOF distinct from transmitter idle retained as functional regression requirements. No GPL source imported.
- ED052TC4 timing requirements: the existing board investigation identifies minimum CKV pulse widths of 0.5 us and LE high time of 300 ns. Confirm the original panel specification and actual pad timing before release.

## Integration contract

Only a verified powered controller may execute scan timing. The transport must own direct pins and I2S exclusively; SPV is on the shared PCAL6416A bus. Frame start returns SPV and CKV high. The row starts with SPH low and CKV high. At DMA EOF release SPH, then wait for transmitter idle with an independent bounded deadline before lowering CKV and latching LE. Do not reuse the DMA buffer while the peripheral can still read it. Frame settle follows the final row.

Use synchronous busy waits, not a yielding timer, for sub-millisecond guards. The 75 us total programmed vertical-start delays exclude I2C transfers, GPIO overhead and interrupts. The 1 us latch guards and 230 us frame settle likewise describe requested durations only. Real edges, pad counts and optical quality must be compared on the board; host tests cannot establish physical timing.

No source from the GPL EPDPi fork was copied. The timing data is based on the separately MIT-licensed vendor source and previously validated functional timing requirements. The timing module remains private and unconnected to the hardware.

## Explicit cycle decision, 2026-12-18

Use [ED052TC4 V2](https://www.laskakit.cz/user/related_files/ed052tc4_final_ver_2.pdf#page=10)
pp. 9–13, the [AC crosswalk](uniform-logic-qualification.md#datasheet-timing-review-ed052tc4-v20-2017-11-30)
and [detached procedure](evidence/explicit-cycle/README.md) together.
The EOF-driven SPH release above applies to the 8-bit fallback only.

* **Source.** Page 11 references the rising XCL edge. At the requested
  32 Mword/s, low then high samples hold data nominally 31.25 ns on
  either side against 8 ns minima. SPH (XSTL) falls with the first low
  sample. Setup 31.25 ns is exactly the lower bound with zero skew
  margin. Hold 319.5 periods exceeds 239.5. The sum is limited to 240
  periods (15 µs), whereas 320 periods take 20 µs. Slowing CL cannot
  fix a ratio. Page 10 depicts a last-data relationship and labels
  OUT1–OUT1448. Neither that label nor 1280/4 proves a waived limit.
  Vendor EOF release and prior functional counts are separate evidence.
  Obtain vendor clarification on pulse termination and capture of the
  remaining columns before choosing a shorter pulse. Do not truncate
  data or silently reinterpret 240. 16 MHz is the nominal ceiling.
* **Latch.** CKV remains high through 320 active plus 16 zero pad
  clocks. SPH rises at padding. Last padded CL rise to LE rise is
  1.03125 µs, LE high 1 µs, off for at least 1 µs. The table qualifies
  LE width at 1.7–2.1 V. Verify applicability at actual VDD. Page 10
  illustrates clocks around LE. Confirm stopped CL is permitted.
  The 20 µs analog setting specification measured from LE assertion
  at 200 pF does not specify the grayscale exposure. Confirm source
  settling relative to gate selection.
* **Vertical.** Page 11 places SPV low across a falling CKV and the
  next rise. Enforce both 100 ns margins inside the respective high
  intervals and ≤100 ns rise/fall on both signals. Keep FRAME_START
  and checked expander transitions, including variable I2C dwell.
  Four falling edges precede row zero. Its falling edge is fifth,
  consistent with the gate diagram only if the final setup high is
  continuous into the row. No second rising edge is allowed there.
  End row 719 with CKV low, latch and guard, SPH high, LE/CL/data low,
  SPV high, then 230 µs settle. No extra vertical flush assumed.
  Resolve final gate deselection and continuous handover before routing.
* **Exposure.** Uniform row stream 24 µs × 720 = 17.28 ms, well below
  the 85 Hz frame-rate ceiling. #71 reported 17.348–17.474 ms chain
  times in a 49-frame session. All nine image phases, including skip,
  provisionally use 79.625 µs rows, 1911 µs per block. Filler extends
  CKV low, not high. The proposed 2120 µs link slots yield 63.391 ms
  from first scheduled submission through nominal final payload, before
  initial fill, startup, settle and verified frame overhead. Each 24th
  row boundary has a distinct 209 µs nominal gap. This could cause
  banding. Link timestamps, including the 20 µs allowed lateness,
  do not prove fixed TX edges. Reject missed slots, avoid cumulative
  drift, and qualify first/last rows, seams and exposure before adoption.
  [#73](evidence/image-cadence/README.md) measured a different schedule
  without fixed restart slots. No integrated performance result yet.
* **Termination.** Final descriptor only signals EOF. Filler repeats
  the terminal SPH-only word. Require fresh total EOF, independent TX
  idle, no descriptor error, checked stop, fence and expected final
  descriptor address. Never infer output stability across TX reset
  from memory contents. Require no CL, LE, SPH or CKV glitch on reset,
  no stale first word and no lost final edge. Confirm before connecting
  vertical control. Retain the terminal arena even on failure.
* **Power.** Keep all existing supervision and delays. Verify page 12
  power-up minima Tsd/Tdn/Tnp/Tpv/Tvd = 30/100/1000/100/100 µs and
  Tne/Teg/Tgv = 0/1000/100 µs against actual rails. Page 13 requires
  Tdv ≥100 µs, nonnegative Tvg/Tgp/Tpn/Tne, Ted ≥0.5 s at the specified
  −7.4 V point, source rails near ground before VGL shutdown and VGL
  below VCOM during decay. The software dwell cannot certify these.
  No bias or OE authorization follows from a digital pass.

On 2026-12-18 the 2120 µs link-slot schedule completed 58 detached
frames / 319 blocks with max lateness 11 µs, minimum producer margin
41 µs and max handoff 168 µs under the existing 20 µs late / 10 µs spin
bounds and checked stop. The cycle path uses synchronous CPU-cycle
nominal 1 µs guards for its reset/TX_START holds. This is detached
software scheduling evidence only; fixed physical TX edges, handover
seams, panel exposure and the XSTL hold conflict remain unverified.

## XSTL hold contract for the optical proof of concept (2026-12-19)

The concrete blocker is the ED052TC4 v2.0 `tstlh` upper bound
`240·tcy − tstls` (about 14.95 us at 16 MHz) against the 320 XCL periods
(about 20 us) for which XSTL/SPH is low while the 1280 source columns are
shifted. The previously operator-accepted powered 8-bit BSP sent 336
clocks per row with SPH released at DMA EOF plus the nominal source-period
guard, measuring 320 SPH-low clocks and 16 trailing high clocks. Soldered's
MicroPython `epd_i2s.c` and Arduino `UtilI2S.cpp` / `Inkplate5V2Driver.cpp`
use the same 320 active-clock low window with 16 zero padding clocks and a
336-clock row; their `vscan_start` sequence is the same 7/10/8/10/18/18 us
vertical pattern copied into `timing.rs`. The explicit 16-bit word stream
emits the same 320 active pairs with SPH low, then 16 padding pairs with
SPH high and 96 guard words carrying the CKV-low/LE/SPH-high tail. The
countable clock split is therefore functionally equivalent to the prior
successful powered implementation and vendor reference; it is not evidence
that the datasheet upper bound is met.

No oscilloscope or logic analyzer is available. The blocker cannot be
resolved by host tests or PCNT: the datasheet low-pulse width and pad
setup/hold require physical measurement, and a strict 240-period window
would conflict with the 320-clock source shift required by the existing
1280-pixel, 8-bit data mapping and would require vendor clarification or a
different validated waveform/scan schedule. For the initial optical PoC
only, the evidence-based alternative proposed for operator acceptance is a
functional-equivalence timing contract: keep the 336/320/1 row split,
16 MHz XCL nominal (62.5 ns period, above the 16.67 ns minimum), the
encoded 1 us CKV-low/LE/output-off guard sequence, the existing vertical
`FRAME_START`/checked SPV order and 230 us settle, and document the
datasheet upper-bound conflict as an unresolved electrical-compliance
limitation. This is not a silent waiver and grants no electrical
qualification. Strict compliance remains blocked until scope measurement
and vendor clarification establish a compatible contract.

## Powered explicit vertical and handover contract

For the powered explicit PoC the vertical start keeps the existing
`FRAME_START` CKV/SPV cadence. The explicit scan-only SPV transition uses
the six-transaction output/direction/input check path; full polarity,
latch and pull configuration checks remain at every frame boundary.
Shorter SPV I2C reduces the actual CKV high dwell but not the programmed
minimum guards; optical/timing equivalence for the `1128ac1` optimization
still requires operator visual confirmation and scope measurement where
available. CKV is temporarily driven from its owned GPIO latch for that
sequence; an idle/pre-roll word (`0x0500`: CKV and SPH high, LE/CL/data low) is sent
through the explicit word stream first, then the CKV pin is switched from
the GPIO latch to I2S `DATA18` while both sources are high, checked by
`GPIO_FUNC32_OUT_SEL_CFG` readback. Row zero therefore continues from the
final vertical high without a second rising edge. Before each frame a
reset/pre-roll word `0x0100` (SPH high, CKV/LE/CL/data low) is also
verified through the routed logic-only pad sample. Row ends retain CKV
low, LE pulse, SPH high and clock/data low; the frame settles 230 us and
SPV remains high. These are software-sequence and pad-level checks, not
scope measurements.
