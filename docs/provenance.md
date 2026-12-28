# Code provenance and licensing

Status note (current consolidated driver, `df29cc5`): the delivered crate
contains the explicit 16-bit DMA refresh path, power supervisor, framebuffer
and diagnostics feature. Sections below describing retired native/experiment
surfaces are retained as provenance and measurement history; their code is
archived in Git/PR history and was not imported from restricted sources. The
MIT waveform notice and Apache-2.0 original-code policy are unchanged.

The project aims to distribute its original code under Apache-2.0. Compatible third-party components retain their applicable licenses and notices. This policy is a practical engineering safeguard, not a legal opinion.

## Rules

1. Do not copy or translate EPDPi source (GPL-3.0) or vendor Arduino/EPDiy source (LGPL) into Apache-licensed modules. A new repository, language, or renamed symbols do not establish new licensing rights.
2. Author-owned contributions may be reused only after authorship, rights and independence from restricted upstream material have been established. A commit author's name alone is not proof.
3. Derive implementations from public hardware specifications and independently established functional requirements. Record source URLs, revision, relevant facts and any uncertainty. Prior exposure to existing code means this is not a formal clean-room claim.
4. For compatible third-party source, record exact revision, file, license, modifications and required notices before importing. Keep copyright and attribution intact. Audit direct and transitive dependencies before release.
5. Treat waveform data as a separate provenance question. Do not import tables from the GPL/LGPL implementations solely because they describe hardware behavior. Seek a documented compatible source, permission or independently established data before including them.
6. If provenance cannot be established, leave the feature blocked. Do not silently relax the license requirement.

## Source register

