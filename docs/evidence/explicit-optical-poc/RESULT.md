# Visible grayscale result — explicit 16-bit DMA on Inkplate 5 Gen 2

**Result (2026-12-19):** the new explicit 16-bit I2S1 DMA engine produced a
visible grayscale image on the physical Inkplate 5 Gen 2 for the first
time. Both separately authorized powered refreshes — normal and inverted —
completed with `Explicit refresh: Ok`, verified digital shutdown and board
state `Idle`. The operator inspected both physical images and reported
that they look acceptable ("I think it looks ok"). This is operator visual
acceptance of the first PoC images, not detailed optical measurement,
photography, rail-voltage measurement or electrical timing qualification.

## Final build and device

- Powered source revision: `c69be5233e9df0703b36d9347555c398f783f3ab`
  (`EXPLICIT_CONF1=0x89`; code identical through `4a75318`, docs changes
  after it do not alter the ELF).
- Feature/build: `explicit-optical-demo` (single-core, Normal 40 MHz
  PSRAM, LUT4 `WordKernel::Positioned4`, explicit uniform/image frames,
  existing MIT-derived waveform/power/SPV/shutdown), release example
  `demo`, target `xtensa-esp32-none-elf`, `-Zbuild-std=core --locked`.
- Archived ELF: `/tmp/inkplate-c69be52/demo`, SHA-256
  `b2caa394163c1f42964555b773a46135e0f6506de732f8bc79354f97dc284e5c`.
- Archived lock: `Cargo.lock` SHA-256
  `9acbab9af504ac65c40d8fc0faed70e124daeb8f7cf5e818a87f7a198b147c40`.
- Toolchain/hardware: rustc `+esp`
  1.100.0-nightly (860c29730 2026-11-16), rustc `+stable` 1.100.1,
  espflash 4.7.0; pinned esp-hal
  `7d89defe15b838fd0171f168c84c5d684748b65a`, PAC `24c4ff8`; ESP32
  revision v3.1, 40 MHz crystal, 4 MB flash, `/dev/ttyUSB0`.
- App image: 219,728 / 4,128,768 bytes (5.32%).

## Powered refresh results

One command per fresh boot, exactly as authorized; no retry or additional
command followed either refresh.

| Refresh | Command | Serial result | Profile total / power-up / scan / shutdown (µs) | Uniform rows / Image rows (µs) | Cycle metrics |
| --- | --- | --- | --- | --- | --- |
| Normal | `ARM EXPLICIT NORMAL` | Ok, 2,795,910 µs, `state=Idle`, digital shutdown verified | 2,795,834 / 85,653 / 2,008,351 / 701,830 | 851,635 / 572,372 | 58 frames, 319 blocks, max refill 1,681, max late 1, min margin 142, max handoff 162 |
| Inverted | `ARM EXPLICIT INVERT` | Ok, 2,795,898 µs, `state=Idle`, digital shutdown verified | 2,795,822 / 85,654 / 2,008,338 / 701,830 | 851,638 / 572,371 | 58 frames, 319 blocks, max refill 1,681, max late 1, min margin 142, max handoff 163 |

Both profiles reported `valid=true`; both commands printed the one-shot
reset-required notice and left the board Idle with verified shutdown.
The 30 s independent watchdog was not fed inside the blocking refresh.
Raw normalized serial logs:
[normal](c69be52-powered-normal40.log),
[inverted](c69be52-powered-invert40.log).

The operator's visual check was informal: both the normal chart and its
exact inverse appeared acceptable on the panel. Per-shade grayscale
accuracy, orientation, missing/duplicated pixels, ghosting and clearing
were not independently scored or photographed. Two initial espflash
connection attempts failed before any command because the board had not
been powered on; after the operator powered it, the fresh flash/boot
succeeded. (No command was sent in the failed attempts.)

## What was needed to get here

### 1. Resolve the TX_IDLE false failure (PR #82)

The earlier detached cycle work was blocked by an early-idle guard that
treated any sampled `TX_IDLE=1` before fresh total EOF as an immediate
fault. The investigation found:

- TRM v5.9 defines `TX_IDLE` as a live transmitter status, not a terminal
  event; `OUT_TOTAL_EOF`/`OUT_EOF`/`OUT_DSCR_ERR` are the completion/fault
  events. With `TX_STOP_EN` clear (the validated explicit profile), the
  transmitter continues when the FIFO empties.
