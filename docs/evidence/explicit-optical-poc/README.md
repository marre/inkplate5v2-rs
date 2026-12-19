# Explicit optical proof of concept

Status 2026-12-19 UTC: the powered explicit engine and its independently
armed demonstration commands are implemented and the staged non-powered
regressions passed on source commit
`4a7531834b6be6120d3fe61d4536eb95e85d8371`. After exact-head CI and
independent Codex review on `c69be52`, the operator authorized and
confirmed a fresh isolated board for the first powered normal refresh.
That normal refresh returned Ok with verified digital shutdown and Idle;
the operator then separately authorized the inverted refresh, which also
returned Ok with verified digital shutdown and Idle. Both serial logs are
recorded below. The operator inspected both physical images and reported
that they look acceptable ("I think it looks ok"). The consolidated
result and full path to this point are in [RESULT.md](RESULT.md); this
remains informal visual acceptance, not optical/electrical qualification.

## Build and scope

- Source revision: `4a75318`; archived dependency resolution
  `Cargo.lock` SHA-256
  `9acbab9af504ac65c40d8fc0faed70e124daeb8f7cf5e818a87f7a198b147c40`.
- Release ELF: `demo`, features `explicit-optical-demo`, target
  `xtensa-esp32-none-elf`, `-Zbuild-std=core`, SHA-256
  `b2caa394163c1f42964555b773a46135e0f6506de732f8bc79354f97dc284e5c`,
  app/partition size 219,728 / 4,128,768 bytes (5.32%).
- Device/toolchain: ESP32 revision v3.1, 40 MHz crystal, 4 MB flash;
  `/dev/ttyUSB0`, espflash 4.7.0; rustc `+esp`
  1.100.0-nightly (860c29730 2026-11-16), `+stable` 1.100.1; pinned
  esp-hal `7d89defe15b838fd0171f168c84c5d684748b65a`, PAC `24c4ff8`.
- `explicit-optical-demo` implies `explicit-input-controls`,
  `explicit-normal-control` and `explicit-uniform-logic`. It is
  single-core (APP is not started), uses the Normal 40 MHz PSRAM profile
  and refuses the 80 MHz feature combination at compile time. The image
  path uses `WordKernel::Positioned4` LUT4 encoding.
- The validated waveform table, fixed 58-frame refresh plan, existing
  power ramp/shutdown, checked shared-I2C SPV transition, 500 ms
  discharge dwell, 15 s scan budget and finite-chain deadlines are
  retained unchanged.

## Powered explicit composition

`Display::refresh_explicit_profiled(frame)` drives one blocking refresh
under one verified power cycle. `Display::explicit_logic_check(frame)` is
the routed logic-only self-check.

1. **Power-up:** enable the 3.3 V logic supply and clock gate; verify
   inactive controls; apply the explicit 16-bit profile
   (`EXPLICIT_CONF1=0x89`, `TX_STOP_EN` clear) with pads detached; route
   all twelve explicit word lanes with software output enable; reverify
   logic; claim the one-shot internal DMA arena/descriptors and fill the
   shared pacing filler; pre-roll the known idle word `0x0100` with OE and
   bias still off; run the existing checked bias ramp; enable OE.
2. **Each frame (49 uniform + 9 image):** verify live rails; switch CKV
   from I2S DATA18 (low) to a preloaded-low GPIO latch while software OE
   remains active, reset the stopped TX/DMA and pre-roll word `0x0500`
   (CKV and SPH high, LE/CL/data low); prepare the uniform 720-row chain
   or one LUT4 image phase; execute the existing `FRAME_START` sequence
   with direct CKV edges and checked SPV I2C transitions; hand CKV from
   GPIO high to I2S DATA18 already held high (no second rising edge);
   execute rows; settle 230 us; verify live rails again.
3. **Rows:** uniform frames submit one 720-row finite chain. Image frames
   use the validated 24-row two-slot LUT4 producer: 30 blocks, 48
   descriptors alternating a data row with the immutable shared timing
   filler (890 extra pairs), 1911 us nominal block and 2120 us launch
   slots from the first block of each frame. The inactive slot is refilled
   while the active block runs; progress tracking, producer margin,
   completion windows, final EOF descriptor, stale-status and
   stopped-readback checks are retained. Between blocks the previous
   verified stop precedes reset and descriptor rebuild; CKV/SPH idle levels
   are sampled by the logic-only check.
