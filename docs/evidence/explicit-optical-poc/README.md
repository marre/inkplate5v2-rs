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

A follow-up optimization on source `1128ac1` (ELF `c2e9af2c…`) is recorded
in [Optimized explicit refresh results](#optimized-explicit-refresh-results-1128ac1-2026-12-19)
below: non-powered stages passed, and powered normal/inverted completed Ok
with verified digital shutdown at 2,519,834/2,519,840 us. Operator visual
confirmation of these new outputs is pending; the per-transition SPV
configuration-check tradeoff also requires independent review.

The final follow-up on source `66e058b` (ELF `60a0456d…`) adds repeatable
powered refreshes in one boot; see
[Repeatable explicit refreshes](#repeatable-explicit-refreshes-66e058b-2026-12-19).
On one flash/boot without reset, `ARM EXPLICIT NORMAL` returned 2,519,920 us
and the immediately following `ARM EXPLICIT INVERT` returned 2,519,876 us,
both with verified digital shutdown and Idle; non-powered stages passed on
the same ELF. Operator visual confirmation of these final outputs is
pending.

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
under one verified power cycle; a successful verified shutdown ends the
active session and returns the board to Idle so another refresh can reuse
the persistent DMA storage (initialized once per boot) in the same boot.
`Display::explicit_logic_check(frame)` is the routed logic-only self-check
and remains terminal Faulted.

1. **Power-up:** enable the 3.3 V logic supply and clock gate; verify
   inactive controls; apply the explicit 16-bit profile
   (`EXPLICIT_CONF1=0x89`, `TX_STOP_EN` clear) with pads detached; route
   all twelve explicit word lanes with software output enable; reverify
   logic; claim the persistent internal DMA arena/descriptors once and fill the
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
   controller Faulted. Success requires verified digital shutdown and then
   a confirmed stopped/detached session end before returning Idle; the
   persistent DMA storage is reused only after verified stop/detach and
   shutdown, and a failure requires reset. The logic check remains terminal
   Faulted.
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

## Optimized explicit refresh results (1128ac1, 2026-12-19)

Build and scope:

- Source revision: `1128ac1cc63da48f7811afea2aa0b12129347e4d`.
- Archived ELF: `/tmp/inkplate-1128ac1/demo`, SHA-256
  `c2e9af2cce34a103bcb95c5da47975cdffbf3995671b3811953153428fe2cd3c`;
  archived `Cargo.lock` SHA-256
  `dfc1ea574a14384e0f3f0f3e222c94f8dc1e5e4c0d1851850429794eae7ada63`.
- Build unchanged: release `demo`, `explicit-optical-demo`, Normal single-core
  40 MHz PSRAM, LUT4, target `xtensa-esp32-none-elf`, `-Zbuild-std=core
  --locked`; boot preflight reported Idle, Normal 40 MHz PSRAM and both
  2,109,440-byte probe generations.
- No waveform, row cadence, CL/SPH/LE timing, frame plan, DMA deadline,
  500 ms dwell or vertical-start guard changed. The explicit path now uses
  one shared full frame-boundary rail check (fresh before frame 0 and after
  each frame), the six-transaction scan-only SPV transition, and reuses the
  fresh inactive discharge sample before the settle delay. Full polarity,
  latch and PGOOD pull configuration checks remain at every frame boundary;
  per-transition SPV configuration loss can therefore escape until the next
  boundary. This relaxation requires independent review.

Non-powered stages on fresh reset boots:

| Command | Log | Result |
| --- | --- | --- |
| `DETACHED CYCLE` | [log](1128ac1-detached-cycle-normal40.log) | Ok, Faulted; 58 frames / 319 blocks; max refill 1845 us, max late 19 us, min margin 26 us, max handoff 163 us; uniform 18,022–18,328 us, image 66,055–66,419 us; elapsed 1,567,525 us; stack 7,692 / 37,412 / 45,104 B |
| `DETACHED CYCLE INVERT` | [log](1128ac1-detached-cycle-invert-normal40.log) | Ok, Faulted; max refill 1831 us, max late 19 us, min margin 40 us, max handoff 162 us; uniform 18,022–18,331 us, image 66,055–66,403 us; elapsed 1,567,501 us |
| `ARM EXPLICIT LOGIC NORMAL` | [log](1128ac1-explicit-logic-normal40.log) | Ok, Faulted; pad masks 0x02/0x02/0x0a/0x0a/0x02/0x02; 30 blocks; max refill 1811 us, min margin 18 us, max late 1 us, max handoff 162 us; 675,775 us |
| `ARM EXPLICIT LOGIC INVERT` | [log](1128ac1-explicit-logic-invert-normal40.log) | Ok, Faulted; same masks; max refill 1812 us, min margin 18 us, max late 1 us, max handoff 164 us; 675,770 us |

Powered refreshes on separate fresh flashes/boots:

| Refresh | Command | Serial result | Profile total / power-up / scan / shutdown (us) | Cycle metrics | Log |
| --- | --- | --- | --- | --- | --- |
| Normal | `ARM EXPLICIT NORMAL` | Ok, 2,519,834 us, `state=Idle`, digital shutdown verified | 2,519,752 / 85,665 / 1,734,411 / 699,676 | 58 frames, 319 blocks, elapsed 1,734,413 us, max refill 1,677 us, max late 4 us, min margin 147 us, max handoff 162 us, uniform range 22,222–25,199 us, image range 71,071–71,441 us | [log](1128ac1-powered-normal40.log) |
| Inverted | `ARM EXPLICIT INVERT` | Ok, 2,519,840 us, `state=Idle`, digital shutdown verified | 2,519,758 / 85,664 / 1,734,418 / 699,676 | 58 frames, 319 blocks, elapsed 1,734,419 us, max refill 1,677 us, max late 4 us, min margin 147 us, max handoff 162 us, uniform range 22,222–25,203 us, image range 71,071–71,441 us | [log](1128ac1-powered-invert40.log) |

Normal profile groups: uniform 49 frames rail_before 2,442, setup 107,778
(SPV subset 80,602), rows 851,548, settle 11,433, rail_after 119,476;
image 9 frames rail_before 0, setup 40,308 (SPV subset 15,818), rows
572,392, settle 2,661, rail_after 25,074. Inverted: uniform rail_before
2,443, setup 107,785 (SPV 80,602), rows 851,550, settle 11,431,
rail_after 119,476; image setup 40,308 (SPV 15,818), rows 572,392, settle
2,661, rail_after 25,074. `rail_before` is nonzero only on frame 0 because
later frames share the preceding frame's fresh post-frame check; the
shared checks are counted in `rail_after`. Both profiles reported
`valid=true`, printed the one-shot notice and left the board Idle with
verified digital shutdown; no retry, reset or fault occurred.

Against `c69be52` (same exact board/build/feature), serial full-refresh time
fell 276,076 us (9.87%), scan fell 273,940 us (13.6%), SPV transitions fell
138,494 us (59.0%), and summed frame-boundary rail checks fell 135,683 us
(48.0%) from 282,675 to 146,992 us after eliminating duplicate back-to-back
checks. Shutdown fell 2,154 us (699,676 vs 701,830) while retaining the
500 ms dwell. Row streams were effectively unchanged (1,423,940 vs
1,424,007 us total). This is digital and CPU-observed evidence; physical
timing, rails and optical appearance are not measured here. The operator's
visual check of these optimized normal/inverted outputs remains pending.

## Repeatable explicit refreshes (66e058b, 2026-12-19)

Build and scope:

- Source revision: `66e058b319e4081b50a33dfc0d332b4b0d0362cb`.
- Archived ELF: `/tmp/inkplate-66e058b/demo`, SHA-256
  `60a0456db05002dfcce7981a6b7867584846acf6afbf6941992c213c78e83e81`;
  archived `Cargo.lock` SHA-256
  `dfc1ea574a14384e0f3f0f3e222c94f8dc1e5e4c0d1851850429794eae7ada63`;
  app/part size 220,048 / 4,128,768 bytes (5.33%); `.text` 154,433 B,
  `.rwtext` 8,852 B, `.data` 5,060 B, `.bss` 146,416 B, stack 45,104 B.
- Build unchanged: release `demo`, `explicit-optical-demo`, Normal single-core
  40 MHz PSRAM, LUT4, target `xtensa-esp32-none-elf`, `-Zbuild-std=core
  --locked`; boot preflight reported Idle, Normal 40 MHz PSRAM and both
  2,109,440-byte probe generations.
- The HAL static-cell DMA arena/descriptors are initialised once per boot;
  the explicit session reuses the persistent raw storage only after verified
  stop/detach and verified shutdown, gated by an active-session flag. The
  global CLAIMED guard remains held to exclude unrelated one-shot users. A
  completed refresh ends its session and returns Idle; a logic check or
  fault remains Faulted and requires reset.
- For explicit-frame builds the monotonic microsecond helper is in IRAM so
  flash instruction-cache misses during bounded launch spins cannot consume
  the documented microsecond timing envelope; it still uses the pinned HAL
  LACT clock source and does not alter shared clock configuration. No
  waveform, row cadence, timing guard, frame plan, DMA deadline or dwell
  changed.

Non-powered stages on fresh reset boots:

| Command | Log | Result |
| --- | --- | --- |
| `DETACHED CYCLE` | [log](66e058b-detached-cycle-normal40.log) | Ok, Faulted; 58 frames / 319 blocks; max refill 1825 us, max late 16 us, min margin 53 us, max handoff 169 us; uniform 18,017–18,335 us, image 66,049–66,399 us; elapsed 1,566,501 us; stack 7,676 / 37,428 / 45,104 B |
| `DETACHED CYCLE INVERT` | [log](66e058b-detached-cycle-invert-normal40.log) | Ok, Faulted; max refill 1821 us, max late 16 us, min margin 57 us, max handoff 169 us; uniform 18,017–18,348 us, image 66,049–66,378 us; elapsed 1,566,502 us |
| `ARM EXPLICIT LOGIC NORMAL` | [log](66e058b-explicit-logic-normal40.log) | Ok, Faulted; masks 0x02/0x02/0x0a/0x0a/0x02/0x02; 30 blocks; max refill 1800 us, min margin 35 us, max late 0 us, max handoff 173 us; 675,737 us |
| `ARM EXPLICIT LOGIC INVERT` | [log](66e058b-explicit-logic-invert-normal40.log) | Ok, Faulted; same masks; max refill 1800 us, min margin 35 us, max late 0 us, max handoff 173 us; 675,737 us |

Powered same-boot sequence (one flash/boot; no reset between refreshes;
`STATUS` reported Idle immediately before and after each):

| Refresh | Command | Serial result | Profile total / power-up / scan / shutdown (us) | Cycle metrics |
| --- | --- | --- | --- | --- |
| Normal | `ARM EXPLICIT NORMAL` | Ok, 2,519,920 us, `state=Idle`, digital shutdown verified | 2,519,837 / 85,596 / 1,734,538 / 699,703 | 58 frames, 319 blocks, elapsed 1,734,539 us, max refill 1,681 us, max late 0 us, min margin 154 us, max handoff 175 us, uniform range 22,226–25,246 us, image range 71,059–71,413 us |
| Inverted (same boot) | `ARM EXPLICIT INVERT` | Ok, 2,519,876 us, `state=Idle`, digital shutdown verified | 2,519,793 / 85,547 / 1,734,543 / 699,703 | 58 frames, 319 blocks, elapsed 1,734,544 us, max refill 1,693 us, max late 0 us, min margin 133 us, max handoff 175 us, uniform range 22,226–25,244 us, image range 71,061–71,416 us |

Combined log: [66e058b-powered-repeat-normal-invert40.log](66e058b-powered-repeat-normal-invert40.log).
Normal profile groups: uniform rail_before 2,451, setup 107,841 (SPV subset
80,773), rows 851,383, settle 11,673, rail_after 119,598; image rail_before
0, setup 40,017 (SPV subset 15,759), rows 572,455, settle 2,641, rail_after
25,148. Inverted: uniform rail_before 2,451, setup 107,838 (SPV 80,773),
rows 851,385, settle 11,673, rail_after 119,597; image setup 40,024 (SPV
15,760), rows 572,455, settle 2,642, rail_after 25,149. Both printed
`Explicit refresh complete; board Idle and ready for another explicit
refresh`; no reset, fault or retry occurred. Both are still ~276 ms faster
than `c69be52` (normal serial -275,990 us; invert -276,022 us).

Two intermediate issues were found and resolved rather than worked around:

- The first repeatability build (`5ac98a1`) shifted the detached-cycle code
  relative to its timer/fill helpers and deterministically faulted at frame
  48 block 20 `CycleTiming Handoff` at 42,411 us (1 us above the 10 us spin
  envelope) on two fresh boots. No bound was loosened; moving the explicit
  build's self-contained `now_us` helper to IRAM (`55fce80`) removed the
  flash instruction-cache sensitivity, and detached qualification passed.
- The intermediate `55fce80` design released `CLAIMED` and re-ran the HAL
  `StaticCell` storage macro on the second session; the second powered
  command panicked at `static_cell-2.1.1/src/lib.rs:188` and the independent
  watchdog reset the MCU (panic handler captured in a temporary diagnostic
  build; no retry was sent). The final `66e058b` design initialises the HAL
  static storage once per boot and reuses the persistent storage only after
  verified stop/detach and shutdown, avoiding re-claiming the static cells.

Operator visual confirmation of the final normal/inverted outputs, physical
timing/rail measurements, independent review of the SPV check-frequency
relaxation and XSTL compliance remain open.