- Pinned esp-hal, Espressif's I80-over-I2S LCD implementation and
  LovyanGFX only use `TX_IDLE` with `TX_STOP_EN` auto-stop; the Soldered
  MicroPython/Arduino vendor paths use `TX_STOP_EN=0` and wait on
  `OUT_TOTAL_EOF`, never polling `TX_IDLE`.
- A routed logic-only uniform probe on `417be7c` (1/2/32/720 rows) showed
  every in-flight 720-row sample with `state=1` and `int_raw=0x82a`
  (`OUT_TOTAL_EOF` clear) while PCNT clocks/data/LE counts and
  `OUTLINK_DSCR` advanced at the expected cadence; `0x1182a` appeared only
  at completion. `TX_IDLE` was therefore not usable as an early-end or
  stall predicate.
- The guard was replaced with a progress watchdog keyed on descriptor
  pointer changes (including the legitimate transition to 0 near list
  exhaustion) and sticky terminal EOF. A 500 µs unchanged-pointer stall
  bound was added without altering existing producer, completion, handoff,
  chain or 15 s deadlines.
- Pre-launch register setup was moved before the 2120 µs slot wait, with
  the documented 20 µs lateness / 10 µs spin envelope made explicit and
  host-tested; the cycle path uses synchronous CPU-cycle nominal 1 µs
  reset/TX guards. The 58-frame detached qualification then passed on
  `b4d437a` (58 frames / 319 blocks, max refill 1790 µs, max late 11 µs,
  min margin 41 µs, max handoff 168 µs, elapsed 1,570,818 µs).
- Stack high-water was measured at 6,444 / 47,344 bytes after moving
  one-shot explicit reports to static storage and trimming large linked
  frames; the static stack reservation fell from 53,584 to 47,344 bytes.
- The diagnostic PRs #79–#81 were consolidated into PR #82, preserving
  their commits, evidence logs and regression tests.

### 2. Build the powered explicit optical path (PR #83)

The existing explicit engine was detached-only and had no power, bias, SPV
or vertical integration. The minimum powered PoC added:

- A one-shot internal DMA arena/descriptor session and validated
  idle/pre-roll word streams (`0x0100` for power-up idle, `0x0500` for
  CKV/SPH high while LE/CL/data stay low) written through the explicit
  stream.
- Checked CKV route handover while software output enable remains active:
  CKV is driven from its owned GPIO latch (preloaded low) during the
  existing `FRAME_START` vertical sequence with checked shared-I2C SPV
  transitions, then switched from GPIO high to I2S DATA18 already held
  high by the pre-roll word. This preserves the final vertical high into
  row zero without a second rising edge. `GPIO_FUNC32_OUT_SEL_CFG`
  readback and `OEN_SEL`/inversion checks gate every switch.
- Reuse of the existing power supervisor: logic/clock-gate activation,
  checked bias ramp, OE enable only after fresh rail verification, live
  rail verification before and after every frame, suppression of
  OE/GMODE before quiesce, explicit-lane detachment, ordered recovery and
  the 500 ms shutdown dwell. All failures retain primary and cleanup
  outcomes and never retry; success returns Idle only after verified
  digital shutdown.
- The existing 58-frame plan (48 cleaning + 9 image phases + park) on the
  explicit transport: uniform frames use one finite 720-row chain; image
  frames use the validated 24-row two-slot LUT4 producer with 48
  descriptors per block alternating a data row and the immutable shared
  timing filler, 1911 µs nominal blocks and 2120 µs launch slots. The
  inactive slot is refilled while the active block runs; progress,
  refill margin, completion timing, stale-status, descriptor and final EOF
  checks remain active.
- A routed logic-only `ARM EXPLICIT LOGIC NORMAL` / `INVERT` check with
  bias/OE/GMODE/SPV inactive that samples the pads directly, checks
  pre-roll/CKV handover/idle levels (`0x02`/`0x0a` masks), runs a complete
  30-block LUT4 image frame and verifies terminal cleanup.
- Chart extension for visual coverage: existing white margin, black
  border, corner markers, eight grayscale patches, one-pixel stripes,
  checkerboards and bars, plus three lines of original 5×7 fine text near
  the bottom and distinct single-pixel edge features on all four sides.
  Normal/inverted detached cycle and routed logic commands were added; host
  tests cover exact inversion and an independently calculated 58-frame lane
  histogram.
- `ARM EXPLICIT NORMAL` / `INVERT` one-shot demo commands with full
  profile, frame-group, cycle-margin and shutdown reporting. `Display`
  gained `refresh_explicit_profiled` and `explicit_logic_check`;
  `explicit-optical-demo` forces the Normal 40 MHz single-core profile and
  rejects `explicit-psram-80` at compile time.

