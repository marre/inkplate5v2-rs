# Issue #87 safe fixture and controlled polling/IRQ A/B on `5ba48f7`

Date: 2026-12-20. Board: Inkplate 5 Gen 2, ESP32 revision v3.1, 40 MHz
crystal, 4 MB flash, MAC `d0:ef:76:05:69:98`, CH340 on `/dev/ttyUSB0`.
Source: `5ba48f7aeeafae5e5e5240a03059bc9471720fbb`
(`experiment/87-irq-safe-fixture-ab`, based on PR #95 head `8418b62`).
Toolchains: rustc/cargo `+esp` 1.100.0-nightly (860c29730 2026-11-16),
rustc/cargo `+stable` 1.100.1 (20ddd0171 2026-11-25), espflash 4.7.0,
pinned esp-hal `7d89defe15b838fd0171f168c84c5d684748b65a`, PAC `24c4ff8`.

## Builds, backup and flash identity

- One diagnostics ELF was used for both the safe fixture and both A/B
  modes: `/tmp/inkplate-5ba48f7/demo-diag`, SHA-256
  `b8b29af601c9544dbbb2b394eef51ce1b08f93f724298543fb2ffd691f4ed004`;
  app/part size 213,392 / 4,128,768 bytes (5.17%).
- Archived lock SHA-256:
  `dfc1ea574a14384e0f3f0f3e222c94f8dc1e5e4c0d1851850429794eae7ada63`.
- Full 4 MB flash backup immediately before flashing this ELF:
  `/tmp/inkplate-5ba48f7/flash-before.bin`, SHA-256
  `17f94e23d7e85a6888fc1a15f8b63d8b8bf70899565251b9773d26407564f8fd`
  (spans 0x0–0x3fffff; kept outside the repository). The original stock
  backup from the earlier session remains at
  `/tmp/inkplate-b4c27ce/original-flash.bin`, SHA-256
  `926c5bd6b108dd437952912527d087fffd78ea29e35ecb997d30e0c97d40dbe3`.
- Fresh-boot selection before initialization/refresh: the diagnostics demo
  accepts `INIT POLLED` or `INIT IRQ` at the boot prompt. Both A/B modes used
  the same ELF, board, clocks, PSRAM, chart, diagnostics feature and
  toolchain; no live mode switch occurred. Failing to select within the
  2,000 ms boot window defaults to IRQ.

## Safe panel-off P1.7/GPIO34 fixture

`ARM PGOOD FIXTURE` was run on two separate fresh boots selecting IRQ.
Both boots reported `Initialize: Ok(()); state=Idle`, 4 MiB PSRAM Normal
40 MHz single-core, both 460,800-byte PSRAM probes with `APP=false`, and
`State: Idle` before the command. No panel bias, VCOM, OE, GMODE, SPV or
logic supply was enabled during the panel-off stimulus phase; the
logic-only transport-abort phase afterwards enabled only the 3.3 V logic
supply and clock gate, matching `ARM LOGIC` rules.

The fixture uses the unconnected expansion input P1.7 (GPB_7) and only its
pull-select/pull-enable and interrupt-mask bits to create electrically safe
PCAL INT transitions through the production GPIO34 handler. The schematic
at the board-resources reference maps P1_7 to `GPB_7` and expander `INT`
through JP6/R48 (10 kΩ to 3V3) to GPIO34; the earlier #65 operator reported
no known GPB_7 attachment on this stock board. No panel control or unrelated
expander bit was changed; final readback and `cold_start::prepared`
verification passed in both runs.

| Field | Run 1 | Run 2 |
| --- | --- | --- |
| Result / state | `Ok`, `Faulted` | `Ok`, `Faulted` |
| Low event status before input | `[0, 0x80]` | `[0, 0x80]` |
| Low input bit 7 / status after input | `0` / `[0, 0]` | `0` / `[0, 0]` |
| Low sticky retained after ACK | 1 | 1 |
| Low ISR CCOUNT edge-to-observe | 45,423 cycles | 45,423 cycles |
| Low select-write to ACK (software-observed) | 983 us | 983 us |
| High event status before input | `[0, 0x80]` | `[0, 0x80]` |
| High input bit 7 / status after input | `1` / `[0, 0]` | `1` / `[0, 0]` |
| High sticky retained after ACK | 1 | 1 |
| High ISR CCOUNT edge-to-observe | 33,778 cycles | 33,778 cycles |
| High select-write to ACK (software-observed) | 879 us | 878 us |
| Capture active through mask restore | high, sticky 1 | high, sticky 1 |
| Evidence retained after line disarm | high, sticky 1 | high, sticky 1 |
| Production line arm / disarm | 122 / 26 us | 122 / 25 us |
| Transport abort observed / event phase | true / true | true / true |
| Cleanup and restoration verified | true | true |
| Command duration | 619,832 us | 619,832 us |

At the 240 MHz CPU clock, the CCOUNT intervals are approximately 189.3 us
(low) and 140.7 us (high). These intervals run from the ISR's first-edge
CCOUNT timestamp to the fixture's line-observation CCOUNT: the ISR timestamp
is recorded after interrupt entry, so this is not the physical edge-to-pin
latency and excludes the external INT/GPIO34 analog edge and interrupt-entry
latency. The select-write-to-ACK figures are software-observed host I2C
intervals, not electrical pulse widths. No oscilloscope or logic analyzer
was available.

The high and low transitions each showed the production read-to-clear order:
status pair read before the input ACK returned `[0, 0x80]`; the input read
returned the expected P1.7 level and released INT; the post-input status
pair returned `[0, 0]`; the sticky count remained 1 while the line returned
high. A third armed event was generated, then P1.7 was masked while MCU edge
capture stayed active; final sticky evidence was retained before line
disarm. The production transport callback then saw the retained sticky
event through the real supervision line check in the logic-only stage,
returning the transport supervision error with verified cleanup
(`transport_aborted: true`, `transport_event_observed: true`,
`cleanup_verified: true`).

Logs: [fixture run 1](5ba48f7-fixture.log),
[fixture run 2](5ba48f7-fixture-repeat.log).

### Fixture limits

- The event was generated while armed before the logic-only transport stage;
  it did not arrive asynchronously during DMA row execution. There is no
  safe external signal generator connected to an expander input, and
  changing a PCAL pull requires firmware I2C, so a mid-DMA stimulus and true
  ISR-to-transport-abort latency under DMA load were not measured. The
  production callback and abort/cleanup path were exercised using the
  retained sticky event, and host tests exercise callback-return-during-row
  coverage.
- No event was injected inside the host-I2C arm/disarm transaction windows
  on device; host injection covers every arm transaction and disarm pulse
  boundary. Capture after arm and masking-active capture before disarm were
  exercised on device.
- No fault was injected with panel bias/OE active; no PMIC rail fault,
  POR, analog rail or physical panel timing was measured.

## Controlled same-ELF polling vs IRQ A/B

Each mode used a fresh boot and the same diagnostics ELF, then the same
same-boot sequence without reset: `STATUS` (Idle), `ARM PROFILED NORMAL`,
`ARM PROFILED INVERT`, `ARM PROFILED NORMAL`, `STATUS` (Idle). All six
powered refreshes returned Ok, verified digital shutdown and Idle, with
`events: 0` in every IRQ session.

### Full/scan/power timings

| Mode | Run | Total (us) | Power-up (us) | Scan (us) | Shutdown (us) | Profile total (us) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| POLLED | 1 | 2,519,685 | 88,427 | 1,736,216 | 695,042 | 2,519,685 |
| POLLED | 2 | 2,519,708 | 88,430 | 1,736,238 | 695,040 | 2,519,708 |
| POLLED | 3 | 2,519,710 | 88,432 | 1,736,238 | 695,040 | 2,519,710 |
| IRQ | 1 | 2,659,028 | 95,477 | 1,865,994 | 697,557 | 2,659,028 |
| IRQ | 2 | 2,659,045 | 95,422 | 1,866,063 | 697,560 | 2,659,045 |
| IRQ | 3 | 2,659,047 | 95,425 | 1,866,062 | 697,560 | 2,659,047 |

IRQ minus POLLED (repeat runs 2/3): total +139,337 us (+5.53%);
scan +129,824 us (+7.48%); power-up +6,993 us (+7.91%); shutdown
+2,520 us (+0.36%). Both modes reported `valid=true`.

### Row margin and frame profile

| Metric | POLLED | IRQ | Delta |
| --- | ---: | ---: | ---: |
| Max refill (us) | 1,590 | 1,590 | 0 |
| Max late (us) | 1 | 1 | 0 |
| Min margin (us) | 255 | 253 | -2 |
| Max handoff (us) | 190 | 190 | 0 |
| Uniform rail_before (us) | 2,575 | 3,490 | +915 |
| Uniform setup (us) | 100,651 | 162,624 | +61,973 |
| Uniform SPV subset (us) | 85,032 | 144,589 | +59,557 |
| Uniform rows (us) | 851,044 | 851,066 | +22 |
| Uniform settle (us) | 11,619 | 11,612 | -7 |
| Uniform rail_after (us) | 124,726 | 171,465 | +46,739 |
| Image setup (us) | 42,734 | 53,838 | +11,104 |
| Image SPV subset (us) | 17,128 | 28,355 | +11,227 |
| Image rows (us) | 572,472 | 572,490 | +18 |
| Image settle (us) | 2,591 | 2,590 | -1 |
| Image rail_after (us) | 26,195 | 34,941 | +8,746 |

Frame ranges (us): POLLED uniform `[22176, 25266]`, image `[71272, 73499]`;
IRQ uniform `[24394, 28410]`, image `[73489, 75626]`. Explicit cycle
elapsed was 1,736,242 us (POLLED) / 1,866,065 us (IRQ), both 58 frames,
319 blocks.

### Transaction counts and supervision cost

| Counter | POLLED | IRQ | Delta |
| --- | ---: | ---: | ---: |
| Total I2C transactions | 2,626 | 3,507 | +881 |
| Power-up phase | 491 | 536 | +45 |
| Arm subset / arm time | 0 / 11 us* | 27 / 4,300 us | +27 / +4,289 us |
| Frame-0 rail_before | 18 | 24 | +6 |
| Setup / SPV subset | 696 / 696 | 1,160 / 1,160 | +464 / +464 |
| Rows / settle | 0 / 0 | 0 / 0 | 0 |
| rail_after | 1,044 | 1,392 | +348 |
| Shutdown | 377 | 395 | +18 |
| Disarm subset / disarm time | 0 / 13 us* | 15 / 2,149 us | +15 / +2,136 us |
| Checkpoints / input checks / line checks | 0 / 0 / 0 | 125 / 232 / 48,355 | — |
| Events | 0 | 0 | — |

\*Polled arm/disarm times are only the timer-call overhead around the empty
polled path, not bus work.

The +881 transactions are almost entirely extra IRQ-shadow status/input I2C
reads: +464 in SPV transitions (8 per frame), +348 in post-frame audits
(6 per frame), +27 arm, +15 disarm, +6 in the first rail_before check and
+21 in other power-up/shutdown cleanup. The measured time delta over the
scan is ~130 ms, of which ~70.8 ms is the SPV subset, ~55.5 ms rail_after
and ~0.9 ms rail_before; arm plus disarm cost ~6.45 ms and the remaining
~5.3 ms is other power-up/cleanup and bookkeeping. Roughly 96% of the
+139.3 ms overhead is therefore extra I2C communication. The GPIO
level/pending/sticky line checks and ISR add ~40 us to row time across the
whole scan and do not change refill timing or handoff margins.

### Historical references

| Path | `a7e70e3` (#84) | `b4c27ce` (#95) | This ELF POLLED | This ELF IRQ |
| --- | ---: | ---: | ---: | ---: |
| Full refresh (us) | 2,513,064 | 2,635,576 | 2,519,710 | 2,659,047 |
| Scan (us) | 1,727,816 | 1,840,448 | 1,736,238 | 1,866,062 |
| Power-up (us) | 85,462 | 92,541 | 88,432 | 95,425 |
| Shutdown (us) | 699,698 | 702,478 | 695,040 | 697,560 |
| Max refill / min margin (us) | 1,597 / 248 | 1,587 / 253 | 1,590 / 255 | 1,590 / 253 |

These are separate builds/runs: the current ELF includes the fixture and
A/B instrumentation and code-layout changes, so the historical columns are
context only. The same-ELF POLLED vs IRQ table above is the controlled
comparison. No powered-panel fault, brownout, POR or deliberate fault
injection was performed, and no physical image visual confirmation was
recorded for this run.

Logs: [POLLED A/B](5ba48f7-ab-polled.log), [IRQ A/B](5ba48f7-ab-irq.log).
The raw serial logs were normalized only by removing leading CH340/reset
noise before the ROM banner and normalizing line endings to LF.