4. **Failure/shutdown:** every frame and scan failure retains the primary
   and cleanup outcome, suppresses OE/GMODE first, stops DMA and detaches
   every explicit lane, runs the ordered recovery and leaves the
   controller Faulted. Success requires verified digital shutdown. The
   static DMA storage is one-shot per boot; reset is required before a
   second explicit attempt.
5. **Profiled reporting:** the normal refresh profile reports total,
   power-up, scan and shutdown microseconds plus summed uniform/image
   frame groups (rail-before, setup including SPV, rows, settle, rail-after).
   The explicit report additionally reports frame/block counts, per-frame
   group durations, max refill, max launch lateness, min producer margin
   and max handoff.

## XSTL timing contract and blocker

`docs/panel-timing.md` records the full evidence-based contract. In
summary, the ED052TC4 v2.0 `XSTL` hold upper bound
(`240·tcy − tstls`, about 14.95 us at 16 MHz) conflicts with the 320 XCL
periods (about 20 us) for which `XSTL` is low in the previously
operator-accepted native 8-bit powered implementation and in Soldered's
MicroPython/Arduino reference. The explicit schedule emits the same
336-clock / 320-XSTL-low / 16-padding-high functional waveform at 16 MHz.
All three implementations are functionally equivalent on the countable
clock split, but the datasheet upper bound remains unverified electrical
compliance: without a scope or vendor clarification, neither the low
pulse width nor setup/hold at the panel pins can be measured. This
discrepancy is not silently waived. The functional-equivalence contract
is proposed for the initial optical PoC, with this explicit limitation
presented for operator acceptance; strict datasheet compliance requires
vendor clarification or scope evidence before any claim of electrical
qualification.

## Non-powered regression results

One command per fresh reset boot; boot preflight reported
`Initialize: Ok(()); state=Idle`, 4,194,304 bytes Normal PSRAM with both
2,109,440-byte probe generations (`APP=false`). No powered command was
sent.

| Command | Log | Result |
| --- | --- | --- |
| `DETACHED CYCLE` (normal chart) | [log](4a75318-detached-cycle-normal40.log) | Ok, Faulted; 58 frames, 319 blocks; max refill 1838 us, max late 10 us, min margin 47 us, max handoff 191 us; uniform 18,004–18,350 us, image 66,029–66,394 us; elapsed 1,564,919 us; stack 7,692 / 37,412 / 45,104 B |
| `DETACHED CYCLE INVERT` (inverted chart) | [log](4a75318-detached-cycle-invert-normal40.log) | Ok, Faulted; 58 frames, 319 blocks; max refill 1830 us, max late 10 us, min margin 55 us, max handoff 191 us; uniform 18,004–18,344 us, image 66,029–66,376 us; elapsed 1,564,895 us |
| `ARM EXPLICIT LOGIC NORMAL` (routed logic-only) | [log](4a75318-explicit-logic-normal40.log) | Ok, Faulted; masks idle `0x02`, begin `0x02`, vertical `0x0a`, handover `0x0a`, rows `0x02`, second-begin `0x02`; 30 image blocks; max refill 1809 us, min margin 19 us, max late 1 us, max handoff 160 us; 677,913 us whole operation (includes ~573 ms logic cleanup) |
| `ARM EXPLICIT LOGIC INVERT` (routed logic-only) | [log](4a75318-explicit-logic-invert-normal40.log) | Same masks and margins; 677,915 us; inverted chart content |

Pad masks use bit 0 CL, bit 1 SPH, bit 2 LE, bit 3 CKV, bit 4 D0, bit 5
D1. `0x02` is SPH high with all sampled clocks/data low; `0x0a` is SPH
and CKV high after vertical direct CKV and after the I2S handover. The
logic-only check never requests bias, OE, GMODE or SPV; it inspects the
pads, runs one complete 30-block LUT4 image frame from normal/inverted
chart content, then resets/pre-rolls again before verified cleanup.

Host checks on the same source: formatting, Clippy, 189 default and 194
profiled tests, and ESP32 builds for the library plus demo/uniform feature
matrix passed. Host tests now cover the fine text and four-edge chart
features, exact bytewise inversion, an independently calculated 58-frame
native-chart lane histogram, the powered lifecycle mock (profile/events,
failure cleanup retention and pad mismatch), and chart locality windows.

## First powered normal refresh (authorized, 2026-12-19)

One fresh isolated boot on source `c69be5233e9df0703b36d9347555c398f783f3ab`
with the exact archived ELF `b2caa394…` (SHA-256 verified before flash);
boot preflight reported `Initialize: Ok(()); state=Idle`, Normal 40 MHz
PSRAM and both probes, then `STATUS` confirmed `State: Idle`. Exactly one
`ARM EXPLICIT NORMAL` command was sent; no second command or retry
followed. Log: [c69be52-powered-normal40.log](c69be52-powered-normal40.log).