### 3. Non-powered verification and review

On `4a75318` / archived ELF `b2caa394…` (exact code tested before the
powered runs), fresh-boot non-powered regressions passed:

- `DETACHED CYCLE` and `DETACHED CYCLE INVERT`: Ok/Faulted, 58 frames /
  319 blocks; normal/inverted max refill 1838/1830 µs, max late 10 µs,
  min margin 47/55 µs, max handoff 191 µs, elapsed 1,564,919/1,564,895 µs.
- `ARM EXPLICIT LOGIC NORMAL` / `INVERT`: Ok/Faulted; pad masks `0x02`,
  `0x02`, `0x0a`, `0x0a`, `0x02`, `0x02`; 30 LUT4 image blocks; max refill
  1809 µs, min margin 19 µs, max late 1 µs, max handoff 160 µs; no
  bias/OE/GMODE/SPV requested.
- Host: formatting, Clippy, 189 default and 194 profiled tests, plus the
  ESP32 library/example feature matrix passed.
- PR #83 exact-head CI was green and independent Codex review completed
  with no findings on `c69be52` before the first powered refresh.

### 4. XSTL timing discrepancy

The ED052TC4 v2.0 `XSTL` hold upper bound (`240·tcy − tstls`, about
14.95 µs at 16 MHz) conflicts with the 320 XCL periods (about 20 µs) for
which XSTL/SPH is low. The previously operator-accepted native powered
implementation and Soldered's MicroPython/Arduino reference also use the
same 336-clock row, 320 active low clocks and 16 padding high clocks at
16 MHz. The explicit stream emits that same functional waveform.

No oscilloscope or logic analyzer was available, so the physical low
pulse width and pad setup/hold cannot be measured here. This was not
silently waived: the documented functional-equivalence contract proposed
the prior/vendor waveform for the initial PoC while explicitly leaving
strict datasheet compliance and electrical qualification blocked pending
vendor clarification and scope measurement. The operator accepted the PoC
proceeded on that basis.

## Remaining validation limits

- Optical/electrical: the explicit engine's image cadence/exposure is
  functional evidence only; no physical pulse timing, setup/hold or
  optical grayscale accuracy measurement is available.
- The XSTL 240-period datasheet upper bound remains unresolved electrical
  compliance; the 16 MHz CL, data setup/hold, LE/CKV/SPV widths and rails
  were not scope-measured. PMIC checks are digital indicators/readback, not
  rail-voltage measurements.
- The operator visual report is informal; no photographs, per-shade
  scoring, ghosting/incomplete-clearing measurements or temperature tests
  were captured.
- Watchdog/reset behavior under longer stress, Wi-Fi/interrupt coexistence,
  endurance/repeated boots, deep sleep and physical shutdown discharge
  remain open. Powered refreshes are now repeatable in one boot after
  verified shutdown; a fault or terminal logic check still requires reset.
  This remains an explicitly armed PoC path, not a production refresh
  default or release-qualified feature.

## Follow-up optimization (2026-12-19, source 1128ac1)

After the visible-image milestone, a follow-up optimization targeted the
remaining scan overhead while keeping rows on vendor cadence:

- One shared full rail verification per frame boundary: a fresh check is
  retained before frame 0 and after every frame; the post-frame check of
  frame N covers frame N+1's pre-scan state because no expander or PMIC
  write occurs between them. Every checked field and the before/after
  ordering around PMIC reads remain; only identical back-to-back snapshots
  were removed.
- The documented six-transaction scan-only SPV transition: output pair,
  direction pair, input pair (including gate/PGOOD), masked port-0 write,
  output pair readback, input pair readback. Polarity, latch and PGOOD pull
  configuration checks remain at every full frame boundary, so a
  configuration change between boundaries can escape until the next
  boundary. Full transitions remain for ramp, OE activation and all other
  power operations. This is a reviewable relaxation, not treated as
  electrically proven.
- Shutdown reuses the fresh inactive discharge sample returned by `wait` as
  the pre-delay verification; the 500 ms dwell, post-delay sample, ENABLE
  clear and final off check remain.