| Source | Intended use | Status |
| --- | --- | --- |
| [EPDPi fork PR #5](https://github.com/marre/epdpi/pull/5) | Hardware regression baseline, observed results | No source import authorized |
| [FastEPD](https://github.com/bitbank2/FastEPD) | Candidate compatible algorithms or board support | Verify exact source revision and notices before reuse |
| [esp-hal 1.3.0](https://github.com/esp-rs/esp-hal/tree/esp-hal-v1.3.0) | Hardware dependency and documented interfaces | MIT OR Apache-2.0; crates.io checksum `e4674fd3…f88f`; no local patch |
| [defmt 1.1.1](https://github.com/knurling-rs/defmt/blob/defmt-v1.1.1/defmt/Cargo.toml) | Optional portable formatting dependency | MIT OR Apache-2.0; no imported source or logger backend; transitive dependency audit before release |
| [embedded-graphics](https://github.com/embedded-graphics/embedded-graphics) | Graphics interfaces | Audit version/license before adding |
| [Soldered Inkplate Arduino library](https://github.com/SolderedElectronics/Inkplate-Arduino-library) | Hardware reference only | No code/table import authorized |
| [Soldered Inkplate MicroPython](https://github.com/SolderedElectronics/Inkplate-micropython/tree/7496fca35f6ccce1acccb6efdf4bce5a15e42df9) | Waveform data; candidate hardware reference | MIT; waveform imported with original license notice |
| ED052TC4, TPS65186, PCAL6416A documentation | Electrical and protocol requirements | Identify exact document revisions during implementation |

## Imported waveform

- Source: [board_config.c, wave_3b_inkplate5v2](https://github.com/SolderedElectronics/Inkplate-micropython/blob/7496fca35f6ccce1acccb6efdf4bce5a15e42df9/firmware/usermods/inkplate/display/board_config.c#L193).
- License: [MIT](https://github.com/SolderedElectronics/Inkplate-micropython/blob/7496fca35f6ccce1acccb6efdf4bce5a15e42df9/LICENSE); complete notice retained in LICENSES/Inkplate-micropython-MIT.txt.
- Destination: src/waveform/inkplate5v2.rs (MIT). Values unchanged, C initializer converted to Rust. The rest of the original project remains Apache-2.0.
- Verification: 72 of 72 values match the Arduino table after transposition. A host test guards the pinned phase-major byte sequence.
- Provenance limitation: this official MIT distribution does not establish independent authorship of the waveform or ultimate E Ink rights. The maintainer selected this permissively distributed source; seek clarification if contrary rights information emerges.
- A portable logical encoder is implemented; no powered hardware path is included yet.

## I2S transport reuse audit

The three I2S transport files in the EPDPi fork at 22a495983d5052c9d03289d4d4eb15dc0f379b89 have commit history attributed to Markus Eriksson, beginning with 74c029383a for the generic classic ESP32 transport. This supports but does not conclusively establish sole copyright ownership. The direct sender explicitly credits the Arduino LGPL register sequence. Retain independently owned contributions after rights confirmation; do not mechanically import vendor-derived portions. The [MIT MicroPython I2S implementation](https://github.com/SolderedElectronics/Inkplate-micropython/blob/7496fca35f6ccce1acccb6efdf4bce5a15e42df9/firmware/usermods/inkplate/display/epd_i2s.c) is a candidate reference for those portions. Its TX-stop behavior differs from our validated transport; preserve observed hardware requirements and revalidate any change. No I2S code imported by this change.

## Portable framebuffer

New Apache-2.0 implementation from the documented image contract in docs/api.md, using the public embedded-graphics-core 0.4.1 interfaces ([documentation and dual MIT/Apache-2.0 license](https://docs.rs/crate/embedded-graphics-core/0.4.1)). No EPDPi framebuffer implementation or tests imported. Transitive dependency audit remains a release gate.

## Typed resource binding

New Apache-2.0 resource inventory and capacity check, derived from the documented board wiring and public esp-hal peripheral/buffer interfaces. Uses esp-hal 1.3.0 (crates.io, exact pin; release commit `7d67ff7`) as an optional Xtensa dependency. No EPDPi transport, power controller or vendor implementation imported. The dependency and notices require release audit; no target or hardware validation claimed until checks run.

## Resumable shutdown and bias-ramp state machines (issue #88 step 2)

Original Apache-2.0 refactoring of this repository's existing containment,
discharge, recovery and bias-ramp implementations into allocation-free
resumable state machines sharing `power/resume.rs` wait types
(`Step`, `WaitRequest`, `WaitPhase`). The state machines preserve this
repository's own ordering, delay durations, absolute deadlines, error
values and verification calls; the blocking drivers loop over the same
machines with `DelayNs`. No EPDPi, vendor or third-party code, table or
implementation was imported and no new dependency was added.

## Embassy runtime dependencies (issue #88 step 1)

Original Apache-2.0 dependency and example integration, not imported source.
The opt-in `embassy` feature adds exact crates.io pins on the esp-hal 1.3.0
release line: esp-rtos 0.5.0 (`esp32`, `embassy`; MIT OR Apache-2.0,
checksum `80b5f193…7d59`), embassy-executor 0.10.0 (MIT OR Apache-2.0,
checksum `5d0d3b15…2f1e`), and embassy-time 0.5.2 with
`tick-hz-1_000_000` (MIT OR Apache-2.0, checksum `1652ffc1…2595`), plus
their transitive crates (embassy-executor-macros 0.8.0, embassy-time-driver
0.2.3, embassy-time-queue-utils 0.3.2; see
[the archived lock](evidence/embassy-compat/Cargo.lock) and
[cargo tree](evidence/embassy-compat/cargo-tree-features.txt)). esp-rtos
provides the single-core scheduler, context-switch integration with the
pinned HAL IPC reservation and the 1 MHz embassy-time driver; the example
uses `esp_rtos::embassy::Executor`, `embassy-executor` task macros and
`embassy-time` timers through those documented dependency interfaces. No
local HAL/runtime patch and no restricted or vendor source is imported. The
heartbeat task, serial commands, ownership documentation and BSP-facing
example code are original Apache-2.0 code. Dependency/transitive license and
artifact audit remains a release gate; single-core device evidence is in
[Embassy compatibility evidence](evidence/embassy-compat/README.md).

## esp-hal 1.3.0 dependency and WDT-3.15 workaround

Original Apache-2.0 dependency migration and ownership documentation (issue #89 stage 1), not imported source. The optional Xtensa dependency moves from the reviewed git revision `7d89def` to the published esp-hal 1.3.0 and esp-bootloader-esp-idf 0.7.0 crates (MIT OR Apache-2.0). The BSP enables `esp-hal/rt` so the upstream classic-ESP32 cache-livelock workaround handler is linked; it adds no HAL patch and copies no HAL code. The upstream workaround (`esp-hal/src/soc/esp32/cache_livelock.rs`, `esp_config.yml`, PR #6821) is used through its documented dependency interface and is attributed to esp-hal. It owns TIMG1 watchdog stage 0 and level-4 CPU interrupt 24 only while PSRAM is mapped and the APP core runs; the demo therefore uses the independent RTC WDT for reset supervision. The workaround restores CPU progress but does not guarantee DMA deadlines, and a watchdog reset is not proof of panel power-down. Source/feature/ELF audit is local; runtime multicore and powered validation are separate gates. Exact checksums and hashes are in [the migration evidence](evidence/esp-hal-1.3-migration/README.md).

## Logical row encoder

New Apache-2.0 code from the native image layout and imported MIT phase table. Each four logical pixels becomes one drive byte, leftmost pixel in bits 7:6. Physical scan direction, FIFO lane permutations and padding remain a separate transport responsibility. Exhaustive host tests cover every logical four-pixel combination in all nine phases. No restricted EPDPi encoder code imported; logical tests alone do not prove physical DMA ordering or optical behavior.

## Physical grayscale row layout

New Apache-2.0 packer implementing documented right-to-left pixel scan direction, FIFO half-word exchange and 16 skip bytes. Hardware behavior cross-checked against the MIT MicroPython [epd_i2s.c](https://github.com/SolderedElectronics/Inkplate-micropython/blob/7496fca35f6ccce1acccb6efdf4bce5a15e42df9/firmware/usermods/inkplate/display/epd_i2s.c) comments and the observed layout of the validated EPDPi baseline. Implementation uses a wire-index permutation and a two-step field reversal; no EPDPi source or test vectors imported. Tests decode simulated FIFO output independently and check each pixel position and nonzero drive code. Uniform cleaning frame padding/clock behavior is not established by this grayscale packer. Physical pad and optical tests remain mandatory.

## Full-refresh cleaning and parking plan

The official MIT MicroPython [boards/inkplate5/inkplate5.py](https://github.com/SolderedElectronics/Inkplate-micropython/blob/7496fca35f6ccce1acccb6efdf4bce5a15e42df9/boards/inkplate5/inkplate5.py#L241) documents the 5V2 cleaning counts and uniform fill codes, followed by nine image phases and a final 0xff parking frame (GS4 display, line 324). The new Apache-2.0 indexed plan uses those functional values: 48 cleaning frames, 9 image frames, 1 park frame. Preserve zero padding on uniform frames as observed in the validated EPDPi baseline; MicroPython fills its entire row with the uniform byte, which is not identical. No EPDPi source imported. No physical safety, timing, power or optical validation claimed.

## Power inspection

Original Apache-2.0 implementation of a conservative, read-only expander snapshot. PCAL6416A register semantics from [NXP PCAL6416A datasheet](https://www.nxp.com/docs/en/data-sheet/PCAL6416A.pdf), sections 7.4.1–7.4.6, and the MIT MicroPython [pcal6416a.py](https://github.com/SolderedElectronics/Inkplate-micropython/blob/7496fca35f6ccce1acccb6efdf4bce5a15e42df9/shared/drivers/pcal6416a.py). Pin masks from docs/board-resources.md. PGOOD low is not proof of absent rail voltage; see [TI TPS65186 documentation](https://www.ti.com/product/TPS65186). Input reads may acknowledge expander interrupts. No data-register writes, PMIC wakeup, recovery or scan authorization. Uses embedded-hal 1.0.0 (MIT/Apache-2.0); dependency audit remains a release gate. No EPDPi power code imported.

## Restricted expander latch updates

New Apache-2.0 implementation from the documented PCAL6416A output register semantics and board pin map. The primitive clears exactly one named display output latch using fresh read/modify/write/readback, never writes unrelated bits intentionally, never changes direction, and cannot assert a latch. A failed write may have taken effect; errors do not establish safe hardware state. Tests exhaust every starting byte for each of the seven controls and inject bus/verification failures. This is not yet a recovery sequence; no call from board initialization, no PMIC or high-voltage activation, and no EPDPi code imported.

## Retained-power shutdown request

Original Apache-2.0 first-stage containment from the documented board signal mapping, TPS65186 control sequencing and the validated baseline's functional shutdown ordering: suppress source/gate control signals together, wait 1 ms, deassert VCOM, wait 1 ms, deassert PWRUP. The guards are conservative timing requirements, not measured analogue discharge. Leave WAKEUP and clock gate unchanged pending separate PMIC discharge handling. Unknown configurations are rejected; every attempted stage retains its own error and later deassertions continue. No GPL source imported and no hardware validation claimed. The helper is private and not connected to a live board constructor.

## Read-only PMIC discharge verification

Original Apache-2.0 implementation based on [TI TPS65186 SLVSB04A](https://www.ti.com/lit/ds/symlink/tps65186.pdf), sections 8.3.2, 8.6.2, 8.6.13 and Fig. 20. Require PG register zero, PGOOD input low before and after sampling, and ENABLE containing no bits except the optional 3.3 V switch. Poll only while WAKEUP is already high and other display control outputs are confirmed low; no PMIC register data writes. The nominal maximum strobe delay is 2310 ms plus 50 ms VN delay; use a 2500 ms recovery polling budget and finite iteration cap, not the current factory setting. This budget is not proof of actual discharge; each target I2C transaction must be independently time-bounded. Further settling, recheck, logic supply disable and final shutdown are mandatory. No EPDPi code imported or hardware validation claimed.

## Retained-power recovery composition

New Apache-2.0 composition of the independently implemented shutdown request, PMIC sampling, and masked latch primitives. Preserve the observed baseline's 500 ms settling interval before a fresh discharge sample and guarded ENABLE=0 write (only when optional V3P3 is the sole enabled bit), followed by readback. WAKEUP deassertion and a 50 ms guard precede the clock gate deassertion, also attempted after discharge or logic-off failure. All stage errors remain in the report; no prior failure is erased by later successful cleanup. A sleeping PMIC is never woken for this path. Final expander verification checks driven-low display controls and clock gate, but is digital evidence only. The controller is private, not connected to a live board constructor, and must not automatically rearm. Source requirements: TI TPS65186 documentation and observed shutdown behavior of the validated EPDPi baseline; no restricted source imported. Unknown directions are not reconfigured by recovery. Hardware regression and time-bounded target I2C are still required.

## Inactive cold-start control preparation

Original Apache-2.0 implementation based on PCAL6416A register semantics and the board resource map. Refuse active/unreliable observations; clear display-owned output latches on both ports, read back and re-inspect before changing directions, then verify driven-low control pins and PGOOD input. Preserve other output/direction bits, never assert WAKEUP or any other control. Failure injection covers every bus transaction including writes that may have reached the device. This is not a verified PMIC standby state; further guarded wake/standby inspection is required. No restricted source imported or hardware testing claimed.

## Guarded PMIC standby inspection

Original Apache-2.0 composition of the cold-start preparation contract and independently implemented PMIC sampling. With fresh verified low driven controls and gate, assert only WAKEUP, check the full output latch, allow the 5 ms wake guard and require PG=0, PGOOD low and ENABLE=0. Always attempt WAKEUP deassertion after any attempted assertion, then allow 50 ms and verify the prepared state. Preserve both the primary and cleanup outcomes. No PMIC register data writes, logic supply enablement or PWRUP assertion. Timing requirements from TI TPS65186 documentation and validated baseline behavior; no GPL source imported. Hardware validation and constructor fault-state ownership integration remain necessary.

## Logic-only activation

Original Apache-2.0 code composed with the guarded wake and recovery primitives. Volatile rail-order values E4/1B corroborated by the MIT MicroPython [TPS65186 driver](https://github.com/SolderedElectronics/Inkplate-micropython/blob/7496fca35f6ccce1acccb6efdf4bce5a15e42df9/shared/drivers/tps65186.py); preserve factory delay registers and VCOM calibration, reject unexpected VCOM mode bits, and verify sequencer readback. The 3.3 V switch is requested with ENABLE=0x20 only after fresh digital standby checks. One millisecond guard and fresh digital verification follow. Preserve primary and recovery outcomes on failure. The clock gate remains off for this isolated logic-only stage; normal refresh clock-gate handling is not yet integrated. No PWRUP/VCOM/OE assertion, HV requests, EEPROM writes, hardware execution, or restricted code import.

## Refresh logic boundary

Original Apache-2.0 extension of logic activation. Set and verify the display clock gate with all direct pads detached before WAKEUP and logic supply activation, matching the validated baseline's order. Diagnostic mode keeps the gate off. The gate is checked at each logic boundary; failures retain recovery results. High voltage, direct pin idle establishment and OE remain outside this change. No physical hardware tests.

## Bias-only ramp

New Apache-2.0 implementation of the board's documented power-up requirements: gate enabled and logic supply verified first; direct pads must be established in powered idle by the future integration layer. Assert GMODE/SPV, then PWRUP, poll both PG indicators within a 500 ms budget, check TPS65186 fault status, allow a 1 ms guard, assert VCOM_CTRL and verify the biased state after another 1 ms guard. OE stays low. Register semantics from TI TPS65186 documentation, operational ordering and timing from hardware-validated baseline requirements, and MIT MicroPython TPS65186 driver. No VCOM register programming or EEPROM writes. On any failure, the owning integration layer must treat the state as potentially energized and quiesce transport before recovery; this private module cannot be used as a standalone public power-up API. No restricted source imported. Hardware voltage and timing validation remains outstanding.

## Panel output and frame-boundary power checks

Original Apache-2.0 extension of the bias state verifier. Require fresh verified rails, controls and fault status before asserting OE; verify the resulting driven state again. Reuse the same digital checks before each frame, as required by the validated baseline. Keep unrelated bits unchanged. Failures are not evidence of shutdown: the future owning controller must latch a fault, quiesce transport and run recovery. No new PMIC writes, public power entry point, or hardware execution.

## Owning power lifecycle

Original Apache-2.0 composition of the independently implemented power stages. Controller owns I2C and the internal scan-control implementation and latches Faulted before hardware operations. Normal cycles progress Uninitialized -> Idle -> On -> Idle only after successful verification. Retained active power is contained without automatic rearm. Establish direct idle after logic, suppress OE/GMODE before quiescing transport, then attempt PMIC shutdown even after errors. Keep primary and cleanup errors; faulted resources remain owned. No public raw bus/transport access, no Drop-based cleanup, no target implementation or hardware execution. The scan contract is private and will be validated against the real transport; explicit reinitialization after a fault remains to be designed.

## Paired expander snapshot reads

Original Apache-2.0 change from the NXP [PCAL6416A data sheet](https://www.nxp.com/docs/en/data-sheet/PCAL6416A.pdf), Rev. 7.1 (30 August 2022), sections 7.4 and 8.2, Figures 13–14. The device alternates the two registers in the selected pair on a multi-byte read. Start at port 0 and read exactly two bytes for each existing output, direction, polarity, input-latch and input pair; retain the configuration-before-input ordering. The input reads may still acknowledge interrupts on both ports, and the snapshot is still non-atomic. Any failed transaction, including partial read, rejects the snapshot. No caching, paired writes, changes to PMIC reads, pull checks, control verification, guards or deadlines. No restricted implementation imported. Shorter I2C transactions can change scan timing; staged hardware regression and measurement remain required.

## Repeated-row stop-command experiment

Original Apache-2.0 change derived from this BSP's exclusive I2S1 ownership, Completed/dma_pending state contract and existing verified stop path; pinned HAL TX-buffer behavior audited in [scoped.rs](https://github.com/esp-rs/esp-hal/blob/7d89defe15b838fd0171f168c84c5d684748b65a/esp-hal/src/dma/buffers/scoped.rs). Only the duplicate stop command writes before an immutable repeat are removed; the same bounded stopped predicate and fence remain, and the previous row must have completed its explicit stop. No descriptor layout changes or reduced guards/checks. No restricted source imported. Hardware timing and optical regression required.

## CPU-only encoder and packing comparison

Original Apache-2.0 benchmark of the current logical encoder and packer, with positioned tables derived from the existing private pair table, two four-output loop spellings (including our rejected #47 code), and a compile-time two-bit reversal table derived from the mathematical field order. The EPDPi historical benchmarks supply performance context only; no restricted source imported. Candidates remain isolated from the production scanner. No changes to board power, transport, waveform or public production API. Existing demo-only feature exposes the CPU test entry point; host tests check exhaustive four-pixel equivalence and packed bytes. No live timing claim.

## Direct-unrolled production encoder

Promote the direct-store loop developed independently in this repository's #48 CPU benchmark, not the rejected #47 grouped index conversion and array construction. The pair mapping still derives from the unchanged MIT waveform; only positioned table construction and four fixed output stores replace the scalar loop. Geometry is compile-time checked, and per-phase storage grows by 256 bytes. The benchmark retains the pre-optimization scalar as a separate reference and now times the actual production direct encoder; test-only alternatives do not enter the normal scanner. Existing exhaustive four-pixel oracle and packed equivalence checks remain. No GPL/LGPL code imported, no new dependencies, unsafe code, packing, transfer, waveform, guard or power changes. The measured CPU improvement was 95384 us (18.20%) in the #48 workload; live performance is unverified and requires staged regression, including physical evidence as specified by existing gates.

## LUT and DMA preparation performance hypotheses

Reference inspected: [Soldered Arduino Inkplate5V2 driver](https://github.com/SolderedElectronics/Inkplate-Arduino-library/blob/6bdf5d5c6d74c2d12e2390a5273e3371407a0f61/src/boards/Inkplate5V2/Inkplate5V2Driver.cpp) and [UtilI2S](https://github.com/SolderedElectronics/Inkplate-Arduino-library/blob/6bdf5d5c6d74c2d12e2390a5273e3371407a0f61/src/system/UtilI2S/UtilI2S.cpp). Observations only: 32-bit lookup entries, tables generated outside scan, instruction RAM annotations, one DMA row buffer and reusable descriptor layout. No LGPL code or tables imported. The diagnostic kernels derive from this BSP's MIT waveform, existing Gray4 mapping and tested physical row contract. Data and instruction placement use the pinned HAL ram attribute; the isolated DMA buffer test uses public HAL buffer operations without connecting a peripheral. No claim of formal clean-room development or electrical equivalence to the vendor sender.

## Explicit-clock frame engine

Original Apache-2.0 code in src/explicit_frame.rs and the private
transport/registers/explicit.rs module. Reuses this repository's
Apache-2.0 waveform encoder and #65/#69 local I2S profile concepts;
no EPDPi or vendor C/C++ code imported. Descriptor layout and allocation
use the esp-hal 1.3.0 public unstable DmaDescriptor and DMA allocation
macros; no HAL patch.
See docs/explicit-frame-engine.md for evidence and unvalidated assumptions.

## Explicit uniform logic-only qualification

Original Apache-2.0 code in src/explicit_frame/uniform.rs,
src/transport/registers/explicit/uniform.rs and
src/power/lifecycle/uniform.rs plus examples/uniform_logic.rs. Reuses the
private explicit finite-chain transport, existing checked logic-only
activation and PCNT/GPIO ownership; no EPDPi or vendor implementation
imported. Timing findings and the operator procedure are recorded in
docs/uniform-logic-qualification.md. The ED052TC4 v2.0 timing review uses
the public E Ink specification pages 6-13 (pin assignments, AC
characteristics, power sequence) as requirements only; no third-party
source code or table data is copied. The operator-authorized routed trials
provide limited digital evidence. The 2026-12-18 routed diagnostic/control
work resolved the 32-row count plateau by clearing CONF1 `TX_STOP_EN`
(`EXPLICIT_CONF1 = 0x89`), an original change based on the repository's
explicit profile and classic ESP32 TRM v5.9 register 22.28 requirements;
no EPDPi or vendor source was imported. The XSTL hold-width discrepancy,
physical timing and powered qualification remain open.

Chain progress diagnostics (`Progress`, `ProgressSample`, `PadTally`,
`I2sProgress`) stored on the caller-owned `PadCounters` and printed by the
qualification example, plus the host-tested `EXPLICIT_CONF1` constant, are
original Apache-2.0 code derived from the repository's explicit profile,
pinned HAL PAC register reads and observed hardware behavior. They are
read-only diagnostics and do not replace PCNT checks, scope timing or
powered validation.

## Bounded uniform session and exact PCNT accumulation

Original Apache-2.0 code in `explicit_frame/uniform.rs`,
`power/lifecycle/uniform.rs`, `transport/registers/explicit/uniform.rs`,
`transport/probe.rs`, `transport.rs`, `board.rs` and `examples/uniform_logic.rs`
adds a bounded 2/8/49-chain 720-row session sequence, storage reuse only
after proven chain completion, EOF-descriptor readback and bounded
non-wrapping PCNT accumulation. The cleaning/parking pattern sequence reuses
this repository's own `refresh_plan`; descriptor layout and DMA/timing
semantics reuse the existing explicit chain and pinned HAL/TRM references.
The exact-accumulation proof is a bounded software snapshot strategy based
on the configured 16 MHz CL profile and the existing monotonic poll
deadline, not an independent physical counter. No EPDPi or vendor source is
imported. The session hardware procedure was operator-authorized and ran
instrument-free on one board with exact count matches on 2026-12-18; this
is functional logic-only evidence, not physical/optical qualification.
Detached `0x89` benchmark logs are original code measurements on one board;
earlier `0x189` PR #70 timings remain DMA/timing diagnostics only.

The explicit GPIO enable correction is original code based on the
[ESP32 TRM v5.9 chapter 6](https://documentation.espressif.com/esp32_technical_reference_manual_en.pdf#page=147),
the pinned esp-hal routing semantics and
[esp32 PAC 24c4ff8](https://github.com/esp-rs/esp-pacs/blob/24c4ff81da2cb9c8e9831d28c92d4e64cabde15f/esp32/src/gpio/func_out_sel_cfg.rs).
No vendor implementation was imported. See the qualification document
for register scope and evidence limits.

## Detached full cycle

Original scheduling and tests use the BSP full_step plan, native demo chart,
MIT-derived waveform above and existing explicit DMA profile. No restricted
source imported. The EOF descriptor observation follows the local uniform
probe on classic ESP32 with the same pinned HAL/PAC. No new register writes.
Timing reference is [ED052TC4 P-511(A77)-003 V2](https://www.laskakit.cz/user/related_files/ed052tc4_final_ver_2.pdf)
pages 9–13, SHA-256
`174e719c258bc90d93ea52e641e264a4ad43283558c796f6da6f06902e32552b`.

## TX_IDLE semantics and explicit progress contract

Original Apache-2.0 code and documentation derived from the classic
[ESP32 TRM v5.9 chapter 22](https://documentation.espressif.com/esp32_technical_reference_manual_en.pdf)
(registers 22.15, 22.21, 22.24, 22.28, 22.35 and section 22.6.2), the
esp-hal interfaces reviewed at `7d89def` and revalidated at the current
1.3.0 release for the unchanged classic-ESP32 I2S v1 path, and
[PR #6641](https://github.com/esp-rs/esp-hal/pull/6641), Espressif
I80-over-I2S sources at ESP-IDF v4.4.8
(`components/esp_lcd/src/esp_lcd_panel_io_i2s.c`) and v5.4.2
(`components/esp_lcd/i80/esp_lcd_panel_io_i2s.c`), LovyanGFX commit
`c920d79e8f0ad66e2b06499573e11d5b132eb375` (`Bus_Parallel8.inl`), the
MIT Inkplate MicroPython `epd_i2s.c` at `7496fca…` and the Soldered
Arduino `UtilI2S.cpp` at `6bdf5d5…`. These files were behavior references
only; no vendor source, register sequences or waveform data were copied.
The routed and detached hardware records are original measurements on
one board (evidence/explicit-cycle/README.md).

## One-shot explicit report storage and stack watermark

Original Apache-2.0 code. One-shot `ExplicitFrameReport`, `StreamReport`
and `ImageStreamReport` storage is placed in statics guarded by the
existing terminal `CLAIMED` flag and exposed as shared references only on
success; no external code is used. The detached demo's main-stack marker
uses the pinned HAL's `xtensa_lx` stack-pointer and interrupt-free
helpers with linker stack bounds; `tests/stack_watermark.rs` covers the
scan logic. The cycle-path nominal 1 µs guards use the same pinned
`xtensa_lx::timer::delay` helper as the HAL I2S implementation and the
existing SPH guard.

## Exclusive expander owner and PGOOD IRQ shadow

Original Apache-2.0 implementation (issue #87) in
`src/power/expander.rs`, `src/power/supervision.rs`,
`src/power/supervision_irq.rs`, the lifecycle/bias/monitor extensions and
their host tests. Derived from the NXP PCAL6416A Rev. 7.1 register semantics
(sections 7.4.6–7.4.10, 7.7–7.8 and 8.2), TI TPS65186 SLVSB04A PG/nINT
behavior, the documented V1.1.0 board map (JP6/GPIO34, R48 10 kΩ INT pull-up)
and the esp-hal 1.3.0 public GPIO/Io/PAC interfaces (reviewed initially at
`7d89def`, unchanged for this path). The expander owner tracks
desired/confirmed/observed state, always performs fresh masked read-modify-
write/readback, invalidates uncertain state and preserves unrelated bits.
The supervision state machine adds input latch/mask/pull ownership,
active-low line/sticky event capture with a bounded IRAM ISR that clears
only GPIO34's W1TC bit and performs no I2C, read-to-clear evidence retention,
arm-before-OE/disarm-before-shutdown sequencing and host-injected fault
matrices. The SPV cached candidates are original code compared only in host
tests against the existing six-transaction path; they are not enabled in
production. No EPDPi or vendor C/C++/MicroPython source, register sequence or
waveform table was imported. Hardware validation is staged and not claimed.

## P1.7 safe fixture and same-ELF A/B experiment

Original Apache-2.0 diagnostics-only work in `src/power/fixture.rs`,
`src/power/fixture/tests.rs`, the diagnostics controller fixture method,
the boot-before-init selection in `examples/demo.rs`, and the per-phase
transaction/arm/disarm instrumentation. The electrically safe P1.7/GPB_7
weak-pull stimulus follows the #65 operator-recorded method in
[archive/pr65-pgood-shadow-evidence.md](archive/pr65-pgood-shadow-evidence.md);
register behavior follows the NXP PCAL6416A Rev. 7.1 datasheet sections
7.4.7–7.4.10, and the P1_7/GPB_7 and INT/JP6/R48 schematic connection follows
the board-resources V1.1.0 hardware reference. No restricted source, vendor
driver or waveform data was imported. Device evidence is digital only on one
unit and limited to the documented safe fixture/A-B scope; no asynchronous
mid-DMA pulse, analog/optical qualification, hardware interlock or check
reduction is claimed ([fixture/A-B evidence](evidence/pgood-fixture-ab/README.md)).

## Supported simple IRQ scan policy (consolidated normal IRQ path)

Original Apache-2.0 implementation in the supervision selection, board
initialization, optical lifecycle/tests and demo boot selection; it reuses
the existing expander owner, SPV plan, supervision state machine, transport
checkpoints, containment and disarm/shutdown machinery without copying vendor
code. The normal API selects it when optional IRQ resources are supplied and
retains validated polling otherwise; the recorded shadow/fixture/A-B paths
remain diagnostics/archived comparisons. The TPS65186 autonomous-protection
versus host-dependent PGOOD discussion refers to the existing TI SLVSB04A
documentation reference in
[archive/power-performance-audit.md](archive/power-performance-audit.md) and
[archive/pgood-supervision-pr66.md](archive/pgood-supervision-pr66.md). No
restricted code, waveform or register sequence was imported. Operator visual
acceptance is limited to exact tested source `590b88d`; final consolidated
`3e5b475` staged/powered verification is documented in
[simple-IRQ evidence](evidence/simple-irq-scan/README.md), and remaining
physical/async/analog gates are not claimed. The maintainer accepted the
deferred-fault coverage trade-off with no in-scan heartbeat/further routine
reads ([PGOOD supervision](pgood-supervision.md)).

## Resumable lifecycle and async display (issue #88 steps 2-3)

The restartable wait machines, refresh operation state machine, bounded worker/client storage and async display API were originally written for this repository under Apache-2.0. They compose and call the existing BSP power/optical/scan code rather than copying third-party code. `embedded_hal::delay::DelayNs` is an already pinned dependency; no new third-party source was copied or mechanically ported, and the Embassy example stays an integration adapter over the pinned runtime crates recorded above.

## Typed PSRAM startup profiles and counted logic diagnostics (issue #138 promotion)

Original Apache-2.0 implementation. The typed `PsramProfile` configuration
uses the pinned esp-hal 1.3.0 public `PsramConfig`/`PsramCacheSpeed`/`PsramSize`/
`PsramVaddrMode` interfaces (`PsramCacheF80mS80m` and `PsramCacheF80mS40m`);
no HAL patch or shared-clock write is added. Readback verification reads the
pinned PAC `SPI0`/`DPORT` fields reflecting that HAL startup configuration
and cross-checks the HAL's own mapping semantics; ESP-IDF v5.4.2
`components/esp_psram/esp32/esp_psram_impl_quad.c` was consulted as an
Apache-2.0 behavior reference only for the cache-speed mode naming and
dummy/command settings. The cadence schedules (80 MHz 60 us / 1440 us block /
1649 us slot; 40 MHz 79.625 us / 1911 us / 2120 us with the same 209 us gap)
come from this repository's issue #138 experimental evidence on the same
board and retain the existing waveform, row stream and absolute guards. The
diagnostics-only `PadCounters`/`PadCountReport` and counted logic mode use
application-owned esp-hal PCNT units and the HAL's public frozen read-only
input route; they add no pin ownership, raw register writes outside the PAC
reads already described, or third-party code. The IRAM launch-target helper
preserves the existing bounded spin bounds and uses the pinned HAL timer
helper. No EPDPi, vendor or other restricted source, table or waveform data
was imported.

## Explicit optical proof of concept

Original Apache-2.0 composition of the existing BSP modules, MIT-derived
grayscale waveform table, fixed refresh plan, pinned HAL I2S/GPIO/PCNT
interfaces and the existing power supervisor. The idle/pre-roll word
streams, checked CKV GPIO/I2S matrix handover, session-scoped explicit
optical lifecycle orchestration (persistent DMA storage claimed once per
boot and reused only after verified stop/detach and shutdown), routed pad
mask self-check and the small 5x7 text glyph
table added to the demo chart are original code. The explicit-build
microsecond helper is placed in IRAM using the pinned HAL ram attribute
and still reads the HAL LACT clock source; no shared clock configuration is
modified. Soldered Inkplate
MicroPython/Arduino drivers and the prior powered BSP implementation were
compared for timing behavior only; no vendor source, table or code was
copied. The XSTL discrepancy and functional-equivalence contract are
documented in [panel timing](panel-timing.md) and
[evidence](evidence/explicit-optical-poc/README.md); hardware evidence is
limited to the recorded non-powered checks and awaits separately authorized
powered optical observation.