- Result: `Explicit refresh: Ok(()); 2795910 us; state=Idle`, `Digital shutdown verified`, one-shot terminal notice printed, board left Idle.
- Profile (us): total 2,795,834; power-up 85,653; scan 2,008,351; shutdown 701,830; valid=true.
- Uniform (49 frames): rail_before 117,194; setup 224,384 (SPV subset 197,341); rows 851,635; settle 11,420; rail_after 118,693.
- Image (9 frames): rail_before 21,719; setup 61,943 (SPV subset 37,573); rows 572,372; settle 2,628; rail_after 25,069.
- Explicit cycle: frames=58, blocks=319, elapsed 2,008,359 us, max_refill 1681 us, max_late 1 us, min_margin 142 us, max_handoff 162 us, uniform range 26,980–27,532 us, image range 75,887–76,240 us (frame-boundary interval including rails/setup/vertical/row/settle).
- Watchdog was not fed inside the blocking refresh; no reset or fault occurred. These are CPU-observed/digital results, not physical pulse or analog rail measurements. The operator subsequently reported that both normal and inverted images
look acceptable.

Two pre-command espflash connection attempts failed before any board
command while the board was powered off (operator noted the omission); no
powered command was sent. After the operator powered the board, a fresh
boot/flash succeeded.

## Powered inverted refresh (separately authorized, 2026-12-19)

Fresh isolated boot and flash of the same exact ELF `b2caa394…`; boot
preflight and STATUS reported Idle/Normal 40 MHz/both probes. Exactly one
`ARM EXPLICIT INVERT` command was sent; no second command or retry
followed. Log: [c69be52-powered-invert40.log](c69be52-powered-invert40.log).

- Result: `Explicit refresh: Ok(()); 2795898 us; state=Idle`, `Digital shutdown verified`, one-shot terminal notice printed, board left Idle.
- Profile (us): total 2,795,822; power-up 85,654; scan 2,008,338; shutdown 701,830; valid=true.
- Uniform (49 frames): rail_before 117,200; setup 224,368 (SPV subset 197,337); rows 851,638; settle 11,415; rail_after 118,694.
- Image (9 frames): rail_before 21,717; setup 61,945 (SPV subset 37,576); rows 572,371; settle 2,631; rail_after 25,069.
- Explicit cycle: frames=58, blocks=319, elapsed 2,008,346 us, max_refill 1681 us, max_late 1 us, min_margin 142 us, max_handoff 163 us, uniform range 26,980–27,528 us, image range 75,887–76,239 us.
- No reset, fault or retry occurred; these remain CPU-observed/digital results and do not establish physical timing, rail voltage or optical quality.

## Powered inverted refresh and visual acceptance (2026-12-19)

The operator separately authorized and observed the inverted refresh on a
fresh boot after powering the board; the serial result was Ok with
verified shutdown and Idle (2,795,898 µs), and the operator judged both
physical images acceptable. The complete narrative, timings, decisions and
remaining limitations are in [RESULT.md](RESULT.md).

## Powered visual authorization request scope

The requested first powered test is two separately authorized fresh-boot
refreshes of this exact ELF: `ARM EXPLICIT NORMAL`, then (after reset and
separate authorization) `ARM EXPLICIT INVERT`. Each command is one-shot,
uses the existing 30 s independent watchdog without feeding inside the
blocking refresh, and must report `Explicit refresh: Ok`, the profile,
uniform/image groups, explicit cycle metrics (including worst-case
`max_refill_us`/`min_margin_us`/`max_late_us`/`max_handoff_us`),
`Digital shutdown verified`, and `state=Idle`. Any fault, unexpected
timing/margin, visual defect or uncertain shutdown stops further testing;
no automatic retry and no second command without a reset/operator check.
Expected normal appearance: white margin, black border, eight left-to-right
grayscale patches, one-pixel vertical/horizontal lines, 8-pixel
checkerboard, solid/striped bars, four corner markers, three lines of fine
text near the bottom, and single-pixel edge features on all four sides;
inverted is the exact complement. Remaining limitations: no scope/logic
analyzer or rail-voltage measurement; XSTL 240-period datasheet bound
unresolved; analog exposure/optical quality, temperature range, endurance,
watchdog/reset behavior and application coexistence unverified.