New build: source `1128ac1cc63da48f7811afea2aa0b12129347e4d`, archived ELF
`/tmp/inkplate-1128ac1/demo` SHA-256
`c2e9af2cce34a103bcb95c5da47975cdffbf3995671b3811953153428fe2cd3c`,
archived lock SHA-256
`dfc1ea574a14384e0f3f0f3e222c94f8dc1e5e4c0d1851850429794eae7ada63`.
Host checks passed (194 default and 199 feature-matrix tests plus fmt,
Clippy and the release target build). Fresh-boot non-powered stages passed
(`DETACHED CYCLE` normal/inverted and `ARM EXPLICIT LOGIC` normal/inverted;
logs in the [evidence README](README.md#optimized-explicit-refresh-results-1128ac1-2026-12-19)).

Powered results (one command per fresh flash/boot; normal then separate
inverted, both Ok/verified shutdown/Idle):

| Refresh | Serial result | Profile total / power-up / scan / shutdown (us) | Cycle metrics |
| --- | --- | --- | --- |
| Normal | 2,519,834 us | 2,519,752 / 85,665 / 1,734,411 / 699,676 | 58 frames, 319 blocks, max refill 1,677 us, max late 4 us, min margin 147 us, max handoff 162 us |
| Inverted | 2,519,840 us | 2,519,758 / 85,664 / 1,734,418 / 699,676 | 58 frames, 319 blocks, max refill 1,677 us, max late 4 us, min margin 147 us, max handoff 162 us |

Compared with `c69be52`: full refresh -276,076 us (9.87%), scan -273,940 us
(13.6%), SPV -138,494 us (234,914→96,420), frame-boundary rail checks
-135,683 us (282,675→146,992), shutdown -2,154 us; rows total 1,423,940 us
essentially unchanged. Row streams remain at vendor cadence; remaining scan
overhead is the retained safety checks and setup. Logs:
[normal](1128ac1-powered-normal40.log),
[inverted](1128ac1-powered-invert40.log).

These are CPU-observed/digital results. Operator visual confirmation of the
new normal/inverted panel outputs remains pending; physical timing, rails,
XSTL compliance and independent review of the SPV configuration-check
relaxation remain open.

## Repeatable powered refreshes in one boot (2026-12-19, source 66e058b)

Source `66e058b319e4081b50a33dfc0d332b4b0d0362cb`, archived ELF
`/tmp/inkplate-66e058b/demo` SHA-256
`60a0456db05002dfcce7981a6b7867584846acf6afbf6941992c213c78e83e81`,
archived lock SHA-256
`dfc1ea574a14384e0f3f0f3e222c94f8dc1e5e4c0d1851850429794eae7ada63`
(app/part 220,048 / 4,128,768 bytes; `.text` 154,433 B, `.rwtext` 8,852 B,
stack 45,104 B). Host checks passed (195 default/explicit-feature tests and
200 transport-feature tests plus fmt, Clippy and ESP32 target builds).

The HAL static-cell DMA storage is now initialised once per boot and reused
only after verified stop/detach and shutdown, gated by an explicit active
session flag; a completed refresh ends its session and returns Idle, while
faults and the terminal logic check retain Faulted. The explicit build's
microsecond helper is in IRAM after a detached-cycle layout/timing failure
was resolved without loosening the documented launch envelope.

On one flash/boot with no reset between commands and `STATUS` Idle before
and after each, `ARM EXPLICIT NORMAL` returned Ok 2,519,920 us and the
following `ARM EXPLICIT INVERT` returned Ok 2,519,876 us, both with
`Digital shutdown verified` and `state=Idle`. Profiles: normal total
2,519,837 us (power-up 85,596; scan 1,734,538; shutdown 699,703; valid),
58 frames / 319 blocks, max refill 1,681 us, max late 0 us, min margin
154 us, max handoff 175 us; inverted total 2,519,793 us (power-up 85,547;
scan 1,734,543; shutdown 699,703; valid), max refill 1,693 us, max late
0 us, min margin 133 us, max handoff 175 us. Fresh-boot non-powered
detached normal/inverted and routed logic normal/inverted stages also
passed on the exact ELF. Combined log and details:
[evidence README](README.md#repeatable-explicit-refreshes-66e058b-2026-12-19).

Intermediate findings retained: `5ac98a1` detached-cycle layout drift
deterministically faulted at frame 48 block 20 (Handoff at 42,411 us) and
was fixed by IRAM clock placement, not a deadline change; an intermediate
`55fce80` second session panicked in `static_cell` when the released claim
re-ran the HAL storage macro and tripped the watchdog, leading to the
persistent-storage design. No retry was sent on the panic. Operator visual
confirmation of these final outputs, independent review of the SPV
relaxation, physical timing/rails and XSTL compliance remain open.
