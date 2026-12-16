# Classic ESP32 I2S1 transport

Use the unmodified esp-hal revision [7d89defe15b838fd0171f168c84c5d684748b65a](https://github.com/esp-rs/esp-hal/tree/7d89defe15b838fd0171f168c84c5d684748b65a).

## Ownership and initialization

The private transport splits BoardResources into I2C tokens and pending scan tokens without accessing hardware. The future constructor can initialize and inspect the shared I2C owner first, and retain scan tokens on preflight failure. Only after verified standby may it configure the actual scan pads. The detached scan owner checks DMA capacity before any configuration, retains the HAL I2sParallel and clock guards, and uses NoPin placeholders for the eight data routes and clock. Actual pads are parked with GPIO output/input disabled, no pull and low output latch. No panel GPIO is routed to I2S.

The pinned HAL's [I2sParallel implementation](https://github.com/esp-rs/esp-hal/blob/7d89defe15b838fd0171f168c84c5d684748b65a/esp-hal/src/i2s/parallel.rs) owns the peripheral and directional clock guards. Its normal constructor configures and connects its supplied outputs. Do not bypass these clock guards or hand over real panel pins at this stage. The detached owner is private and not connected to a live board constructor.

The DMA buffer is supplied by the caller; exact 336-byte packed rows are staged using the HAL's fill API, which sets descriptor length. No second lane permutation is applied. No DMA transfer is started, and the generic HAL parallel configuration is not claimed to be the verified ED052TC4 configuration.

## Remaining transfer work

- Configure the documented I2S LCD 8-bit mode, BCK routing and validated sample clock while pads remain detached, without changing shared system-clock ownership.
- Implement bounded DMA start, EOF, transmitter-idle and stop. A HAL send/wait wrapper alone is not sufficient if internal waits are unbounded.
- Retain exclusive buffer/descriptor ownership until transmission is stopped, including on timeout; isolate and review any unsafe register access.
- Establish powered idle pads only after logic supply verification; detach and quiesce in the owning power lifecycle.
- Integrate SPV using the existing shared I2C owner and execute the panel timing boundaries in order. Verify digital power state before each frame.
- Validate a logic-only row and frame on hardware before authorized bias or optical tests.

Provenance: original Apache-2.0 ownership code using the pinned HAL public APIs and documented fixed board mapping. The regression baseline provides functional requirements; no GPL source imported. Target compile checking is required. No register-level transfer, electrical validation or measured output timing is claimed.

## Fixed scan profile

The detached owner now has an isolated register configuration method. It checks the HAL-selected PLL clock and 5 + 0/1 module divisor before and after the operation, refuses TX/RX start bits, and never writes CLKM_CONF or system clocks. The pinned HAL parallel clock calculation uses MCLK = 2 × sample rate and BCK divisor 2 for eight bits; for 16 MHz the classic ESP32 PLL160 source gives divisor 5. Confirm the readback on the board rather than assuming clock selection.

The local profile is derived from the [MIT MicroPython I2S reference](https://github.com/SolderedElectronics/Inkplate-micropython/blob/7496fca35f6ccce1acccb6efdf4bce5a15e42df9/firmware/usermods/inkplate/display/epd_i2s.c) and the independently recorded successful Inkplate 5 Gen 2 register observations. CONF=0 (stopped, right-first clear), CONF2=0x22 (LCD mode, WRX2), SAMPLE_RATE_CONF=0x00208082 (8-bit, BCK divisors 2), FIFO_CONF=0x00183041 (forced FIFO modes, TX mode 1, thresholds 1 and descriptor enable), CONF1=0x108 (TX PCM bypass and auto-stop), CONF_CHAN=9 (both modes 1), TIMING=0. Auto-stop is intentionally on for single rows, as observed in the successful board-specific regression; the MIT reference warns about corruption on other board variants and leaves it off there. Do not generalize this profile to other boards or repeated DMA frames without validation.

Each programmed word is read back. The root lint is deny(unsafe_code), with one local allow on the register module for PAC raw writes. The unsafe block is justified by exclusive I2S1 ownership, detached pins, fixed configuration values and absence of an active transfer. No DMA or routing API is added; the next integration must enforce the configured/stopped state and retain the buffer until DMA is known stopped. No GPL source imported or new hardware validation claimed.

## Bounded single-row transfer

The private detached owner now has Unconfigured, Ready, Staged and Faulted states. Only Ready/Staged may modify the static DMA buffer, and only Staged may transfer. Configuration or transfer failures latch Faulted; no restart or buffer release API exists. The HAL validates burst configuration and prepares descriptors. The classic ESP32 link address is checked before reducing it to 20 bits. Configure only I2S-local DMA state, preserving HAL clock ownership.

Stop the transmitter and request DMA link stop before resetting; require established DMA quiescence and TX idle with a bounded wait. Hold TX_RESET for 1 us (the pinned HAL documents the minimum module-clock period). Clear observed stale interrupts, enable bursts with no automatic descriptor write-back, start DMA then TX, poll descriptor EOF and errors, notify the EOF boundary, separately wait for transmitter idle and then request link stop. A fence precedes transfer and buffer reuse. Each wait has a 25 ms monotonic deadline plus a finite poll cap. A failed transfer attempts stop and retains the primary and stop results, but even successful cleanup cannot rearm the faulted owner. Static DMA backing memory remains owned; no safe code path reuses or returns it after an uncertain stop. Callbacks are private timing placeholders and must not touch DMA; the next integration must bind these to direct-pin operations.

Sources: [pinned HAL DMA engine](https://github.com/esp-rs/esp-hal/blob/7d89defe15b838fd0171f168c84c5d684748b65a/esp-hal/src/dma/engine/i2s.rs), [HAL DMA buffer API](https://github.com/esp-rs/esp-hal/blob/7d89defe15b838fd0171f168c84c5d684748b65a/esp-hal/src/dma/buffers/mod.rs), the MIT MicroPython reference above, and observed board regression requirements. No GPL source import. The actual DMA completion/idle semantics, timeout behavior, clock edges and reset timing require logic-only hardware validation; no powered panel or real GPIO routes are enabled here.

## GPIO routing and direct row control

The scan owner now routes D0–D7 to I2S1O_DATA_0–7 and CL to I2S1O_BCK using the pinned HAL public GPIO matrix APIs. LE, CKV and SPH remain direct GPIO. Route only after the owning power controller has verified logic and clock gate, and while bias and OE remain off. Check DMA quiescence and transmitter idle before connecting pads. On quiescence request stop and always detach every physical output even if stop fails; a failed DMA transfer remains faulted and its buffer unavailable. Normal verified stop may return a healthy owner to Ready for the next refresh. Direct row-start, DMA EOF and post-idle latch edges are now bound to the owned pins, not arbitrary callbacks. Preserve the three explicit 1 us latch guards. Vertical SPV remains with the shared I2C owner and will be wired in the frame integration. This is still a private implementation, not a live constructor or power activation path. Provenance: board resource map, pinned esp-hal GPIO public API, MIT MicroPython reference and previously validated timing requirements. No GPL source import. Physical pin levels, drive timing, and stop behavior require hardware validation.

## Complete native frame

The shared power lifecycle now owns the frame operation. The fixed scanner executes vertical-start timing, exactly 720 rows and the 230 us settle. Uniform frames encode one row once; image frames encode each top-to-bottom native row using the selected GrayPhase and DMA packing. Top-to-bottom row order follows the validated EPDPi native-frame observation, rather than the differently oriented MicroPython framebuffer. The conservative 500 ms per-frame deadline is a bring-up limit; bounded per-row and I2C operations remain required. Every frame checks live rails before and after the scan. SPV transitions use the same I2C owner and checked expander state as bias activation; the transport only handles direct timing and packed rows. Any frame failure retains the original error and cleanup report and latches the controller fault. The ESP32 transport implements the private scan-control and frame contracts. No public activation or hardware test yet. This uses ordinary single-row transfers even for uniform frames; the optimized repeated-frame path is deliberately deferred until functional validation. Original Apache-2.0 composition of existing modules.

DMA startup now explicitly waits for the FIFO readiness flag (`TX_REMPTY`, as used by the pinned HAL) with the same bounded deadline and descriptor-error checks, followed by a 1 us guard before establishing row-start signals and asserting TX_START. This removes dependence on incidental software timing. No hardware validation yet.

## First hardware failure: classic ESP32 DMA completion

On the first logic-only test (main b405a825029ad866c8bb3ce2f55553893da4a4f4), initialization passed and routing failed before row zero. The diagnostic build 038325b64ca0bb35d9fff9dfaa7d71de7ec1e273 reported identical initial and cleanup values: OUT_LINK=0, STATE=1 (TX_IDLE), CONF=0, CONF1=0x108, CLKM_CONF=0x00104005, LC_CONF=0x100, INT_RAW=0x2a. Both returned Timeout with the former OUTLINK_PARK predicate false. PMIC digital cleanup succeeded, transport verification failed, and the board remained Faulted. No bias request or successful row count is claimed.

The [classic ESP32 TRM v5.9](https://documentation.espressif.com/esp32_technical_reference_manual_en.pdf#page=440), register 22.13, reserves OUT_LINK bit 31. Section 22.6.2 (page 430) defines OUT_TOTAL_EOF as completion of the transmitting linked lists; section 2.6 describes DMA start as a self-clearing command. The pinned HAL [DMA implementation](https://github.com/esp-rs/esp-hal/blob/7d89defe15b838fd0171f168c84c5d684748b65a/esp-hal/src/dma/mod.rs) uses TotalEof for TX completion, and its [scoped TX buffer](https://github.com/esp-rs/esp-hal/blob/7d89defe15b838fd0171f168c84c5d684748b65a/esp-hal/src/dma/buffers/scoped.rs) prepares a finite descriptor list with EOF on the last descriptor. The [parallel setup and start](https://github.com/esp-rs/esp-hal/blob/7d89defe15b838fd0171f168c84c5d684748b65a/esp-hal/src/i2s/parallel.rs) reset TX/DMA without starting a transfer and warn that TX_IDLE can remain high briefly after TX_START.

Track DMA ownership privately: initially quiescent after the exclusively owned HAL constructor; mark pending before OUTLINK_START, and clear only after fresh total EOF, no descriptor error, transmitter idle, stop/clear and TX_START readback. Verify stale EOF/error bits cleared before starting; guard the initial TX_IDLE window. Release SPH at the existing EOF boundary, then wait for the drain before requesting stop and latching. A failure after a start retains pending ownership even if TX_IDLE is later true. Cleanup still requests stop and detaches pads, but reports DmaUnconfirmed rather than claiming that an abort or timeout released the buffer. No automatic retry, power-sequence change or shared clock change. Tests cover the distinct evidence predicates. Actual completion semantics and exact pulse counts remain hardware validation gates; no code imported from restricted sources.

## First transmitted row: source-start edge latency

The operator's logic-only test of 03b04e8a17e02de1108b65fb95e21bc5aa6cbaf1 (PR #39) reached row zero. Actual pad counts were CL=336, SPH-low CL=336, LE=1; expected CL=336, SPH-low CL=320, LE=1. The firmware stopped with Counts { index: 0 }, Faulted, 613294 us elapsed. Suppression, transport shutdown and digital PMIC recovery all succeeded (final output0=192, output1=254). No subsequent rows, bias, analog measurements or optical result were verified. This is progress beyond the preceding initial stop failure, not a passed logic-only test.

The 16 padding clocks occupy about 1 us at the intended 16 MHz CL rate. The generic bounded wait reads the monotonic timer before returning success, then the caller raises SPH. This adds latency at the critical edge. The MIT [MicroPython I2S reference](https://github.com/SolderedElectronics/Inkplate-micropython/blob/7496fca35f6ccce1acccb6efdf4bce5a15e42df9/firmware/usermods/inkplate/display/epd_i2s.c) documents release immediately on OUT_TOTAL_EOF. The new bounded edge wait samples the start time before TX_START, polls EOF immediately, releases SPH before the final clock read and retains the deadline and finite poll cap. A late EOF can safely deassert SPH but still returns a timeout and cannot permit LE latch or buffer reuse. The TX_IDLE startup guard is moved after SPH release, before the independent idle check. No row layout, clock, power, ownership or accepted-count changes. Host tests establish ordering and timeout behavior; whether this removes enough physical edge latency remains to be measured with the same 32-row logic-only test. No restricted code imported.

## Follow-up: instruction placement and release profile

The operator's next logic-only run, reported after building PR #40 revision 1f73c971d7f4293b6d5d8b4a7f316be563d4ff72, again stopped at row zero with CL=336, SPH-low=336, LE=1, Faulted, 613325 us elapsed. Suppression, transport shutdown and digital PMIC recovery all succeeded. Moving the deadline read after SPH release alone was insufficient. The serial log does not embed a commit ID; the revision is inferred from the preceding build instructions.

The [historical bring-up log](https://github.com/marre/epdpi/blob/22a495983d5052c9d03289d4d4eb15dc0f379b89/firmware/inkplate5v2-bringup/BRINGUP-HISTORY.md#L165-L224) records improved SPH counts when instruction RAM placement and reduced timer polling were introduced, followed by 32/32 and 720/720 passing rows with automatic stop. It does not isolate the effect of IRAM alone. Re-establish those observed build properties: keep the current original bounded start-to-EOF routine in IRAM using the pinned HAL's public ram attribute; force-inline the edge wait and direct pin helpers; match the prior demo release profile (size optimization, fat LTO, one codegen unit, debug info). Timer sampling starts before the row control edges. Preserve pre-start FIFO readiness polling, all reset and latch guards, the documented completion/ownership invariant, and the same 336/320/1 acceptance criteria. No clock or power changes, no restricted implementation copied. RAM placement of the entry point is not proof that every callee or literal resides in RAM or that the firmware can operate with flash cache disabled. Inspect the linked target's actual instruction placement and measure the physical pad counts. Cargo's release profile applies when this project is the build root, not automatically to downstream BSP consumers. Timing under other build profiles, interrupt load and application configurations remains unvalidated.

## Follow-up: one-clock early SPH release

After the IRAM/profile build (f952d271c0b2d8a0d05329c7f641d3e75ac9e3b5, revision inferred from the preceding build command), the operator reported CL=336, SPH-low=319, LE=1 at row zero, 612002 us, Faulted; suppression, transport and power cleanup all OK. This is a material improvement over 336/336/1, but not a passing count. The old project recorded precisely 336/319/1 at 3bf6ff366c52d28135375566f30068617040cf99 and later 32/32 with 320/320 at fa68fa8826ae7117b5eb69b7494affda65ba0aa1. The historical change added post-EOF idle waiting and repeated capture, not an explicit pre-SPH delay; it does not prove a specific cause for the one-edge difference. See the historical bring-up log above.

As a focused logic-only timing experiment, insert a nominal one-source-period core-cycle guard between observed EOF and SPH high, calculated before TX starts from the HAL-reported CPU frequency and fixed 16 MHz source clock (15 CPU cycles at 240 MHz, 62.5 ns nominal). Use the pinned HAL re-export of xtensa_lx::timer::delay, also used by its I2S implementation. This is a short CPU cycle delay, not synchronization to CL; additional software overhead, cache/interrupt effects and PCNT synchronization can change the observed edge. Do not use Delay::delay_nanos: the pinned implementation rounds to microseconds. Preserve bounded EOF and idle checks, exact 336/320/1 acceptance, DMA ownership, reset/latch guards, power sequence and unchanged clock profile. No bias or powered demo is authorized. If repeated measurements do not establish the exact contract, do not increase delays blindly or relax counts: inspect actual linked instructions and physical signal timing before further changes. No restricted source imported. Host tests establish only nominal guard arithmetic.

## Fixed-binary timing characterization

The operator confirmed exact checkout 4168c3fe0cec200afb4bfeb2d3d9a56136832c75 and measured row zero again at 336/319/1 (612000 us, Faulted, all digital cleanup OK). The supplied ELF places start_and_release at 0x400822ac in .rwtext, writes TX_START at 0x40082320, reads interrupt status at 0x40082360, branches on EOF at 0x40082371, executes the CCOUNT delay loop at 0x400823d3–0x400823dc, writes the GPIO set register at 0x400823f8, then calls the deadline clock at 0x400823fd. No call occurs between EOF and SPH high, and the guard was not eliminated. LLVM scheduled guard arithmetic after TX_START. This is disassembly evidence, not measured execution latency or panel-side timing.

The next separately armed diagnostic varies only a bounded nominal cycle guard through a shared start_and_release routine with fixed eight settings and four data patterns each. Compare the 32 measured samples after shutdown; no in-row UART, no arbitrary delay interface, no automatic selection or permanent timing change. D0 and D1 gated CL counts add evidence that the full data payload and zero padding are shifted, independently of SPH gating. They do not prove bit ordering. The normal guard remains one nominal period and the normal 336/320/1 acceptance remains unchanged. The sweep accepts varying SPH counts only in its logic-only experimental path, rejects all other count or transport/logic failures, and locks out the session even on success. No restricted code imported, no bias/OE changes. See demo.md for the staged procedure.

## First uniform-row reuse experiment

The operator-observed functional baseline in PR #41 was 4.769853 s mean full refresh. The EPDPi [historical worklog](https://github.com/marre/epdpi/blob/22a495983d5052c9d03289d4d4eb15dc0f379b89/firmware/inkplate5v2-bringup/BRINGUP-HISTORY.md) reports a separate repeated-frame optimization saving 884376 us of scan time. The current BSP already uses a two-pixel grayscale lookup table. It sends 49 uniform frames and nine image frames. Every uniform frame now stages its first row and repeats the remaining 719 without copying data or reconfiguring the burst layout. The repeat is allowed only after successful finite transfer, fresh EOF, separate idle and stop confirmation. Faulted, detached or pending DMA cannot repeat. The pinned HAL DmaTxBuffer::prepare still runs for every transfer to obtain the descriptor address and transfer configuration. At this pinned revision, the TX descriptor owner and EOF flags are set when the length/burst layout is configured, not by prepare itself (see ScopedDmaTxBuf in the pinned HAL). All local resets, FIFO readiness waits, status clears, descriptor address checks, transfer fences, SPH/LE guards, deadlines and per-frame rail checks are preserved. No circular list, auto-stop changes, raw descriptor writes or relaxed safety checks. Image rows remain independently staged. This is original implementation from this BSP and pinned HAL API; historical EPDPi results are comparison evidence only, not imported implementation. The prior 884 ms gain included a more aggressive scanner and is not a forecast for this change. Strict logic check now sends adjacent pairs of each pattern to test the ordinary and repeat paths, still requiring all 32 rows to match 336/320/1 and both data counts. The guard sweep is unchanged. Require hardware logic-only acceptance before separately authorized bias and optical tests; no performance gain claimed until measured.

## Repeated-row stop-command experiment

The #45 hardware profile measured 1896545 us for 35280 uniform row operations (53.76 us/row) versus the historical EPDPi sender's 1126624 us (31.93 us/row); boundaries differ. Inspection of the [pinned HAL scoped TX buffer](https://github.com/esp-rs/esp-hal/blob/7d89defe15b838fd0171f168c84c5d684748b65a/esp-hal/src/dma/buffers/scoped.rs) shows that descriptor length configuration initializes owner/EOF flags and prepare returns the descriptor head/configuration with conditional cache maintenance, not a per-transfer descriptor reset. Keep prepare and do not bypass HAL buffer ownership.

For immutable repeats only, avoid redundant TX_START-clear and OUTLINK_STOP writes at the beginning of a row. The previous row already passed fresh finite EOF, separate transmitter idle, explicit link stop, TX_START clear, bounded confirmation and latch, and only then entered Completed. The repeat entry requires Completed, routed and no pending DMA. No other owner can start I2S1 between rows. Recheck the same bounded stopped predicate (including dma_pending, TX_START and TX_IDLE) and retain the fence before any reset. Failure returns without resetting and invokes the ordinary explicit stop path with both errors retained. Fresh rows, quiescence and failure recovery still issue the explicit stop commands. No changes to reset order, DMA link preparation, FIFO checks, stale-status rejection, per-row deadlines, SPH/LE guards, frame checks or power sequencing. There are 35231 eligible repeats per refresh; actual savings are unknown. This changes software spacing between rows, so require reviewed strict fresh/repeated logic counts, physical timing evidence as required by the existing gates, separately authorized bias and optical regression before merge. No restricted code imported.

## Logic-only uniform TX-stop experiment

The separate uniform-fast-probe feature exposes only a demo diagnostic.
It uses one prepared finite descriptor per 720 rows, disables TX_STOP_EN
while stopped and starts TX without the separate FIFO-ready wait. The control releases
SPH on observed EOF with zero additional guard, and keeps a nominal 1 us
post-release dwell before explicitly clearing TX_START and stopping the
link. Fresh EOF, descriptor status, TX_START clear, TX_IDLE and a fence
remain required before reusing the immutable descriptor; TX_IDLE following
an explicit stop does not prove that the physical trailing samples drained.
The ordinary 1 us reset and three latch guards remain. Every wait and the
whole batch retain finite deadlines. Restore TX_STOP_EN only after the
successful batch and verified stop; a failed batch faults the owner,
attempts stop and leaves the lifecycle responsible for pad detachment.
No normal frame sender selects this mode.

Historical EPDPi results and the MIT MicroPython epd_i2s.c motivate this
experiment. No restricted source is copied; the implementation extends
our own BSP reset, EOF polling, stop and ownership logic. Free-running
clocks are a deliberate diagnostic difference, not established panel
equivalence. No bias or OE is requested, no vertical start is sent, and
a successful characterization still leaves the controller Faulted.

Build encoded-demo,uniform-fast-probe using the size-optimized release.
Follow the [device validation gates](testing.md#device-validation-gates). Boot to verified Idle and send
ARM UNIFORM FAST CHECK. Four 720-row pattern batches report CL/SPH ranges
and instrumented elapsed time. Reject CL below 336, data mismatch, invalid
SPH counts and LE mismatch; extra clocks and non-320 SPH counts are
characterization only. This is not a production refresh benchmark.
The ordinary strict 336/320/1 check and powered scan behavior are unchanged.
Physical characterization is required before a future PR can consider
using this mode in a refresh.

### Isolating release and stop timing

The [PR #63 operator report](https://github.com/marre/inkplate5v2-rs/pull/63)
identified 9d65533 as the intended build (running ELF hash unavailable).
Each pattern had CL 364–383 and SPH-low 317–317, with expected data and LE.
AA, 55, 00 and FF took 33431, 33373, 33368 and 33367 us respectively with
per-row counters. Digital shutdown was reported verified and state Faulted.
These observations miss the strict 336/320 clock targets.

After the same local checks and operator authorization, use one command per fresh boot
from verified Idle. Repeat the control on the same ELF as the variants.

| Command | Nominal guard after EOF (CL periods) | Dwell after SPH release (us) |
| --- | ---: | ---: |
| `ARM UNIFORM FAST CHECK` | 0 | 1 |
| `ARM UNIFORM FAST G1` | 1 | 1 |
| `ARM UNIFORM FAST G2` | 2 | 1 |
| `ARM UNIFORM FAST G3` | 3 | 1 |
| `ARM UNIFORM FAST D2` | 0 | 2 |

Compare each pattern against its control with identical instrumentation.
G1–G3 test how the SPH-low range responds to the guard. Three nominal
periods at 16 MHz are 187.5 ns, but software overhead and phase can change
the observed count. D2 tests the effect of a longer dwell on total CL
without shortening the original trailing interval. Record both ranges,
elapsed time, ELF hash and shutdown status for every trial. No result
arms a refresh or establishes physical drain.

### Guard 2 stop-delay trials

On 2026-12-16 the attached ESP32 v3.1 ran the release demo from
`b61c6e49c321386b24811465ff615d95672822d0` with `encoded-demo,uniform-fast-probe`
(ELF SHA-256 `b4781c61802bc8f37635f30681b0e9da09621e59993b5882b0a5970aff69271b`,
espflash 4.7.0). Each fresh boot reached Idle. Each trial passed the
data and LE checks for four 720-row batches and reported verified digital
shutdown and Faulted. No bias or refresh was requested.

| Trial | CL range | SPH-low range | Instrumented us/row |
| --- | ---: | ---: | ---: |
| CHECK | 364–393 | 317–318 | 46.28 |
| G1 | 365–385 | 319 | 46.63 |
| G2 | 367–386 | 320 | 47.18 |
| G3 | 368–387 | 321 | 46.97 |
| D2 | 383–412 | 317–318 | 47.35 |

G2 met the SPH target but exceeded 336 CL by 31–50 clocks. To isolate
software delay overhead, repeat `ARM UNIFORM FAST G2` on the new ELF,
then use these one-shot commands on separate verified Idle boots under
the same device validation gates. All retain guard 2.

| Command | Delay after SPH release before requesting stop |
| --- | --- |
| `ARM UNIFORM FAST G2T16` | 16 nominal CL periods via CPU cycles (1 us) |
| `ARM UNIFORM FAST G2T8` | 8 nominal CL periods via CPU cycles (0.5 us) |
| `ARM UNIFORM FAST G2T0` | No added delay |

The last trial measures the software stop path alone. Shorter delays
could truncate padding. Stop testing on any failed check or uncertain
shutdown. If SPH shifts, reestablish the release guard before attributing
differences to the tail. Even an exact 336/320 count cannot establish
the last data edge or latch timing without physical measurement.

### Comparing explicit stop order

On 2026-12-16 the same ESP32 v3.1 ran the release probe at
`8cc3e83376d4d534a070028be6f76222f73397c4` (ELF SHA-256
`2940797759b2fa753afbe41ca2e139d90e965b00c82dd64491ca3fdb19243772`,
espflash 4.7.0, operator override of pre-flash review gates). Each of
G2, G2T16, G2T8 and G2T0 started from Idle and completed 4 × 720 rows
with SPH-low 320, expected data and LE, verified digital shutdown and
Faulted. CL ranges were 367–385, 355–364, 347–356 and 339–348 respectively.
Even without added delay the minimum exceeded the strict target by three.

The next logic-only comparison keeps Guard 2 and changes the order of
the two stop requests after fresh EOF and SPH release. The X trials clear
TX_START before requesting OUTLINK_STOP, as the existing stop routine
does. The T controls request link stop first. Both retain descriptor
error checks, bounded EOF, TX_START and TX_IDLE confirmation and the
fence before clearing dma_pending. No register fields or masks change.

Under the same gates, compare `ARM UNIFORM FAST G2T8` with
`ARM UNIFORM FAST G2X8` (eight nominal periods), then
`ARM UNIFORM FAST G2T0` with `ARM UNIFORM FAST G2X0` (no delay).
Use the same ELF and fresh verified Idle boots. Stop on any failed
check, shifted SPH count or uncertain shutdown. Clearing TX_START
earlier could truncate the tail. Preserve the 336 minimum and require
physical edge measurements before drawing conclusions about drain.

### Decision: retain automatic TX stop

On 2026-12-16, revision 716f675 produced 336–345 CL on all three
G2X0 boots. Min/max alone did not establish how often extra clocks
occurred. Revision `787fcfee17304f115fe18926cee1427da7963071` adds a
per-pattern histogram after the counters pause. Bins 0–15 count CL
336–351 respectively. Bin 16 counts all CL ≥352. Exact minima and
maxima are still reported. Counts below 336 still fail immediately.

The same Inkplate 5 Gen 2 (classic ESP32 v3.1, 40 MHz crystal, 4 MB
flash) ran the release demo with `encoded-demo,uniform-fast-probe`,
Xtensa rustc 1.100.0-nightly (860c29730), esp-hal 7d89defe and espflash
4.7.0. ELF SHA-256
`d7ca5a685da4d6dbcea19d3fc08269c05f2fc67b2cb8ff4ecbfe689d2e5b7e2a`.
Each command started from verified Idle on a fresh boot. Each uniform
run comprised 720 rows each of AA, 55, 00 and FF in that order.

| Command suffix | Boots | Uniform CL observations per boot | Exactly 336 per boot |
| --- | ---: | --- | ---: |
| LOGIC CHECK (automatic stop) | 3 | 336 throughout | 2880 |
| G2X0 | 4 | 743 at 336, 2137 at 345 | 743 |
| G2T0 | 2 | 720 at 339, 2160 at 348 | 0 |
| G2X8 | 1 | 720 at 344, 2160 at 353 | 0 |
| G2T8 | 1 | 370 at 347, 2510 at 352–357 | 0 |

All 11 runs passed SPH-low 320, LE and monitored data checks and reported
verified digital shutdown. Each strict run also passed 32 ordinary rows
and returned Idle. The eight characterization runs ended Faulted as
designed. No bias or refresh was requested.

On each G2X0 boot the four patterns had 2, 1, 22 and 718 exact rows.
Pattern and position were coupled, so this cannot identify a data-dependent
cause. The two zero-delay orders shifted both observed counts by three
clocks while preserving a nine-clock separation. An eight-period delay
still left multiple counts. The timer read in wait_edge after release
is one possible contributor, but these pad counts cannot isolate it.

Reject the tested free-running variants for refresh. Even the closest
variant overshot on 74.2% of rows. A constant delay cannot align both
observed counts by a fixed offset. Keep the existing automatic-stop
path and strict 336/320/1 acceptance criteria. These observations apply
to the tested ELF and do not establish physical setup/hold, rail voltages,
optical equivalence or a production speedup.
