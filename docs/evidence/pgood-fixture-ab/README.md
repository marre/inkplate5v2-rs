# Issue #87 safe fixture and controlled polling/IRQ A/B on `8f74f1a`

Date: 2026-12-20. Board: Inkplate 5 Gen 2, ESP32 revision v3.1, 40 MHz
crystal, 4 MB flash, MAC `d0:ef:76:05:69:98`, CH340 on `/dev/ttyUSB0`.
Source: `8f74f1a0a9c9624e045db7face4f56a3a0336a53`
(`experiment/87-irq-safe-fixture-ab`, based on PR #95 head `8418b62`).
This supersedes the first flashed experiment `5ba48f7` after the Codex
review fix retained the fixture transport primary error when cleanup also
fails and added the combined-failure regression test; the device evidence
below was rerun on the exact rebuilt corrected ELF.
Toolchains: rustc/cargo `+esp` 1.100.0-nightly (860c29730 2026-11-16),
rustc/cargo `+stable` 1.100.1 (20ddd0171 2026-11-25), espflash 4.7.0,
pinned esp-hal `7d89defe15b838fd0171f168c84c5d684748b65a`, PAC `24c4ff8`.

## Builds, backup and flash identity

- One diagnostics ELF was used for both the safe fixture and both A/B
  modes: `/tmp/inkplate-8f74f1a/demo-diag`, SHA-256
  `7c621c098e61bdaca143673763612f4df930a49bfd2fc4901fda465d444be8bf`;
  app/part size 212,992 / 4,128,768 bytes (5.16%).
- Archived lock SHA-256:
  `dfc1ea574a14384e0f3f0f3e222c94f8dc1e5e4c0d1851850429794eae7ada63`.
- Full 4 MB flash backup immediately before flashing this ELF:
  `/tmp/inkplate-8f74f1a/flash-before.bin`, SHA-256
  `3362e6837a13ab8cdd30ddc1f658a36df0057d1a6426bcb57e66952e7e7b12a0`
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
| Low ISR CCOUNT edge-to-observe | 40,032 cycles | 40,032 cycles |
| Low select-write to ACK (software-observed) | 980 us | 980 us |
| High event status before input | `[0, 0x80]` | `[0, 0x80]` |
| High input bit 7 / status after input | `1` / `[0, 0]` | `1` / `[0, 0]` |
| High sticky retained after ACK | 1 | 1 |
| High ISR CCOUNT edge-to-observe | 34,054 cycles | 34,054 cycles |
| High select-write to ACK (software-observed) | 871 us | 870 us |
| Capture active through mask restore | high, sticky 1 | high, sticky 1 |
| Evidence retained after line disarm | high, sticky 1 | high, sticky 1 |
| Production line arm / disarm | 129 / 22 us | 129 / 22 us |
| Transport abort observed / event phase | true / true | true / true |
| Cleanup and restoration verified | true | true |
| Command duration | 619,421 us | 619,422 us |

At the 240 MHz CPU clock, the CCOUNT intervals are approximately 166.8 us
(low) and 141.9 us (high). These intervals run from the ISR's first-edge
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

Logs: [fixture run 1](8f74f1a-fixture.log),
[fixture run 2](8f74f1a-fixture-repeat.log).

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
| POLLED | 1 | 2,517,601 | 87,760 | 1,735,416 | 694,425 | 2,517,601 |
| POLLED | 2 | 2,517,769 | 87,828 | 1,735,516 | 694,425 | 2,517,769 |
| POLLED | 3 | 2,517,757 | 87,823 | 1,735,509 | 694,425 | 2,517,757 |
| IRQ | 1 | 2,657,478 | 94,774 | 1,865,781 | 696,923 | 2,657,478 |
| IRQ | 2 | 2,657,614 | 94,781 | 1,865,905 | 696,928 | 2,657,614 |
| IRQ | 3 | 2,657,600 | 94,777 | 1,865,895 | 696,928 | 2,657,600 |

IRQ minus POLLED (repeat runs 2/3): total +139,843 us (+5.55%);
scan +130,386 us (+7.51%); power-up +6,954 us (+7.92%); shutdown
+2,503 us (+0.36%). Both modes reported `valid=true`.

### Row margin and frame profile

| Metric | POLLED | IRQ | Delta |
| --- | ---: | ---: | ---: |
| Max refill (us) | 1,588 | 1,588 | 0 |
| Max late (us) | 1 | 1 | 0 |
| Min margin (us) | 255 | 253 | -2 |
| Max handoff (us) | 190–191 | 191 | ~0 |
| Uniform rail_before (us) | 2,541 | 3,463 | +922 |
| Uniform setup (us) | 101,301 | 163,560 | +62,259 |
| Uniform SPV subset (us) | 85,205 | 144,827 | +59,622 |
| Uniform rows (us) | 850,820 | 850,820 | 0 |
| Uniform settle (us) | 11,521 | 11,571 | +50 |
| Uniform rail_after (us) | 123,883 | 170,886 | +47,003 |
| Image setup (us) | 42,747 | 53,845 | +11,098 |
| Image SPV subset (us) | 17,154 | 28,379 | +11,225 |
| Image rows (us) | 572,373 | 572,408 | +35 |
| Image settle (us) | 2,627 | 2,627 | 0 |
| Image rail_after (us) | 25,985 | 34,658 | +8,673 |

Frame ranges (us): POLLED uniform `[22166, 25170]`, image `[71244, 73454]`;
IRQ uniform `[24391, 28333]`, image `[73455, 75576]`. Explicit cycle
elapsed was 1,735,513 us (POLLED) / 1,865,900 us (IRQ), both 58 frames,
319 blocks.

### Transaction counts and supervision cost

| Counter | POLLED | IRQ | Delta |
| --- | ---: | ---: | ---: |
| Total I2C transactions | 2,626 | 3,507 | +881 |
| Power-up phase | 491 | 536 | +45 |
| Arm subset / arm time | 0 / 11 us* | 27 / 4,294 us | +27 / +4,283 us |
| Frame-0 rail_before | 18 | 24 | +6 |
| Setup / SPV subset | 696 / 696 | 1,160 / 1,160 | +464 / +464 |
| Rows / settle | 0 / 0 | 0 / 0 | 0 |
| rail_after | 1,044 | 1,392 | +348 |
| Shutdown | 377 | 395 | +18 |
| Disarm subset / disarm time | 0 / 11 us* | 15 / 2,126 us | +15 / +2,115 us |
| Checkpoints / input checks / line checks | 0 / 0 / 0 | 125 / 232 / 48,355 | — |
| Events | 0 | 0 | — |

\*Polled arm/disarm times are only the timer-call overhead around the empty
polled path, not bus work.

The +881 transactions are almost entirely extra IRQ-shadow status/input I2C
reads: +464 in SPV transitions (8 per frame), +348 in post-frame audits
(6 per frame), +27 arm, +15 disarm, +6 in the first rail_before check and
+21 in other power-up/shutdown cleanup. The measured time delta over the
scan is ~130.4 ms, of which ~70.8 ms is the SPV subset, ~55.7 ms rail_after
and ~0.9 ms rail_before; arm plus disarm cost ~6.4 ms and the remaining
~5.6 ms is other power-up/cleanup and bookkeeping. Roughly 96% of the
+139.8 ms overhead is therefore extra I2C communication. The GPIO
level/pending/sticky line checks and ISR add ~35 us to row time across the
whole scan and do not change refill timing or handoff margins.

### Historical references

| Path | `a7e70e3` (#84) | `b4c27ce` (#95) | This ELF POLLED | This ELF IRQ |
| --- | ---: | ---: | ---: | ---: |
| Full refresh (us) | 2,513,064 | 2,635,576 | 2,517,757 | 2,657,600 |
| Scan (us) | 1,727,816 | 1,840,448 | 1,735,509 | 1,865,895 |
| Power-up (us) | 85,462 | 92,541 | 87,823 | 94,777 |
| Shutdown (us) | 699,698 | 702,478 | 694,425 | 696,928 |
| Max refill / min margin (us) | 1,597 / 248 | 1,587 / 253 | 1,588 / 255 | 1,588 / 253 |

These are separate builds/runs: the current ELF includes the fixture and
A/B instrumentation and code-layout changes, so the historical columns are
context only. The same-ELF POLLED vs IRQ table above is the controlled
comparison. No powered-panel fault, brownout, POR or deliberate fault
injection was performed, and no physical image visual confirmation was
recorded for this run.

Logs: [POLLED A/B](8f74f1a-ab-polled.log), [IRQ A/B](8f74f1a-ab-irq.log).
The raw serial logs were normalized only by removing leading CH340/reset
noise before the ROM banner and normalizing line endings to LF.
