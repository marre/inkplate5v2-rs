> **Archived experiment record.** This document describes a retired experiment; the implementation surface was removed in the consolidated driver. Evidence and rationale are retained; see [HISTORY.md](../HISTORY.md) and [docs/archive.md](archive.md).

Before flashing, apply the [mandatory layout check](testing.md#testing-and-hardware-validation).
Historical commands that omit the partition table can destroy settings.

# Explicit uniform logic-only qualification

**Logic-only counts pass for 1, 2, 3, 4, 8, 16, 32 and 720 rows, and
bounded 2/8/49-chain 720-row sessions, on 2026-12-18; physical
qualification remains open.** Earlier trials on the
attached ESP32 v3.1 board counted one row for multi-row explicit chains.
The `I2S_CONF1_REG` `TX_STOP_EN` auto-stop bit in the explicit 16-bit
profile froze the parallel output after row 0 while the DMA still
consumed the remaining descriptors at the programmed cadence. Clearing
`TX_STOP_EN` (CONF1 `0x189` → `0x89`) restored exact expected counts for
all staged chains; the native 8-bit transport and profile are unchanged.
See [Root cause and resolution](#2026-12-18-root-cause-and-resolution).

This is instrument-free functional evidence only. Powered refresh, bias,
OE, GMODE, SPV, analog rail measurements, scope timing, the ED052TC4
XSTL hold-time discrepancy and optical equivalence remain unverified and
unauthorized. The 720-row PCNT residue cannot exclude whole wraps. This
document grants no authorization.

The earlier `blocked`/`unresolved` notes below describe the builds that
were tested before this resolution.

| Evidence | Observation |
| --- | --- |
| [2761882](evidence/pr71/2761882-1.log) | One extra CL rise during cleanup |
| [a3f6eaa](evidence/pr71/a3f6eaa.log) | Driven-low handover passed for one and two rows. The 32-row mismatch preceded release. |
| [5e69421](evidence/pr71/5e69421.log) | Descriptor checks passed. The 32-row transfer took 889 µs versus 145 µs for one row. |
| [86e8c59](evidence/pr71/86e8c59.log) | Three samples from 162 to 611 µs all showed 336 CL and one LE. |
| [e8e5ace](evidence/pr71/e8e5ace.log) | Alternating two addresses gave the same result. Reverted in ec3e333. |
| [a9fa15a](evidence/pr71/a9fa15a.log) | Both asymmetric and identical two-row payloads passed with consecutive addresses. |
| [46b92c6](evidence/pr71/46b92c6.log) | Two identical rows also passed with a shared buffer. |
| [f5bfe86 3 rows](evidence/pr71/f5bfe86-3.log), [32 rows](evidence/pr71/f5bfe86-32.log) | `TX_STOP_EN=1` diagnostic build: one-row counts again; 32-row chain reached its EOF descriptor while 145 CPU pad samples saw no lane transitions. |
| [a89372b 3 rows](evidence/pr71/a89372b-3.log), [32 rows](evidence/pr71/a89372b-32.log) | Control with CONF1 `0x89`: exact counts restored, pad transitions observed, staged 1–720 checks passed. |
| [af6d141 1–720 rows](evidence/pr71/af6d141-32.log) | Exact final candidate: all staged fresh-boot checks and repeats passed with exact expected counts. |

All sessions listed above ended with verified digital cleanup. The
earlier 32-row discrepancy is resolved as described below; the final
staged sequence on the lean candidate used ELF SHA-256
`af6d141c070a4bfe204f40347f76082866e36f986f6284650b0752708f99e1e5`.
No external instruments were available; counts and CPU sampling cannot
establish physical timing or optical behavior.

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

The XSTL hold conflict is the concrete SPH/XSTL issue: the native
functional baseline counts 320 XCL periods with SPH low, while the datasheet limits
the XSTL low window to at most 240·tcy − tstls. These are not electrically
equivalent claims. Record the scope-measured low width and resolve with the
panel/vendor before claiming ED052TC4 timing compliance or changing the
production schedule. Likewise do not equate the finite 24 µs row cadence
with the vendor grayscale image cadence or optical exposure.

The [native timing history](i2s-transport.md) records the vendor
MicroPython EOF-based SPH release and native trials at 336, 319 and
320 gated clocks. The explicit compiler instead schedules the transition
in the words themselves. Neither the vendor release event nor a native
320-count pass establishes a shorter panel-side pulse. Keep the existing
schedule. The resolution disposition for the optical PoC is the documented
functional-equivalence contract in [panel timing](panel-timing.md#xstl-hold-contract-for-the-optical-proof-of-concept-2026-12-19);
strict datasheet compliance still requires vendor clarification and scope
measurement.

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

The explicit 16-bit profile writes CONF1 `0x89` (`EXPLICIT_CONF1`:
TX_PCM_CONF=1, TX_PCM_BYPASS=1, RX_PCM_BYPASS=1, `TX_STOP_EN` clear).
Finite chains stop with the checked total-EOF/TX-idle/stop/TX_START
sequence below. The native 8-bit profile keeps `TX_STOP_EN` set. See
[Root cause and resolution](#2026-12-18-root-cause-and-resolution).

## Commands and test paths

One command per fresh boot/reset; after any attempt the controller is
Faulted. `STATUS` is read-only and `RECOVER` attempts containment without
rearming. While Faulted, only STATUS and RECOVER remain available.

| Command | Rows | Descriptor/data plan | PCNT expected (16-bit) |
| --- | ---: | --- | --- |
| `ARM UNIFORM 1` | 1 | slot 0 = 0x55; slot 1 = 0xaa unused slot trap; one descriptor, EOF only | CL=336, SPH-low=320, LE=1, D0=320, D1=0 |
| `ARM UNIFORM 2` | 2 | two distinct staged rows: slot 0 = 0x55, slot 1 = 0xaa; descriptor 0→slot 0, 1→slot 1, EOF last only | CL=672, SPH-low=640, LE=2, D0=320, D1=320 |
| `ARM UNIFORM 2 AA` | 2 | diagnostic pair only, both slots 0xaa, same 0→1 order and EOF as asymmetric pair | CL=672, SPH-low=640, LE=2, D0=0, D1=640 |
| `ARM UNIFORM 2 REPEAT` | 2 | both descriptors → slot 0 = 0xaa, slot 1 = 0x55 unused trap, EOF last only | CL=672, SPH-low=640, LE=2, D0=0, D1=640 |
| `ARM UNIFORM 3` | 3 | 3 descriptors all → slot 0 = 0xaa; slot 1 = 0x55 trap; EOF last only | CL=1008, SPH-low=960, LE=3, D0=0, D1=960 |
| `ARM UNIFORM 4` | 4 | 4 descriptors all → slot 0 = 0xaa; slot 1 = 0x55 trap; EOF last only | CL=1344, SPH-low=1280, LE=4, D0=0, D1=1280 |
| `ARM UNIFORM 8` | 8 | 8 descriptors all → slot 0 = 0xaa; slot 1 = 0x55 trap; EOF last only | CL=2688, SPH-low=2560, LE=8, D0=0, D1=2560 |
| `ARM UNIFORM 16` | 16 | 16 descriptors all → slot 0 = 0xaa; slot 1 = 0x55 trap; EOF last only | CL=5376, SPH-low=5120, LE=16, D0=0, D1=5120 |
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

## What the onboard counters establish

In pinned [esp-hal 7d89def](https://github.com/esp-rs/esp-hal/blob/7d89defe15b838fd0171f168c84c5d684748b65a/esp-hal/src/pcnt/unit.rs#L93-L173),
`Unit::new` clears CONF0. This leaves both limit enables clear, the
configuration documented by `set_high_limit(None)` and
`set_low_limit(None)` for signed wrap. `PadCounters` (module retired; archived in prior branches)
leaves those limits disabled and reads the signed count as `u16`.
For example, 241920 CL edges leave 45312 (signed −20224). An error
of 65536 edges is invisible in that channel. Shorter runs cannot certify
the full chain.

After the checked logic preflight and profile setup, the probe enables
the input buffers and starts all five counters before [routing](../src/transport/pins.rs).
CL is enabled last and disabled first. The pinned HAL's
[Flex::peripheral_input](https://github.com/esp-rs/esp-hal/blob/7d89defe15b838fd0171f168c84c5d684748b65a/esp-hal/src/gpio/mod.rs#L1520-L1526)
enables input independently of output. Input buffers on uncounted lanes
are briefly enabled to identify the owned pin, then disabled before drive.

The [ESP32 TRM v5.9, chapter 6](https://documentation.espressif.com/esp32_technical_reference_manual_en.pdf#page=130)
lists constant output enable for I2S1 DATA8–19. The pinned HAL's
[output connection](https://github.com/esp-rs/esp-hal/blob/7d89defe15b838fd0171f168c84c5d684748b65a/esp-hal/src/gpio/interconnect.rs#L275-L284)
selects peripheral enable. Clearing GPIO_ENABLE alone cannot hold such
a route disabled. For this explicit experiment only, Flex initialization
selects GPIO function. The private transport clears each software enable
and checks GPIO_ENABLE or GPIO_ENABLE1 before installing that lane.
It uses one 32-bit read-modify-write to GPIO_FUNCn_OUT_SEL_CFG
(`0x3ff44530 + 4*n`, ordinary RW). It selects signal 174–185, sets
OEN_SEL (bit 10), clears inversion bits 9 and 11 and preserves reserved
bits. It checks all twelve defined bits before enabling any driver.
A `MatrixReadback` failure stops setup and cleanup detaches all lanes,
including partially installed routes. Error containment releases GPIO0 first.
The native transport is unchanged. Readback cannot establish physical
handover behavior.

The controller (`uniform.rs`, retired and archived in prior branches) and
chain adapter (`registers/explicit/uniform.rs`, retired and archived in prior branches) sample
without clearing between checks:

| Checkpoint | Required totals | Failure |
| --- | --- | --- |
| After routing and logic recheck | All zero | `Handover { before_chain: true, … }`, no chain |
| After reset and descriptor preparation, before start | All zero | `PreStartEdges`, no chain |
| After successful finite stop | Command table | `Counts` |
| After cleanup, before probe disconnect | Unchanged since stop | `Handover { before_chain: false, … }` with cleanup result |

### Chain diagnostics in current builds

The example prints `Chain progress: Progress { … }` after every armed
call from the caller-owned `PadCounters`. It is read-only diagnostics,
not part of the count acceptance gate, and contains:

- `samples`: up to 16 `ProgressSample { us, counts, lanes, state,
  int_raw, outlink_dscr }` entries at the existing deadline-check polls
  (every 256 polling iterations), with all five PCNT counts and an
  instantaneous CPU lane sample. Times are CPU observations relative to
  link start. The three register fields are sequential reads after the
  counts, recorded for correlation only (`state` bit 0 is TX_IDLE,
  `int_raw` bits 12/14/16 are OUT_EOF/OUT_DSCR_ERR/OUT_TOTAL_EOF, and
  `outlink_dscr` is the current descriptor address); they are not an
  acceptance predicate. `lanes` bit order is 0=CL (GPIO0), 1=SPH (GPIO33),
  2=LE (GPIO2), 3=D0 (GPIO4), 4=D1 (GPIO5); only those five lanes have
  input buffers enabled. For 1–2 rows the chain usually completes before
  the first 256-poll check, so only the completion sample is present.
- `pads`: cumulative `PadTally { saw_high, saw_low, last, transitions,
  samples }` updated by CPU GPIO input-register reads on every polling
  iteration. It records which levels were observed and consecutive-sample
  mask changes. It is CPU sampling, not an edge counter: it can show a
  frozen output and rule out a pure PCNT plateau, but cannot prove lane
  ordering, setup/hold or absence of short glitches.
- `fifo_ready_us`, `tx_started_us`, `complete_us`, `chain_us`: CPU
  elapsed stamps. `chain_us` includes diagnostic polling/sampling
  overhead and is not a physical row-cadence measurement. `complete_us`
  is when total EOF and TX idle were first observed; `chain_us` is after
  the checked stop.
- `exact`, `exact_max_gap_us`, `exact_updates`: non-wrapping PCNT totals
  accumulated from bounded snapshots (`MAX_EXACT_GAP_US=1000`, plausible
  edge-rate bound 32/µs + 128 slack). Any reversed timestamp, larger gap,
  zero-gap change or implausible delta makes `exact` `None`. One-shot and
  session reports require exact totals to match the expected raw totals;
  missing/mismatched exact totals fail closed as a count error.
- `end_i2s`: raw read-only snapshot after the chain:
  `I2sProgress { out_link, outlink_dscr, outlink_dscr_bf0,
  outlink_dscr_bf1, out_eof_des, out_eof_bfr_des, int_raw, state, conf,
  lc_conf }`. Values are diagnostics only; for example `state=1` is
  TX_IDLE and `int_raw=0x1182a` includes out_done, out_eof, out_total_eof
  and tx_rempty.
- `end`: final counts and CPU lane sample.

UART output occurs only after the chain and cleanup; no in-chain output
is added. PCNT reads do not pause or reset the counters.

### Driven clock and released GPIO0

The [native probe in PR 67](https://github.com/marre/inkplate5v2-rs/blob/77652ecf78d7b5816f270e7db11586c9dc445da7/docs/testing.md#gpio0-release-cause-and-hardware-validation-2026-12-17)
identified a rising edge from the GPIO0 pull-up on release. This is the
working explanation for the 337th count on `2761882`. The explicit route
uses DATA19 with software output enable instead of native BCK.

After a checked chain, successful suppression and confirmed stop, require
GPIO0 low. Preload the GPIO latch low and switch the selector to GPIO
while still driven. Detach the other lanes, wait 2 µs and require GPIO0
still low. Keep counting through this interval, then pause PCNT with
the unconditional CL counter last. Disable GPIO0 drive, wait 2 µs and
require a high input before disabling the input buffer. Any unexpected
level or change in CL across the pause fails transport cleanup with
`ClockRelease`. Check all five frozen totals against the chain snapshot.
Never subtract a count. Earlier failures still take the immediate
detachment path. Recovery runs even if the release check fails.

Reads are sequential. The released level is a digital sample. PCNT
cannot distinguish additional transitions after pause, establish the
cause of the earlier count or prove the absence of panel-side glitches.

A successful finish checks total EOF and TX idle, requests stop, clears
TX_START and checks idle and TX_START again before clearing DMA pending.
On failure, cleanup attempts stop and detaches even if stop fails.
Storage stays claimed. Neither detachment nor a timeout proves DMA stopped.

## Physical qualification with a scope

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
   OE/GMODE/SPV/PWRUP/VCOM never assert. Use the scope to distinguish
   active drive from passive transitions at release.
5. Shutdown: confirm digital shutdown evidence in serial and, where
   accessible, rail decay after the guarded dwell. Digital indicators are
   not analog rail measurements.

## Before either procedure

Review the firmware and procedure locally before use. Verify a clean
checkout and record the exact revision and local check results.
CI and independent Codex review are required before merge. Local
qualification may proceed without waiting for them.
Record board revision, jumpers, known-good full-flash backup and ROM
recovery method. Obtain explicit operator approval for the selected
procedure, revision and stages before flashing or routing. No unattended
commands or retries.

```sh
git rev-parse HEAD
git status --short
. "$HOME/export-esp.sh"
rustc +esp -Vv
cargo +esp build --release --example uniform_logic --features explicit-uniform-logic --target xtensa-esp32-none-elf -Zbuild-std=core
ELF=target/xtensa-esp32-none-elf/release/examples/uniform_logic
sha256sum Cargo.lock "$ELF"
```

Archive the lockfile and ELF. After approval, verify the serial port and
flash with `espflash flash --port /dev/ttyUSB0 --baud 115200 --monitor --log-format serial "$ELF"`.

### Instrument-free functional check

1. Save timestamped serial output from boot. Require
   `Initialize: Ok(()); state=Idle` and the command menu. Confirm
   `STATUS` returns `State: Idle`. Leave bias, OE, GMODE and SPV inactive.
2. Enter only `ARM UNIFORM 1`. Require an **Ok** report with the requested
   row count and all five table values, followed by `state=Faulted` and a
   `Chain progress` line. Success includes verified digital cleanup.
   Faulted alone proves nothing. Record `operation_us` for the whole call
   including logic activation, chain and shutdown. It excludes serial
   printing and cannot establish row cadence. Record `chain_us` on success
   or count mismatch. This is CPU elapsed time from link start through
   checked stop including observation overhead. At 24 µs per programmed
   row, compare broadly with 24 µs for one row, 768 µs for 32 and
   17,280 µs for 720, allowing for setup, polling and stop overhead.
   Timing alone cannot certify transmitted rows.
3. After reviewing each pass, reset and repeat step 1 before each next
   approved command, in order, one per boot —
   `ARM UNIFORM 2`, `ARM UNIFORM 32`, `ARM UNIFORM 720`. Optional
   intermediate chain-length controls `ARM UNIFORM 2 AA`,
   `ARM UNIFORM 2 REPEAT`, `ARM UNIFORM 3`, `4`, `8` and `16` use the same
   fresh-boot rule. Compare the 720-row residues even if every shorter
   run passed. For repeatability, compare independent approved passes of
   the same stage and ELF.
4. Stop at functional evidence. These totals cannot establish row order,
   all lane values, clock timing, handover edges, panel-side setup/hold,
   analog rail levels or optical exposure. Keep physical qualification open.

### Instrumented check

Obtain separate approval and arm the scope **before** each command.
Follow the same boot, order and serial checks, adding every capture above.
Require exact physical totals including the unwrapped 720-row counts,
correct order and no unintended panel clocks on assertion or release. Archive traces
with each serial log. Review timing against the specification separately.

### Stop conditions for both procedures

Stop on any error, unexpected reset, missing output, mismatch, abnormal
timing, unexpected control activity or uncertainty. Preserve the complete
primary and cleanup reports. Do not reset to retry or advance.
`RECOVER` is for supervised containment only. Re-establish safe shutdown
before any further work. Keep the native transport as fallback.
Neither procedure authorizes vertical start, bias, OE, powered refresh
or optical testing.

## 2026-12-18 instrument-free result — stopped after one row

[Serial log](evidence/pr71/2761882-1.log) for
`2761882318ca44dbc1ae6a8f9d0553438ab61eb1`. Timestamps mark host
collection, not edge times. Flash verified with espflash 4.7.0 at
115200 baud on /dev/ttyUSB0, ESP32 v3.1, 40 MHz crystal, 4 MB flash.
Operator confirmed unchanged board/jumpers and recovery. Local release
build as above with the archived lockfile, offline and locked, rustc
1.100.0-nightly (860c29730), esp-hal 7d89def. SHA-256 values:

- ELF `921a31625ed0bd933c8eb068222733ad5e7e44234fe06819a275ef8c20ce1ecd`
- Cargo.lock `dfc1ea574a14384e0f3f0f3e222c94f8dc1e5e4c0d1851850429794eae7ada63`

Initialization and STATUS reported Idle. The one-row command passed the
pre-start checks and the post-chain totals. The whole operation failed
after 604606 µs with `Handover { before_chain: false }`.

| Snapshot | CL | SPH-low | LE | D0 high | D1 high |
| --- | ---: | ---: | ---: | ---: | ---: |
| After chain stop | 336 | 320 | 1 | 320 | 0 |
| After cleanup | 337 | 320 | 1 | 320 | 0 |

Suppression, transport shutdown and digital recovery returned Ok. Final
expander output latches were 0xc0 and 0xfe. STATUS confirmed Faulted.
No reset, retry, longer chain, bias, OE, GMODE, SPV or refresh followed.

The final programmed guard has CL low, SPH high and data zero. A rise
on release of GPIO0 is consistent with the counts. They cannot locate
the edge relative to driver disable or establish whether it reached the
panel. Keep the zero-extra-edge criterion. Before further qualification,
distinguish activity while still driven from the release interval, for
example by sampling PCNT immediately before GPIO0 output disable after
the stop check. Preserve unconditional detachment and the final check.
Physical timing, panel-side clocks and analog shutdown remain unverified.

## 2026-12-18 driven GPIO0 handover — stopped at 32 rows

[Serial log](evidence/pr71/a3f6eaa.log) for
`a3f6eaaa9d4739c79dc026c092820aa4682c75ca`, host collection timestamps.
Same board, toolchain and lockfile as the previous run. Verified release
ELF SHA-256 `51caf7ad0464bef65fe0ac81f30c3e74c6fa5b683326c541bad737188e690353`.
Fresh boot, successful initialization and STATUS Idle before each command.

| Rows requested | CL | SPH-low | LE | D0 high | D1 high | Operation µs | Result |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| 1 | 336 | 320 | 1 | 320 | 0 | 604563 | Passed |
| 2 | 672 | 640 | 2 | 320 | 320 | 604588 | Passed |
| 32 | 336 | 320 | 1 | 0 | 320 | 605189 | Counts failure before release |

The first two runs passed the driven handover and released-level checks.
On the third run PCNT totals match one 0xaa row. The required totals were
10752, 10240, 32, 0, 10240. This failure preceded the diagnostic release
path. Suppression, stop and digital power recovery succeeded. All attempts
ended Faulted as designed. No retry or 720-row command followed.

The linked row-count table at 0x3ffb06b0 contains 1, 2, 32 and 720.
Neither that table nor the whole-call time establishes how many descriptors
DMA consumed. No panel-side waveform, analog or optical evidence was
collected. Bias, OE, GMODE, SPV and refresh stayed outside this test.


### Follow-up diagnostics

Before start, check each prepared descriptor against the requested row
count, contiguous successor, expected buffer, DMA owner, length, size and
last-only EOF. `UniformDescriptor(i)` identifies a zero-based failing
index and prevents the start. The check never follows stored pointers.
It checks the CPU view before transfer. Keep the PCNT gate unchanged
regardless of descriptor checks and elapsed time. The new `chain_us`
field was unavailable on a3f6eaa.

## 2026-12-18 descriptor checks and chain timing — stopped at 32 rows

[Serial log](evidence/pr71/5e69421.log) for
`5e69421f8c113939cbedc8e49dd977df1c6705b3`, host collection timestamps.
Same board, toolchain and lockfile as a3f6eaa. Verified release ELF
SHA-256 `cdbd11608cbb352a0c08b01c2ca680b6b3d7bfcb3036f45df284fe2b421b1c62`.
Fresh boot, successful initialization and STATUS Idle before each command.
All three passed the CPU descriptor checks and finite transfer stop checks.

| Rows requested | CL | SPH-low | LE | D0 high | D1 high | Chain µs | Operation µs | Result |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| 1 | 336 | 320 | 1 | 320 | 0 | 145 | 604621 | Passed |
| 2 | 672 | 640 | 2 | 320 | 320 | 166 | 604637 | Passed |
| 32 | 336 | 320 | 1 | 0 | 320 | 889 | 605321 | Counts failure before release |

The 32-row command again reported one row's totals before GPIO0 release.
The elapsed difference from one row was 744 µs, equal to 31 nominal
24 µs intervals. This is consistent with a full-length transfer but
cannot prove what appeared on the pads. The failure is below PCNT wrap.
Keep the strict 10752/10240/32/0/10240 gate. Suppression, stop and digital
recovery passed (final latches 0xc0/0xfe). STATUS confirmed Faulted.
No reset, retry, 720-row command or powered test followed.

### Historical 32-row progress samples (5e69421/86e8c59 builds)

Those builds recorded up to three tuples of (elapsed µs from link start,
CL, LE), one at the first completion-wait deadline check in each interval
0–299, 300–599 and 600–999 µs, and the tuples were embedded in the count
error. A missing sample meant no observation in that interval. Keep that
format when reading the historical logs; current builds use the
`Chain progress` diagnostics described under
[Chain diagnostics in current builds](#chain-diagnostics-in-current-builds).

## 2026-12-18 progress samples — first row then no further counts

[Serial log](evidence/pr71/86e8c59.log) for
`86e8c59d35ede4b7141a7838b5afdb0f60fa9455`. Same board, toolchain,
lockfile and local release procedure, fresh Idle boot for each stage.
ELF SHA-256 `9ea9522e0d8141f2d9e188b2befd7db1a1f9b9218bfe96b9d49e0178385df342`.
One and two rows passed (155 and 169 µs chain, 604515 and 604521 µs
whole operation). The 32-row run observed CL=336 and LE=1 at 162, 329
and 611 µs. At completion (920 µs chain, 605248 µs whole operation)
the five counts were 336/320/1/0/320. This rules out a loss confined to
the final read. It does not distinguish an output problem from a counter
problem. Digital cleanup succeeded, STATUS confirmed Faulted and the
session stopped without a retry or 720-row command.

## Alternating buffer control (experiment only, reverted)

The passing asymmetric pair used two different source addresses.
For a separate logic-only experiment change only the uniform buffer
selection. Keep 0xaa in slot zero, 0x55 in unused slot one and an exact
copy of slot zero in slot two of the existing DMA arena. Odd descriptors
(zero-based) select slot two. Verify each address before handing the
list to DMA. No new allocation, descriptor length, waveform, clock,
timeout or count change. The detached benchmark still repeats slot zero.
Keep the same stage order and stop conditions. A pass here would not
qualify the single-address plan.

### 2026-12-18 result — changing consecutive addresses did not help

[Serial log](evidence/pr71/e8e5ace.log) for
`e8e5aced59f0e5bea84b6bff2f2f4d10a3d474b2`, host collection timestamps.
Same board, toolchain, lockfile and local release procedure, fresh Idle
boot for each stage. ELF SHA-256
`6831aae8dfde7afd693c92a4483cefa91ce3e43a4eecba88fdb97487b267edf8`.

| Rows | CL | SPH-low | LE | D0 high | D1 high | Chain µs | Whole operation µs |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 336 | 320 | 1 | 320 | 0 | 151 | 604542 |
| 2 | 672 | 640 | 2 | 320 | 320 | 169 | 604555 |
| 32 | 336 | 320 | 1 | 0 | 320 | 918 | 605281 |

The one- and two-row controls passed. At 157, 325 and 605 µs in the
32-row run, CL=336 and LE=1. The final count mismatch occurred before
the release check. Suppression, stop and digital power recovery passed.
STATUS confirmed Faulted. No retry, 720-row command, bias, OE, SPV or
refresh followed. No analog or panel-side measurements were made.

The first two descriptors in this control referenced different buffers.
Consecutive reuse of one address is therefore unnecessary to reproduce
the symptom. Return to the original single-address plan. The 32-row
gate remains closed. For further isolation, compare the same 0xaa
pattern on a two-descriptor chain with the passing asymmetric pair,
keeping both buffer locations fixed. The present trials confound the
pattern with the number of descriptors.


## Two-row payload control

For this isolation run, qualify one row and the normal asymmetric pair
on the same build. After each verified pass, use a fresh boot and confirm
Idle. End with `ARM UNIFORM 2 AA`. The control changes only the first
row from 0x55 to 0xaa, keeping the descriptor links, addresses within the
arena, timing words and stop checks fixed. Require the serial marker
`Pair control: 0xaa / 0xaa` and the separate five-count expectation above.
The total D0/D1 counts cannot detect swapped identical payloads. Retain
the asymmetric test and the descriptor address checks. Stop after the
control, even if it passes. It cannot qualify 32 or 720 rows.

### 2026-12-18 two-row comparison passed

[Serial log](evidence/pr71/a9fa15a.log) for
`a9fa15a8dea06a3ad268a54f971458916c6a7dc8`, host collection timestamps.
Same ESP32 v3.1 board, rustc 1.100.0-nightly (860c29730), espflash
4.7.0 and archived lockfile as the previous trials. The verified release
ELF SHA-256 was `ad360b5c957f9b15d3b68e87bacc6b33868b622153a15b9344933cf4717686b2`.
Each stage began with a fresh boot, successful initialization and Idle
STATUS. Each passed all count, handover and digital shutdown checks.

| Payloads | CL | SPH-low | LE | D0 high | D1 high | Chain µs | Whole operation µs |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 55 | 336 | 320 | 1 | 320 | 0 | 162 | 604537 |
| 55 then aa | 672 | 640 | 2 | 320 | 320 | 177 | 604555 |
| aa then aa | 672 | 640 | 2 | 0 | 640 | 176 | 604617 |

The identical payload alone did not reproduce the failure on two
consecutive buffers. The final STATUS was Faulted as required. No longer
chain, bias, OE, SPV or refresh was attempted in this session. The
32-row failure remains unresolved. The successful pairs used slots
0 then 1. Earlier failing lists started 0 then 0 or 0 then 2. Compare
two identical rows from slot 0 twice before attributing the difference
to chain length.

## Two-row address control

For the address comparison, run the one-row, asymmetric and identical
distinct-buffer controls above on the same firmware, checking digital
shutdown and restarting from verified Idle for each command. After all
three pass, on a fresh boot send `ARM UNIFORM 2 REPEAT` once. Require
`repeat_address=true`, both descriptors pointing at slot zero and the
same five totals as `ARM UNIFORM 2 AA`. The unused second slot now
carries 0x55 to detect unintended linear access. The data intended for
transmission are unchanged. End this session after the comparison.

### 2026-12-18 repeated address passed at two rows

[Serial log](evidence/pr71/46b92c6.log) for
`46b92c6988702267bcbeb70dcb8b30397dae3710`. Same board, toolchain,
lockfile and release procedure. Verified ELF SHA-256
`2a0a02d50200eb2a877441ce02af6732ef03519e2605e2e3a276815bd36f8fbe`.
Each command started on a fresh boot with successful initialization and
Idle STATUS. All four passed the count, GPIO0 release and digital
shutdown checks. Final STATUS confirmed Faulted.

| Command suffix | CL | SPH-low | LE | D0 high | D1 high | Chain µs | Whole operation µs |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 336 | 320 | 1 | 320 | 0 | 150 | 604487 |
| 2 | 672 | 640 | 2 | 320 | 320 | 167 | 604508 |
| 2 AA | 672 | 640 | 2 | 0 | 640 | 168 | 604490 |
| 2 REPEAT | 672 | 640 | 2 | 0 | 640 | 170 | 604542 |

Reusing the same address for two descriptors did not reproduce the
one-row plateau. The repeated pair matches the failing 32-row plan's
payload, slot-zero reuse and unused slot-one trap. The second descriptor
ends the pair but links onward in the longer chain. A useful next test
is a short intermediate chain with the same pattern and repeated slot,
keeping the count checks and finite EOF requirement. This build did not
exercise 32 or 720 rows. No bias, OE, SPV, refresh, analog or optical
measurement was requested.

## 2026-12-18 root cause and resolution

### Diagnostic build (`TX_STOP_EN=1`)

The blocker was isolated on the attached ESP32 v3.1 board with a
diagnostic build of HEAD `d4a2fe6` plus CPU pad sampling, read-only I2S
status snapshots and timing stamps. Same release build command, offline
lockfile `dfc1ea574a14384e0f3f0f3e222c94f8dc1e5e4c0d1851850429794eae7ada63`
and ESP32 v3.1 board; ELF SHA-256
`f5bfe86e5d7f1d8eca7941acb1f2920a2ceaec6aa09aadde3b09886efad268cf`.
Fresh Idle boot for each command:

- [3-row log](evidence/pr71/f5bfe86-3.log): `ARM UNIFORM 3` failed
  `Counts`, `chain_us=268`, expected `1008/960/3/0/960`, actual
  `336/320/1/0/320`. The end snapshot placed `out_eof_des` at the final
  (index 2) EOF descriptor with `state=1` (TX_IDLE) and
  `int_raw=0x1182a` (out_done, out_eof, out_total_eof, tx_rempty set).
- [32-row log](evidence/pr71/f5bfe86-32.log): `ARM UNIFORM 32` failed
  `Counts`, `chain_us=902`, `complete_us=834`, actual
  `336/320/1/0/320` versus `10752/10240/32/0/10240`. All 145 CPU pad
  tally samples stayed at SPH high and the other four monitored lanes low
  (`saw_high=2`, `saw_low=29`, `transitions=0`) across the ~834 µs chain,
  while in-flight count samples stayed at one row and `out_eof_des`
  reached the final (index 31) EOF descriptor. The DMA consumed the full
  chain duration, but the five monitored output lanes never changed after
  row 0. The heavy diagnostic poll stamps inflated CPU elapsed in this
  build; they are not physical timing measurements.

### Control build (`TX_STOP_EN=0`)

A control changed only CONF1 from `0x189` to `0x89` (clear `TX_STOP_EN`,
the auto-stop bit described by the ESP32 TRM v5.9 register 22.28 as
stopping BCK/WS transmission when TX FIFO is empty), keeping the heavy
diagnostics. ELF SHA-256
`a89372b9acef9be06459e76152cc9c4b37e78e13b0b927c6a38681e7a55d2d09`.
Fresh-boot runs `1`, `2`, `2 AA`, `2 REPEAT`, `3`, `4`, `8`, `16`, `32`
and `720` all returned Ok with exact expected counts
([1](evidence/pr71/a89372b-1.log),
[2](evidence/pr71/a89372b-2.log),
[2 AA](evidence/pr71/a89372b-2-aa.log),
[2 REPEAT](evidence/pr71/a89372b-2-repeat.log),
[3](evidence/pr71/a89372b-3.log),
[4](evidence/pr71/a89372b-4.log),
[8](evidence/pr71/a89372b-8.log),
[16](evidence/pr71/a89372b-16.log),
[32](evidence/pr71/a89372b-32.log),
[720](evidence/pr71/a89372b-720.log)). The 3-row run recorded
`chain_us=268` and an active lane sample `0x11` (CL and D1 high); the
32-row run recorded `chain_us=903`, 145 pad samples, 89 transitions,
`saw_high=23`, `saw_low=31`, and progressive counts `1357 → … → 10752`;
the 720-row run recorded `chain_us=17470` and modulo totals
`45312/33792/720/0/33792`. No descriptors, payloads, clocks, row timing,
drain checks or stop checks changed between the diagnostic build and
control.

### Final candidate and staged results

The final candidate removes the heavy timing reads from the poll loop:
it keeps a cheap per-poll CPU pad tally, deadline-check samples of all
five counts plus a lane sample (up to 16), timing stamps and an
end-of-chain read-only I2S snapshot, stored on the caller-owned
`PadCounters`. It adds host-testable `EXPLICIT_CONF1 = 0x89` and a test
requiring `TX_STOP_EN` clear with the documented bits set. The native
8-bit profile and transport are unchanged.

Environment: attached ESP32 v3.1, 40 MHz crystal, 4 MB flash, `/dev/ttyUSB0`,
espflash 4.7.0; rustc `+esp` 1.100.0-nightly (860c29730 2026-11-16)
commit `860c29730837cf4d09ed05567438603730388d2a`; cargo
1.100.0-nightly (3acc79c0c 2026-11-05); esp-hal revision `7d89def`;
stable host rustc 1.100.1; Cargo.lock SHA-256
`dfc1ea574a14384e0f3f0f3e222c94f8dc1e5e4c0d1851850429794eae7ada63`;
source HEAD `d4a2fe6` plus source-diff SHA-256
`b4e464dac3df244f27e5884a258c77f93874fb92b64139a8632be2e4d87e3c00`
(`git diff -- src examples`). Built with the release command above;
verified ELF SHA-256
`af6d141c070a4bfe204f40347f76082866e36f986f6284650b0752708f99e1e5`.

Each command ran on a fresh boot with `Initialize: Ok(()); state=Idle`;
every attempt reported `state=Faulted`. An Ok report includes the
unchanged-count handover check after cleanup and verified digital
shutdown.

| Command | Rows | CL | SPH-low | LE | D0 high | D1 high | chain µs | complete µs | operation µs | Log |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| `ARM UNIFORM 1` | 1 | 336 | 320 | 1 | 320 | 0 | 225 | 152 | 604671 | [af6d141-1](evidence/pr71/af6d141-1.log) |
| `ARM UNIFORM 1` repeat | 1 | 336 | 320 | 1 | 320 | 0 | 225 | 152 | 604670 | [af6d141-1-repeat](evidence/pr71/af6d141-1-repeat.log) |
| `ARM UNIFORM 2` | 2 | 672 | 640 | 2 | 320 | 320 | 224 | 151 | 604670 | [af6d141-2](evidence/pr71/af6d141-2.log) |
| `ARM UNIFORM 2 AA` | 2 | 672 | 640 | 2 | 0 | 640 | 225 | 152 | 604663 | [af6d141-2-aa](evidence/pr71/af6d141-2-aa.log) |
| `ARM UNIFORM 2 REPEAT` | 2 | 672 | 640 | 2 | 0 | 640 | 226 | 153 | 604711 | [af6d141-2-repeat](evidence/pr71/af6d141-2-repeat.log) |
| `ARM UNIFORM 3` | 3 | 1008 | 960 | 3 | 0 | 960 | 225 | 153 | 604687 | [af6d141-3](evidence/pr71/af6d141-3.log) |
| `ARM UNIFORM 4` | 4 | 1344 | 1280 | 4 | 0 | 1280 | 248 | 176 | 604710 | [af6d141-4](evidence/pr71/af6d141-4.log) |
| `ARM UNIFORM 8` | 8 | 2688 | 2560 | 8 | 0 | 2560 | 345 | 272 | 604807 | [af6d141-8](evidence/pr71/af6d141-8.log) |
| `ARM UNIFORM 16` | 16 | 5376 | 5120 | 16 | 0 | 5120 | 537 | 464 | 604994 | [af6d141-16](evidence/pr71/af6d141-16.log) |
| `ARM UNIFORM 32` | 32 | 10752 | 10240 | 32 | 0 | 10240 | 925 | 852 | 605381 | [af6d141-32](evidence/pr71/af6d141-32.log) |
| `ARM UNIFORM 32` repeat | 32 | 10752 | 10240 | 32 | 0 | 10240 | 924 | 851 | 605377 | [af6d141-32-repeat](evidence/pr71/af6d141-32-repeat.log) |
| `ARM UNIFORM 720` | 720 | 45312 | 33792 | 720 | 0 | 33792 | 17478 | 17406 | 622398 | [af6d141-720](evidence/pr71/af6d141-720.log) |

720-row counts are modulo 65536 as above. The 4–720-row CPU pad tallies
observed `saw_high=0x17` (CL, SPH, LE, D1; D0 consistently low for 0xaa),
`saw_low=0x1f`, and increasing transitions (14 for 4 rows, 69 for 8,
148 for 16, 362 and 361 for the two 32-row runs, 9664 for 720). The
3-row run had four CPU samples and two transitions (`saw_high=0x17`,
`saw_low=0x1d`; SPH-low was not caught by those four CPU samples even
though PCNT measured all 960 SPH-low clocks). One- and two-row chains
complete before the first 256-poll check except the completion sample, so
their single pad-tally sample is not evidence of output activity; their
counts match. The 32-row samples rose progressively (for example
3496 CL at 279 µs, 6244 at 491 µs, 10752 at 817 µs), and the 720-row
first 16 samples rose to 37474 CL at 2728 µs before wrap. End snapshots
reported `state=1` (TX_IDLE), `int_raw=0x1182a`, and `out_eof_des` at the
final descriptor; these registers are read-only diagnostics, not proof
of physical edges. `chain_us` includes diagnostic polling/sampling
overhead and is longer than earlier un-instrumented values (compare
889 µs for 32 rows in 5e69421); do not use it as a row-cadence
measurement.

Limits remain unchanged: counts and CPU sampling do not establish row
order, all lane values, clock timing, handover edges, panel-side
setup/hold, rail voltage or optical exposure. No scope or logic analyzer
was available. The XSTL/SPH 320-versus-240-cycle discrepancy and the
finite 24 µs cadence interpretation remain unresolved; the trailing
SPH-only guard words after the last LE carry no CL edges, so PCNT counts
cannot prove their physical emission. With `TX_STOP_EN` clear the
explicit transmitter is no longer auto-stopped on FIFO empty; successful
finish still requires total EOF and TX idle before requesting link stop,
clearing TX_START, and checking idle/TX_START readback. Bias, OE, GMODE,
SPV, PWRUP and VCOM remained inactive; no refresh was requested. Powered
refresh and the physical 720-row question remain outside this test and
require separate authorization as documented.

## 2026-12-18 profile rationale, build reproduction and termination audit

### Why `TX_STOP_EN` was originally set

- The native 8-bit profile in `src/scan_profile.rs` writes CONF1 `0x108`
  (TX_PCM_BYPASS | TX_STOP_EN). `docs/i2s-transport.md` records the
  2026-12-16 free-running experiments where variants without auto-stop
  overshot 336 CL counts (for example G2X0 743 rows at 336 and 2137 at
  345 per boot); the decision was to retain automatic TX stop and strict
  336/320/1 acceptance. The native checked single-row transfer waits for
  total EOF and TX_IDLE while TX_START is still set before requesting
  stop (`src/transport/registers.rs::transfer`); that the native wait
  depends on auto-stop to reach TX_IDLE at FIFO empty is an inference
  from the code and TRM behavior, not a separately proven hardware
  mechanism. The native profile is intentionally unchanged.
- The explicit 16-bit profile was introduced in commit `7b1f020` by
  copying PR #69's measured detached register set
  (`src/transport/registers/timing_dma.rs` at `44cc8b0` wrote
  `tx_stop_en`, `rx_pcm_bypass` and `tx_pcm_bypass`; the pinned HAL's
  parallel 16-bit setup also sets `tx_stop_en`). The PAC reset value of
  CONF1 is `0x89`; `0x189` is `0x89` plus `TX_STOP_EN` (bit 8). The
  PR #70 detached benchmarks never routed pads or counted pad edges:
  they measured CPU/DMA consumption and elapsed time, not verified
  waveform throughput. Earlier PR #70 timings at `0x189` must not be
  presented as verified output throughput.
- TRM v5.9 register 22.28 describes `TX_STOP_EN` as: "Set this bit and
  the transmitter will stop transmitting BCK signal and WS signal when
  tx FIFO is empty." In this explicit LCD parallel profile the word
  stream drives the parallel side continuously across a finite
  multi-descriptor chain. The same-build A/B control (same descriptors,
  payloads, clock, timing and stop checks; CONF1 `0x189` → `0x89`)
  showed the output freeze with the bit set and exact counts with it
  clear. The exact internal gating mechanism during the freeze was not
  established by register readback; the empirical output/count result
  is what was proven on this board. Do not generalize this profile
  change to other boards, clock modes or waveform schedules without
  validation.
- The invariant is host-tested: `EXPLICIT_CONF1 = 0x89` sets
  TX_PCM_CONF bit 0, TX_PCM_BYPASS bit 3 and RX_PCM_BYPASS bit 7 and
  leaves `TX_STOP_EN` bit 8 clear; `configure()` writes and verifies
  that exact readback. The native 8-bit profile is untouched.

### Build reproduction and detached `0x89` benchmarks

- A clean rebuild of the committed source `3f91d3b` (`cargo +esp clean -p
  inkplate5v2 --release --target xtensa-esp32-none-elf`, then the staged
  release command and archived Cargo.lock) reproduced ELF SHA-256
  `af6d141c070a4bfe204f40347f76082866e36f986f6284650b0752708f99e1e5`
  exactly.
- The detached `demo --features explicit-frame-demo` build at the same
  source/compiler/lockfile produced ELF SHA-256
  `f216b5e9e20ef0e739aaa054387ea18cb5019f5a19b01837a361b2e884f6878f`.
  Both commands ran on the same ESP32 v3.1 board (Evenodd, 4 MiB PSRAM
  detected, F80mS40m, APP started; not the APP-off Normal baseline).
  `BENCH EXPLICIT FRAME` returned Ok with frame trials (rows, prepare_us,
  elapsed_us): `(2, 196, 124)`, `(32, 130, 783)`, `(720, 457, 17347)`;
  encoder trials two-stage 629510–630363 µs, fused direct
  496794–496808 µs, fused cached 499907–499919 µs; reference validation
  3236242 µs; register readbacks `clkm_conf=1081602`,
  `sample_rate_conf=4259905`, `fifo_conf=1652768`; `stream=None`.
  [Log](evidence/pr71/f216b5e-explicit-frame.log).
- A fresh boot ran `BENCH STREAM SINGLE` with the same build and ELF:
  all 15 single-core stream cases returned and validated, terminal
  Faulted. Representative elapsed µs for 8/16/32-row blocks: Prefilled
  18087/17980/18932, SingleCpu 57546/57385/57203, SingleOverlap
  62014/60921/60120, PsramCopy 75071/72197/71639, SramWrite
  17289/16483/15990; `copy_prepare_us=203140`, `dual_requested=false`.
  [Log](evidence/pr71/f216b5e-stream-single.log).
- These remain detached timing-only benchmarks with pads disconnected;
  they do not establish routed output, physical timing or optical
  behavior. They update the earlier `0x189` detached observations with
  the corrected `0x89` profile; compare them only on matched boundaries.

### FIFO drain, final descriptor and termination audit

- **Fresh EOF and stop**: `start_chain` clears only observed pending
  interrupt bits, rejects stale `out_total_eof`/`out_dscr_err`, resets
  TX FIFO/DMA/TX after `verify_stopped`, checks the prepared descriptor
  list (contiguous next links, buffer, size, length, owner, last-only
  EOF) without following pointers, requires zero pre-start PCNT counts,
  sets `dma_pending` with a fence before `OUTLINK_START`, waits bounded
  FIFO readiness, then guards and sets `TX_START`.
  `finish_chain_observed` waits with the existing 50 ms/1M-poll/monotonic
  deadline for `out_total_eof && tx_idle && !out_dscr_err`; it does not
  treat DMA EOF alone as completion. After success it requests link
  stop, clears `TX_START`, waits bounded for `!tx_start && tx_idle` with
  no descriptor error, fences and clears `dma_pending`. On failure the
  same stop path is attempted and the primary and stop results are
  retained.
- **Final EOF descriptor**: the uniform chain now reads
  `I2S_OUT_EOF_DES_ADDR` after the checked stop and rejects
  `EofDescriptor { expected, observed }` unless it equals
  `descriptor_base + (rows - 1) * 12`. The earlier `3f91d3b` logs already
  showed matching final descriptor addresses; this check is added to
  the current candidate before further hardware qualification.
- **TX_IDLE semantics with auto-stop clear**: TRM defines `TX_IDLE` as
  a live transmitter status (1 idle, 0 busy), not a terminal event; the
  pinned HAL notes it can remain high briefly after `TX_START`, and
  `start_chain` keeps a nominal 1 µs guard before completion polling.
  With `TX_STOP_EN` clear the transmitter continues BCK/WS when FIFO is
  empty. On 2026-12-18 the routed in-flight probe showed `state=1` and
  `int_raw=0x82a` (total EOF clear) in every sampled position of active
  1/2/32/720-row chains while PCNT counts and descriptors advanced;
  `int_raw` became `0x1182a` only at completion. TX_IDLE is therefore not
  an early-end or stall predicate in this profile. Completion still
  requires fresh total EOF, `state=1`, no descriptor error, checked stop,
  `TX_START` clear readback and the expected final EOF descriptor.
  Out-of-window linked-list completion is still rejected; progress
  tracks `OUTLINK_DSCR` changes and treats a 500 µs unchanged pointer
  while total EOF is clear as a stall (docs/i2s-transport.md). PCNT
  cannot detect the final clockless guard duration (the last 32 SPH-only
  guard words contain no CL or LE edges), so scope validation remains
  required. Do not infer final guard emission from PCNT totals or DMA
  EOF alone.
- **Ownership and reuse**: the singleton `CLAIMED` guard is terminal per
  boot. The one-shot path claims static DMA storage once. The session
  path claims once at session start and stores the references in the
  scan owner; each chain reinitializes and CPU-checks descriptors and
  re-encodes the row buffers after `verify_stopped`/`reset_stopped`.
  Storage is reusable for a subsequent chain only after fresh EOF,
  checked stop, final EOF descriptor check and controller verification
  of counts/inactive controls for the previous chain. Any error marks
  storage non-reusable, latches Faulted and runs cleanup; no `Drop`
  release, automatic retry or rearm exists. A timeout retains ownership.
- **Underrun with `TX_STOP_EN` clear**: TRM says the transmitter
  continues transmitting BCK/WS when the FIFO is empty. An underrun that
  replaced words in active/padding pairs or LE would change the
  CL/SPH-low/D0/D1/LE totals; exact and residue totals matched expected
  on the final 1–720-row runs (and in-flight samples accumulated), so no
  underrun affecting clocked words was observed in those runs. It cannot
  exclude underrun confined to the clockless final guard words or exact
  row-boundary gaps/setup/hold; no deliberate underrun or fault-injection
  test was performed. Physical scope and panel qualification remain
  separate gates.
- **Driven handover and cleanup**: after a successful chain,
  `quiesce_uniform` stops DMA/TX, requires CL low while driven, preloads
  the latch low and switches DATA19 to GPIO while still driven, detaches
  the other lanes with output disable before route disconnect and latch
  low, waits 2 µs, confirms CL still driven low, pauses PCNT with CL
  last, disables CL output, waits 2 µs, and requires released high with
  unchanged CL counts (`ClockRelease`). The controller reads final
  counts after cleanup and rejects any change (`Handover`); a route is
  never changed while driven high. LE is detached low and its PCNT total
  is part of the unchanged-count check. Digital release checks cannot
  prove absence of high-impedance glitches or analog behavior.

## Bounded multi-frame session test

The qualification firmware provides three bounded session commands inside
the same opt-in `explicit-uniform-logic` firmware. They were run on the
attached board under explicit operator authorization on 2026-12-18 with
instrument-free logic-only evidence; no powered refresh, scope, analog or
optical qualification is claimed.

### Session design

- One armed session on a single core runs a fixed number of 720-row
  uniform chains (2, 8 or 49) with the checked logic supply/clock gate
  only; bias, OE, GMODE, SPV, PWRUP and VCOM stay inactive throughout.
- `ARM SESSION 2`: two chains, patterns `0xaa, 0x55`.
- `ARM SESSION 8`: eight chains, patterns `0xaa, 0x55, 0x00, 0xff`
  repeated twice.
- `ARM SESSION 49`: 48 cleaning frames in the documented refresh-plan
  order followed by the `0xff` parking frame (49 uniform chains; image
  phases are not part of this uniform-only test).
- Each chain uses 720 descriptors all pointing to slot zero; slot one
  holds a pointer trap pattern (`pattern ^ 0xc0`) chosen to flip both
  observed data bits so a wrong-slot descriptor changes D0/D1 totals.
  Descriptors are reset and independently CPU-checked before every
  chain; buffer ownership and the singleton `CLAIMED` guard stay
  terminal.
- Per frame the controller requires: fresh total EOF, expected final
  EOF descriptor, `TX_IDLE`, checked link stop/TX_START clear, residue
  and exact PCNT counts matching the frame pattern, descriptor ownership
  and reset, and a fresh `verify_refresh_logic` check of inactive
  controls after the frame. Any mismatch, timeout, exact-accumulator
  ambiguity, control failure, unexpected between-frame edge or unknown
  state stops immediately, preserves the primary and cleanup results,
  and never retries.
- PCNT counters stay running across frames. Before clearing for the next
  frame the controller reads all five counters and requires the totals
  still match the previous frame (detects dead-time CL/LE/data edges),
  then clears the counters; the next chain's pre-start check requires
  all zeros after reset/preparation. At session end the normal
  driven-low GPIO0 handover, detach, CL pause/release check and final
  unchanged-count check run, followed by verified digital shutdown;
  every outcome leaves the controller Faulted.
- `UniformExactCounts` accumulates non-wrapping 64-bit totals from
  bounded snapshots (`MAX_EXACT_GAP_US=1000`; plausible-edge sanity
  bound). A gap over 1 ms, reversed timestamp, zero-gap change or
  implausible delta makes exact totals unavailable and fails closed
  rather than trusting a wrapping residue. This relies on the fixed
  16 MHz CL profile and bounded polling; it is not an independent
  physical edge counter.
- The session report prints `frames`, aggregate `exact` totals,
  `chains_us` sum/min/max, `prepare_us` sum, `stop_us` sum, `setup_us`,
  `verify_us`, `shutdown_us` (setup/verify/shutdown are
  millisecond-resolution buckets converted to µs), `max_gap_us`,
  `exact_updates` and aggregate CPU pad tally. `Chain progress` for the
  final frame still prints per-frame diagnostics.

Expected session totals (exact, non-wrapping):

| Command | Frames | CL | SPH-low | LE | D0 high | D1 high |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `ARM SESSION 2` | 2 | 483840 | 460800 | 1440 | 230400 | 230400 |
| `ARM SESSION 8` | 8 | 1935360 | 1843200 | 5760 | 921600 | 921600 |
| `ARM SESSION 49` | 49 | 11854080 | 11289600 | 35280 | 5299200 | 5529600 |

### 2026-12-18 instrument-free session result

Operator-authorized fresh-boot runs on the same ESP32 v3.1 board,
40 MHz crystal, 4 MB flash; `/dev/ttyUSB0`, espflash 4.7.0; rustc `+esp`
1.100.0-nightly (860c29730 2026-11-16), esp-hal `7d89def`, Cargo.lock
SHA-256 `dfc1ea574a14384e0f3f0f3e222c94f8dc1e5e4c0d1851850429794eae7ada63`.
Source commit `b0389d2`; verified ELF SHA-256
`aac55a88ed76599dfe69f661c4e6ed257dc9338b01c17e41513d31f9ac7630cb`.
Each command ran once per fresh boot with `Initialize: Ok(()); state=Idle`
and was repeated on an independent fresh boot. Every session returned
Ok with `state=Faulted`; Ok includes per-frame fresh EOF, final EOF
descriptor check, checked stop, residue and exact count checks, inactive
control verification after each frame, final unchanged-count handover and
verified digital shutdown. Bias, OE, GMODE, SPV, PWRUP and VCOM stayed
inactive; no refresh was requested.

| Command | Pass | Frames | exact CL / SPH-low / LE / D0 / D1 | chain µs | chain min/max µs | prepare µs | stop µs | setup µs | verify µs | shutdown µs | max gap µs | exact updates | pad transitions / samples | operation µs | Log |
| --- | ---: | ---: | --- | ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- | ---: | --- |
| `ARM SESSION 2` | 1 | 2 | 483840 / 460800 / 1440 / 230400 / 230400 | 34823 | 17348 / 17475 | 1496 | 72 | 28000 | 6000 | 573000 | 280 | 213 | 6672 / 53753 | 643531 | [log](evidence/pr71/aac55a8-session2.log) |
| `ARM SESSION 2` | 2 | 2 | 483840 / 460800 / 1440 / 230400 / 230400 | 34823 | 17348 / 17475 | 1496 | 72 | 28000 | 6000 | 573000 | 280 | 213 | 6668 / 53753 | 643531 | [log](evidence/pr71/aac55a8-session2-repeat.log) |
| `ARM SESSION 8` | 1 | 8 | 1935360 / 1843200 / 5760 / 921600 / 921600 | 138917 | 17348 / 17476 | 5234 | 97 | 28000 | 23000 | 573000 | 281 | 855 | 26087 / 215765 | 768721 | [log](evidence/pr71/aac55a8-session8.log) |
| `ARM SESSION 8` | 2 | 8 | 1935360 / 1843200 / 5760 / 921600 / 921600 | 138918 | 17348 / 17476 | 5235 | 97 | 28000 | 23000 | 573000 | 281 | 855 | 27089 / 215765 | 768722 | [log](evidence/pr71/aac55a8-session8-repeat.log) |
| `ARM SESSION 49` | 1 | 49 | 11854080 / 11289600 / 35280 / 5299200 / 5529600 | 850208 | 17348 / 17474 | 30879 | 261 | 28000 | 141000 | 573000 | 279 | 5242 | 167458 / 1322855 | 1624271 | [log](evidence/pr71/aac55a8-session49.log) |
| `ARM SESSION 49` | 2 | 49 | 11854080 / 11289600 / 35280 / 5299200 / 5529600 | 850205 | 17348 / 17474 | 30872 | 260 | 28000 | 141000 | 573000 | 279 | 5242 | 160263 / 1322857 | 1624263 | [log](evidence/pr71/aac55a8-session49-repeat.log) |

All exact totals matched the expected table and the two independent
passes of each stage match. Snapshot gaps stayed well below the 1000 µs
proof bound (max 281 µs), so the exact accumulator stayed valid. Pad
tallies show all five lanes observed both high and low (`saw_high=31`,
`saw_low=31`) with many transitions; CPU pad sampling remains a coarse
sample, not an edge counter. `chains_us`/`prepare_us`/`stop_us` are
CPU-observed buckets including polling/sampling overhead; `setup_us`,
`verify_us` and `shutdown_us` come from the millisecond-resolution
monotonic clock converted to µs. The device was left Faulted after the
last repeat. No scope, logic analyzer, analog rails, panel-side clocks
or optical result were collected; the XSTL 320-versus-240-cycle
discrepancy, clockless guard-tail emission and powered stages remain
open.

### Operator procedure (re-run under fresh authorization)

Record board revision, jumpers, known-good full-flash backup and ROM
recovery, obtain explicit operator approval for this session procedure,
exact revision/ELF and stages before flashing or routing; no unattended
commands, retries or power. Use the same review/build/archive steps
above (`git rev-parse HEAD`, `git status --short`, `rustc +esp -Vv`,
release build, `sha256sum Cargo.lock "$ELF"`; archive lockfile and ELF),
flash with espflash, and confirm `Initialize: Ok(()); state=Idle` and
`STATUS` Idle on every fresh boot. Then run one command per fresh boot
in order:

1. `ARM SESSION 2`. Require an Ok session report with `frames: 2`,
   exact totals above, finite per-frame checks, `state=Faulted`, and a
   `Chain progress` line; verified digital cleanup is required.
2. `ARM SESSION 8` on a fresh boot. Require `frames: 8` and exact totals
   above, plus `stop_us`/`setup_us`/`verify_us`/`shutdown_us` present
   and `max_gap_us <= 1000`.
3. `ARM SESSION 49` on a fresh boot. Require `frames: 49` and exact
   totals above; the 49th pattern is parking `0xff`. For repeatability,
   compare independent approved fresh-boot passes of the same stage and
   ELF.

Stop on any error, mismatch, exact-status Missing/Mismatch, timeout,
unexpected reset, unexpected control activity or timing uncertainty.
Preserve the complete primary and cleanup report; do not reset to retry
or advance; `RECOVER` is supervised containment only. Keep native
fallback, no powered refresh, no scope/analog/optical claims. The
session report and this procedure remain logic-only functional evidence.

## 2026-12-18 routed TX-state correlation

Operator-authorized staged routed logic-only tests of `417be7c`
(ELF `331720c8f6c35152217723ba4797f255e2a73c618dc06cc1e5b8be66c264e968`,
archived lockfile) ran `ARM UNIFORM 1`, `2`, `32` and `720` on fresh
reset boots after `Initialize: Ok(()); state=Idle` and both PSRAM probes.
All returned Ok with `state=Faulted` and verified digital cleanup; bias,
OE, GMODE, SPV and refresh remained inactive. Logs and the complete
sample analysis are in
[evidence](evidence/explicit-cycle/README.md#routed-tx-state-correlation-passed).

| Rows | Exact CL / gated / LE / D0 / D1 | chain µs | complete µs | In-flight observations |
| ---: | --- | ---: | ---: | --- |
| 1 | 336 / 320 / 1 / 320 / 0 | 293 | 225 | completion only: `state=1 raw=0x1182a` |
| 2 | 672 / 640 / 2 / 320 / 320 | 292 | 225 | completion only: `state=1 raw=0x1182a` |
| 32 | 10752 / 10240 / 32 / 0 / 10240 | 936 | 867 | 294–725 µs samples `state=1 raw=0x82a`, counts and descriptor advancing; 820 µs final `raw=0x1182a` |
| 720 | 241920 / 230400 / 720 / 0 / 230400 | 17492 | 17424 | 16 samples 293–2940 µs all `state=1 raw=0x82a`; CL 3488→40360, gated 3331→38443, LE 10→120, D1 3341→38452; final raw `0x1182a` |

`raw=0x82a` has OUT_DONE and TX_REMPTY set with OUT_EOF, OUT_TOTAL_EOF
and OUT_DSCR_ERR clear; `0x1182a` adds OUT_EOF and OUT_TOTAL_EOF.
`OUTLINK_DSCR` advanced about seven descriptors per ~170 µs sample.
Thus TX_IDLE and OUT_DONE are live/early indicators, not completion or
stall evidence, with `TX_STOP_EN` clear. The detached 58-frame cycle
subsequently passed using the progress-based contract; see
`evidence/explicit-cycle/README.md` for that separate detached result,
the handoff fixes and the measured stack high-water (6444 / 47344 B).
No routed retest followed these code changes; physical/timing gates
remain open.




## 2026-12-19 optical PoC routed logic check

The powered explicit optical implementation (source `4a75318`, ELF
`b2caa394…`) adds `ARM EXPLICIT LOGIC NORMAL` / `INVERT` to the
`explicit-optical-demo` demo build. Each is one-shot and enables only the
3.3 V logic supply and clock gate with all twelve explicit lanes routed and
bias/OE/GMODE/SPV inactive. It samples pad levels, exercises the pre-roll
idle word, checked CKV GPIO/I2S handover around the vertical CKV sequence
(SPV steps skipped), runs one complete 30-block LUT4 paced image frame
from the normal or inverted native chart, then resets/pre-rolls again
before verified cleanup. Both commands returned `Ok` with pad masks
`idle=0x02`, `begin=0x02`, `vertical=0x0a`, `handover=0x0a`, `rows=0x02`,
`second_begin=0x02`, 30 blocks, max refill 1809 us, min margin 19 us, max
late 1 us, max handoff 160 us, and state Faulted (677,913/677,915 us whole
operation including logic cleanup). Normal and inverted `DETACHED CYCLE`
also passed 58 frames / 319 blocks (see
[optical evidence](evidence/explicit-optical-poc/README.md)). No powered
or optical test followed.

