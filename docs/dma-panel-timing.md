# Experiment: DMA-clocked panel timing

The detached benchmark passed on one board. The revised native 16-bit
logic probe passed one row on that board on 2026-12-17: the earlier 337th
count is attributed to GPIO0's external pull-up when the pad tri-stated
at BCK disconnect. The revised ordering keeps GPIO0 driven low through
the selector handover and pauses PCNT before release. That pass does not
authorize bias, OE, optical testing or refresh. See the
[bring-up record](#native-logic-bring-up) for the current gate.
The production refresh path remains unchanged. The goal is to remove CPU
scheduling from SPH, LE and CKV edges and eventually amortize DMA setup
over a finite frame, not to increase the panel's drive voltage or shorten
grayscale exposure without evidence.

## Requirements and references

- [ED052TC4 technical specification](https://www.laskakit.cz/user/related_files/ed052tc4_final_ver_2.pdf),
  revision 2.0 (2017-11-30), sections 6-4/6-5, printed pp. 9–11:
  source period >=16.67 ns (50 ns typical); D0–D7 setup/hold >=8 ns;
  XSTL setup 0.5–0.8 source periods, hold >=0.5 periods and <=240
  periods minus setup; XLE begins >=3.5 periods after last data,
  high >=300 ns at specified VDD, next data >=200 ns after XLE falls;
  CKV <=200 kHz, high/low >=0.5 us, SPV setup/hold >=100 ns;
  source output settling <=20 us at the specified capacitive load;
  frame rate <=85 Hz. Electrical/optical guarantees are conditioned
  on E Ink controller and waveform. Consult the original diagrams
  and section 7 for power sequencing; no spec images reproduced.
- The XSTL maximum and diagram showing release near last data are
  ambiguous for the board's observed 320 source bytes per row.
  OUT1–OUT1448 in the latch diagram also looks generic. Establish
  actual panel-side signal mapping and polarity from schematic and
  capture. Do not claim 320-clock low interval is datasheet-compliant
  or blindly shorten it to 240 clocks. The initial prototype models
  the known board regression, not a resolved datasheet contract.
- [Board resource map](board-resources.md) and [existing timing](panel-timing.md):
  GPIO0 CL (strap/clock gate), GPIO2 LE, GPIO32 CKV, GPIO33 SPH,
  eight existing data pads. SPV, OE and power remain under the one
  I2C/expander owner. No extra MCU pin, timer, or bus is required for
  the proposed parallel lanes.
- [Classic ESP32 TRM](https://www.espressif.com/en/products/socs/esp32/documentation),
  I2S LCD mode, DMA descriptors and GPIO matrix chapters; use
  classic ESP32 semantics, not S3 LCD_CAM or GDMA. In particular
  do not infer DMA ownership from TX_IDLE or OUT_LINK bit 31.
- [Pinned esp-hal parallel I2S](https://github.com/esp-rs/esp-hal/blob/7d89defe15b838fd0171f168c84c5d684748b65a/esp-hal/src/i2s/parallel.rs):
  TxSixteenBits, I2S1 data signal offset 8 for 16-bit mode, pair-swapped
  16-bit words. HAL calculate_clock uses MCLK=2*requested rate and
  BCK divider 1 for 16-bit (2 for 8-bit). Do not assume a requested
  16 MHz means 16 million samples/s. Read back the selected profile
  and measure output before choosing timing constants; no changes
  to HAL-owned shared clocks.
- [ESPHome epaper_parallel](https://github.com/esphome/esphome/blob/3f904284f9b763888eeded28d62803c8e4b1b118/esphome/components/epaper_parallel/epaper_parallel.cpp)
  ([documentation](https://esphome.io/components/display/epaper_parallel/)):
  S3 RGB/LCD 16-bit scan with CKV/STV data bits and peripheral
  horizontal timing for source signals. Architecture reference,
  not a classic ESP32 register recipe.
- [ESP32 HUB75 DMA](https://github.com/mrcodetastic/ESP32-HUB75-MatrixPanel-DMA/tree/b0249c8764edee5e6bfe61761ca16f886bd8364a/src/platforms/esp32)
  ([control word definitions](https://github.com/mrcodetastic/ESP32-HUB75-MatrixPanel-DMA/blob/b0249c8764edee5e6bfe61761ca16f886bd8364a/src/ESP32-HUB75-MatrixPanel-I2S-DMA.h)):
  MIT, classic I2S parallel DMA data/control lanes and descriptor
  sequences. LED protocol and continuous refresh are not panel
  timing or ownership evidence for e-paper.
- [EPDiy classic output](https://github.com/vroland/epdiy/tree/42c16127dc5d4bca15e830624f22666ad914575f/src/output_i2s)
  and [LCD output](https://github.com/vroland/epdiy/tree/42c16127dc5d4bca15e830624f22666ad914575f/src/output_lcd):
  I2S/RMT and LCD/RMT synchronization alternatives (LGPL-3.0).
  No code or tables imported.
- [FastEPD](https://github.com/bitbank2/FastEPD/blob/4eb83bb90c9a8a04c6fd2b73f64cfe76aba1547f/src/FastEPD.inl):
  Apache-2.0, Inkplate5V2 configuration at ~13.33 MHz, GPIO row
  control and DMA-completion callback; reference for asynchronous
  row preparation, not a full hardware-timed control stream.
- [Soldered MicroPython](https://github.com/SolderedElectronics/Inkplate-micropython/blob/7496fca35f6ccce1acccb6efdf4bce5a15e42df9/firmware/usermods/inkplate/display/epd_i2s.c):
  MIT distribution, existing 8-bit row transport and double buffering.
  [EPDPi #5](https://github.com/marre/epdpi/pull/5) and
  [BSP #63](https://github.com/marre/inkplate5v2-rs/pull/63) are
  comparative hardware observations only. Automatic-stop #64
  measured ~39.57 us sampled uniform row; tested free-running #63
  produced 336/345 clocks even at the best stop ordering. Neither
  establishes a datasheet timing envelope.

No external source is imported in this experiment. Original Apache-2.0
encoder uses the existing BSP pixel ordering, the datasheet as a
requirements reference, and the pinned HAL public interface. Any later
compatible import must record exact source, license and notices first.
No clean-room claim.

## Architecture

Separate image-phase encoding from a fixed row timing representation
and from the owned target peripheral. Logical drive bytes retain the
existing right-to-left pixel order and two-bit lane reversal. The
proposed 16-bit word maps bits 0..7 to D0..D7, bit 8 to SPH, bit 9 to
LE, bit 10 to CKV, and optionally bit 11 to CL. Remaining bits zero.
Physical I2S1 lanes in 16-bit mode are 8..23: this is not the existing
8-bit DATA_0..7 routing. DMA memory swaps each pair of 16-bit words,
independently of pixel reversal. Validate on asymmetric patterns.

    logical drive row -> wire-order bytes -> timing words -> FIFO order
                                                    |
                           finite DMA -> GPIO matrix -> panel

Two candidates, both at a target physical CL of 16 MHz:

| | Native BCK | Explicit CL lane |
| --- | --- | --- |
| Source clock | I2S BCK | Bit 11, two samples per period |
| First milestone | SPH only, CKV/LE CPU | Complete row control word |
| Sample rate goal | 16 Mword/s | 32 Mword/s |
| Data stream | 336 words / 672 bytes | 768 words / 1536 bytes |
| Peak DMA read rate | 32 MB/s | 64 MB/s |
| Nominal row time | 21 us plus CPU latch/start | 24 us plus start/stop |
| Key risk | BCK phase and unwanted blanking clocks | Bandwidth, exact word cadence, output hold |

Native BCK is the first choice for a single-row SPH-only probe.
Leave the existing CKV/LE guards under CPU control until their
replacement is validated. It models 320 active samples followed
by 16 zero-data padding samples with SPH high. The previous row
must leave SPH high before starting a new row; measure setup for
the first rising CL. Do not route LE/CKV to data lanes until the
timing representation actually supplies those signals. Native BCK
would continue toggling while streaming latch/blanking words;
do not assume extra clocks are ignored. If that path cannot meet
the intended physical timing, use explicit CL as a data lane.
The explicit candidate holds data during low/high CL samples,
keeps CKV high through the 336 clocks, lowers it for 1 us,
raises LE for 1 us, lowers LE for 1 us, and ends with CL low,
SPH high, LE/CKV low. This models our existing guards, not a new
datasheet-qualified waveform. Data changes only with CL low;
at an exact 32 MHz word cadence, setup and hold are each nominally
31.25 ns, with board/peripheral skew still to measure. SPH goes
high after the last active high sample and before padding.
The first/last word and adjacent rows must be captured physically.
Neither candidate is validated by host counts alone.

## Finite frames and bandwidth

After a single row is verified, try two asymmetric rows and then
32 identical rows without stopping. Next test 720 rows of each
uniform pattern. A finite chain can reference immutable repeated
row storage (not a circular LED refresh list). If one descriptor
per row is needed, budget 720*12 = 8640 bytes of descriptors on
classic ESP32, plus aligned row data; actual HAL support and
descriptor alignment/length/ownership must be verified before use.
The full explicit 720-row stream would otherwise require
1,105,920 bytes, too large for naive internal SRAM allocation.
Use repeated descriptors only if the pinned HAL ownership contract
allows it; otherwise use small finite blocks and measure gaps.
Never DMA directly from PSRAM on the classic ESP32. No unbounded
chain, unsupported aliased mutable buffers or raw descriptor port.
For image frames, later investigate two internal buffers while
encoding the next row; measure SRAM/PSRAM/cache contention at the
actual rate. A full stream at 24 us/row gives 17.28 ms per uniform
frame (~847 ms for 49 frames), excluding frame setup and settling.
This is arithmetic, not measured speedup. It does not imply the
required optical waveform exposure is preserved. Keep existing
16 MHz physical clock and the validated waveform/frame sequence
initially. Do not shorten phase dwell or exceed 85 Hz.

## Safety and integration

Keep existing BoardResources and controller ownership, initialize
and contain retained power before configuring pads. Use HAL
TxSixteenBits with NoPin placeholders and clock guards. Audit
profile, FIFO mode, actual sample period, phase and GPIO routing
separately from existing 8-bit profile. Keep the existing transport
as fallback. Do not switch live modes while DMA is pending or
while real pins are still routed. Route only after verified logic
power with OE/bias off; detach every routed pin (including control
lanes and GPIO0) on any exit. Establish safe initial and final
levels before connecting/after disconnecting. No new public
arbitrary waveform/power API. A future target probe is one-shot,
logic-only, fault-latched after success or failure; it cannot arm
refresh. Preserve fresh EOF, distinct idle, bounded deadlines,
error evidence, fences and static backing ownership on uncertain
DMA completion. No hardware start in this initial encoder commit.

## Staged implementation and acceptance

1. Portable fixed-size encoder and independent host tests of wire
   order, FIFO packing, counts, pulse durations, phase boundaries,
   reserved bits, adjacent rows and absence of allocation. Compile
   seam for HAL 16-bit detached constructor (not executed).
2. Target-only detached register/profile and clock audit, then
   one-shot logic-only native BCK/SPH probe integrated with the
   existing power lifecycle. Check first/last edges and pad counts
   using PCNT and scope/logic analyzer, including asymmetric data.
   No bias or OE, no vertical start. Compare against 8-bit baseline.
3. If needed, explicit CL prototype with pad capture of 16 MHz CL,
   data setup/hold, SPH setup/hold, CKV/LE, and idle boundaries.
   Resolve XSTL discrepancy and measure electrical margins.
4. Two rows, then 32/720-row finite sequences; fault injection
   without bias, measured uninterrupted timing, fresh EOF and
   shutdown evidence. Compare like-for-like row/frame performance.
5. Only after all physical and digital checks, separately authorized
   bias/normal/inverse tests, verify optical quality, waveform
   durations, rail discharge and coexistence. Review feature choice
   and code consolidation. CI and independent review required on
   exact final head before merge. Follow existing testing gates and
   local workflow; no permission to flash or energize inferred.

Open questions: XSTL timing, BCK/word clock relationship and phase,
FIFO startup/last-word behavior, whether BCK idle can be made
deterministic, 64 MB/s sustained DMA, safe descriptor sharing and
ownership, gate/source overlap and settling, actual panel-side
levels and propagation through board circuitry. Keep physical
waveform validation separate from the model and build results.

## Initial implementation

The portable implementation is in [src/dma_timing.rs](../src/dma_timing.rs).
It produces caller-owned fixed-size little-endian byte arrays for
both candidates, including the 16-bit FIFO pair permutation.
The tests decode the wire order, compare against the existing
8-bit packer, check every single-pixel position and drive code, and
count edges over consecutive explicit-clock rows. The target-only
[src/transport/dma_timing.rs](../src/transport/dma_timing.rs) compile
seam uses the HAL constructor with NoPin on every output. It is
not called. No route, register profile, DMA start, or demo command
has been implemented yet. The initial change is intentionally not
a flashable new timing mode.

Host tests: `cargo +stable test dma_timing`.
Target type check:
```sh
cargo +esp check --lib --features dma-panel-timing \
  --target xtensa-esp32-none-elf -Zbuild-std=core
```
The physical clock and GPIO matrix audit is the next target task.

## Preferred image path: compact PSRAM and alternating SRAM blocks

Decision, 2026-12-17: keep phase encoding outside the active scan.
Store 8 * 720 * 320 = 1,843,200 bytes in phase-major, wire-pixel order
(no FIFO permutation, timing bits, padding or final constant phase).
The 460,800-byte Gray4 source plus compact storage uses 2,304,000 bytes
of 4,194,304 physical PSRAM bytes. Fully expanded native-clock data
alone is 3,870,720 bytes; keeping the framebuffer as well exceeds
capacity. Explicit-clock data alone would take 8,847,360 bytes.
Actual usable capacity depends on other allocations.
No public arbitrary drive-data API or DMA from PSRAM.

The original grayscale encoder generates a logical row, then the
compact encoder reverses bytes and two-bit fields to wire order.
Native expansion inserts zero high bytes and swaps word pairs.
Explicit expansion uses a 256-entry, 4-byte FIFO-pair table plus
fixed padding and latch guards; the stored image is independent
of these timing details. Scalar encoders remain as reference
implementations. Tests compare all 256 data byte values and the
whole compact image with the existing packer across eight phases.

Start with two alternating 8-row internal buffers (2 * 12,288 bytes).
At 24 us per row, eight explicit rows consume in 192 us. Input
bandwidth is 13.33 MB/s, output 64 MB/s, before contention. This
is a throughput target, not a measured capability. Both average
and worst block preparation must leave margin for DMA handoff,
interrupt latency and PSRAM/cache stalls. For lower word rates
recompute guard sample counts, do not reuse the nominal 32 MHz
guard duration blindly. Larger blocks absorb jitter but cannot
compensate for sustained insufficient production throughput.

First measure CPU-only expansion with the existing demo:

```sh
cargo +esp build --release --example demo \
  --features encoded-demo,dma-panel-timing \
  --target xtensa-esp32-none-elf -Zbuild-std=core
```

From verified Idle, send `BENCH TIMING`. No logic, bias, OE, scan
or DMA start is requested. The command clears previous arming
flags. It reuses the existing encoded-demo PSRAM scratch, draws
the native chart and prepares compact data, checks every row
against scalar timing-word packers before measuring, and alternates
two separately allocated HAL DMA buffers under CPU ownership.
It reports preparation time and three rotated trials of 5760
rows (eight phases). Columns: native/direct PSRAM, native/cached
row, explicit/direct PSRAM, explicit/cached row. Each reports
total microseconds (including block timer overhead) and maximum
8-row expansion time. The cached variant includes the SRAM copy.
Divide total by 5760 for mean row time. Compare explicit max
block time to 192 us, with margin; no concurrent DMA is measured.
Use the normal release profile and record ELF hash and toolchain.

Next: target timing/profile probe, then detached finite DMA bandwidth
benchmark and concurrent refill benchmark. A real ping-pong sender
must prove completion for each buffer before CPU writes, respect
descriptor prefetch and finite chain ownership, and contain a
producer underrun instead of repeating stale pixels or stretching
a powered waveform. Neither alternating CPU buffers nor host
equivalence demonstrates that continuous refill is safe.

## Detached double-buffer DMA experiment

`BENCH TIMING DMA` (same build as BENCH TIMING) implements actual
CPU/DMA overlap, using the existing two 12,288-byte internal HAL
DMA allocations. Run the CPU-only benchmark first if comparing
the two. The DMA command consumes both buffers and is terminal:
reset and initialize again before any other test. It prepares
and verifies the compact chart before starting, then checks
inactive expander controls from the already verified Idle state.
It never requests logic power, bias, OE, clock gate or pad routing.

    fill A (block 0)
    start finite DMA A -> fill B (block 1) -> wait EOF + idle -> stop A
    start finite DMA B -> fill A (block 2) -> wait EOF + idle -> stop B
    ...
    finish final block, no refill, verify stopped and detach

The 720 blocks cover eight image-dependent phases (5760 rows).
Each finite HAL descriptor chain contains exactly eight expanded
rows, no circular links or cross-buffer links. The same owner
retains both static buffers even on failure. The HAL prepares
the descriptors; its scoped TX implementation marks EOF on the
last descriptor and disables auto writeback. The ordinary
transport's fresh status, FIFO-ready guard, DMA pending flag,
finite polling, distinct total EOF and TX_IDLE, explicit stop
and fence are retained. The per-block 25 ms deadline includes
the concurrent refill; an overall 5 s budget and independent
demo watchdog remain. A failed transfer attempts stop and
the controller invokes normal containment; uncertain completion
never permits reuse. A pure schedule test covers zero, single,
multiple and 720 blocks, active-slot exclusion, and failure
at every event of a four-block transfer.

With pads still detached, configure local I2S LCD registers to
the pinned HAL's 16-bit mode: clear WRX2/SDX2, 16-bit TX/RX,
BCK divisors 1, forced FIFO mode 1/thresholds 32, descriptor
enable, PCM bypass, auto-stop, channel mode 1, mono/right-first.
Verify fields and existing MCLK divisor (5, PLL160), do not
write shared clock state. No output pad is connected. The retained
32 MHz MCLK corresponds to 16 Mword/s in the HAL model. The explicit
CL design target requires 32 Mword/s. See [device results](#detached-device-results).
The controller remains Faulted on successful completion too;
the old 8-bit profile is intentionally not restored. Quiesce
and recheck inactive control snapshots before returning success.

The result includes pre-encoding time, total transfer pipeline
time, initial fill, total/max overlapping refill, maximum
transfer-and-refill time, count of blocks already EOF+idle when
the next refill finished, and register readbacks. Compare the
max refill with both the modeled 384 us interval and the 192 us design target. Compare
mean refill against the CPU-only benchmark. The idle count
has 719 opportunities (not a precise underrun measurement).
The complete pipeline includes CPU/descriptor/stop/start gaps.
This is real DMA concurrency but **not gapless frame streaming**:
a new finite transfer starts at each block boundary. No claim
of data integrity at physical pads or measured 64 MB/s follows
from internal EOF/idle alone. A later logic-only capture must
establish actual sample cadence, data and control edges and
FIFO behavior before considering gapless descriptor handoff.
No changes to production refresh or its timing acceptance.

### Matched detached benchmarks

The single BENCH TIMING DMA command now runs four finite trials, in
fixed order, with the same I2S profile, 720 transfers and 12,288-byte
blocks (8,847,360 bytes per trial). Each trial starts and ends stopped.
The overall five-second budget covers all four trials, with the same
per-transfer deadline. Stop on the first failure; no later trial runs.

- Prefilled: fill both slots once with the first two blocks, alternate
  immutable buffers for all 720 transfers. No producer work during DMA.
  The reported total includes the two initial fills; this is a DMA-only
  baseline after priming, not a complete image transfer.
- Sequential: fill every block before starting DMA, no overlap.
- Overlap direct: refill the inactive slot from PSRAM while DMA runs.
- Overlap cached: same overlap, first copy each 320-byte input row to
  internal CPU scratch, then expand it. Copy cost is included.

Each reports total, block/fill counts, initial fill time, subsequent
fill total/max, start and finish/wait totals, max transfer+refill
time and (for overlap) completed-before-refill observations. Start
time includes descriptor preparation, reset and FIFO startup; wait
time includes completion polling and stop. These are CPU-observed
intervals, not an electrical transfer trace. Total includes priming,
handoff and instrumentation. Sequential and overlap produce the
same image blocks; the prefilled trial repeats a subset solely for
throughput comparison. The count of 719 overlap refills must not be
interpreted as a count of physical FIFO underflows.

For each trial, bytes_per_trial / total_us gives effective MB/s
including overhead. Compare sequential / overlap total time for
measured overlap benefit. Compare the direct and cached variants
for PSRAM contention. Report the register snapshot and the CPU-only
BENCH TIMING results as well. No new GPIO routing or powered behavior.


## Detached device results

On 2026-12-17 Codex ran two operator-authorized sessions on one Inkplate
5 Gen 2, ESP32 v3.1, 40 MHz crystal, 4 MiB flash and 4 MiB PSRAM.
Exact PCB and panel revisions and jumper positions were not logged.
Both used the same flashed build of PR #65 at
`c85fcb989d100c5b4904a7c216610d14ba5612be`, espflash 4.7.0,
rustc +esp 1.100.0-nightly (860c29730), pinned esp-hal 7d89defe.

```sh
cargo +esp build --release --example demo --features encoded-demo,dma-panel-timing,pgood-experiment --target xtensa-esp32-none-elf -Zbuild-std=core
```

- ELF SHA-256 `58f05efa8af3113a14eda7f4c5f56560f62ff5f8fc453f277981fffff50cdca3`
- Cargo.lock SHA-256 `7a3c8b0a7907c14356f75a0b3494c1ced4f2bda3eac1798a965565c7ca52f2b9`

Each boot reported successful initialization and Idle over 115200 baud UART.
The normal built-in chart passed BENCH TIMING and BENCH TIMING DMA.
CPU-only expansion across six trials per mode took 194816–194874 us
(native direct), 197328–197380 us (native cached), 327727–327817 us
(explicit direct) and 326269–326484 us (explicit cached).
DMA preparation took 819804 us each time, excluded from the table.
Each row represents 720 finite transfers per run, 8847360 bytes.
Rates include startup and stop costs, using decimal MB/s.

| Schedule | Run 1 (us) | Run 2 (us) | Run 1 MB/s | Max refill (us), both runs |
| --- | ---: | ---: | ---: | ---: |
| Prefilled | 293210 | 293611 | 30.17 | — |
| Sequential | 634669 | 635059 | 13.94 | 463 |
| Overlap direct | 367046 | 367038 | 24.10 | 463 |
| Overlap cached | 365400 | 365400 | 24.21 | 461 |

Cached overlap reduced the sequential pipeline time by about 42.4%.
Both overlap modes observed EOF and idle after 719/719 refills in each
run. Mean refill times were 452.5 us direct and 449.8 us cached.
Neither kept up with the modeled block interval. These observations
cannot distinguish precise underrun timing or establish gapless output.

### Interpreting the factor of two

Both runs read CLKM_CONF=1064965, SAMPLE_RATE_CONF=4259905,
FIFO_CONF=1652768, CONF2=32 and CONF1=393. The pinned HAL's
[parallel clock calculation](https://github.com/esp-rs/esp-hal/blob/7d89defe15b838fd0171f168c84c5d684748b65a/esp-hal/src/i2s/parallel.rs#L620-L640)
uses twice the sample rate for MCLK even with the 16-bit BCK divisor
of one. PLL160 divided by five gives 32 MHz MCLK. At the implied
16 Mword/s, 6144 words take 384 us. Prefilled finish/wait totals
of 276335 and 276707 us average 383.8 and 384.3 us per block.
These CPU intervals include polling and stop and exclude startup.
They support the model without measuring a physical edge.

At that cadence two words per CL period would give 8 MHz CL and
32-word guards would last 2 us. The 16 MHz explicit CL target and
1 us guards therefore remain unverified. Keep this profile detached.
Before routing, review the HAL clock profile and guard counts. A
separately authorized logic-only capture must check word cadence,
first and last edges, data order and guards before any powered use.

Both sessions completed with controls reported inactive and the intended
terminal Faulted state. Reset and fresh initialization returned Idle.
No logic, bias, PGOOD experiment or refresh was requested. No scope,
rail or optical measurements were taken. These timings exclude cleaning,
parking and power sequencing and cannot predict full refresh time.

## Combined diagnostic firmware: PGOOD shadow and I2C cost

Build with `encoded-demo,dma-panel-timing,pgood-experiment`. The PGOOD
experiment is independent of the detached DMA benchmark and production
refresh. See PR #66 for the full power-supervision design. The demo owns
IO_MUX and GPIO34 only when the separate diagnostic is requested; the
pinned HAL's documented GPIO handler pattern uses a critical-section
protected Input and a falling-edge counter. No I2C in the handler.
Verify the default JP6 connection and physical INT pull-up first.

Run BENCH TIMING and BENCH TIMING DMA with Idle, no panel logic or
bias. The DMA command is terminal; reset and verify initialization
before further tests, no reflash required. For the power experiment
separately run the strict ARM LOGIC CHECK, inspect timing and physical
rails as required by the existing gates, then explicitly authorize
ARM PGOOD CHECK instead of ARM BIAS CHECK. No automated sequencing
or reuse of a previous boot's authorization.

This command uses the existing checked bias ramp with OE low, no
rows, no SPV scan. It requires the prepared inactive snapshot and
PGOOD interrupt initially masked. Only PCAL mask bit P0.7 is changed;
all unrelated bits are preserved. No input latching (incompatible
with the existing unlatched snapshot contract). GPIO34's falling
edges, line and pending status are recorded before ramp, at stable
bias, before shutdown and after existing cleanup. Eight samples of
full bias audit, direct PMIC PG/ENABLE/INT1/2 and one qualified
expander snapshot are timed, with unchanged full audits bracketing
each sample. PMIC reads are never used alone to authorize output.
An unexplained INT event during stable bias aborts the sample;
expected ramp/down events are merely observations. Sampling budget
250 ms checked at each checkpoint; individual I2C transactions
retain existing bounded timeout, independent watchdog retained.
Always perform existing checked shutdown including 500 ms dwell
after successful ramp, then restore masked PGOOD and unlisten.
The controller remains Faulted even if successful. Errors retain
primary, containment and restoration evidence. Reset before any
other command. No powered refresh is authorized by this test.

Expect at least one IRQ indication in the ramp and shutdown phases
on a working path, but no count is treated as proof; unrelated IRQs,
coalesced or acknowledged pulses, and unlatched short excursions
remain possible. Zero edges or a stuck line are diagnostic evidence,
not a reason to reduce checks. This test is intentionally not an
armed latched monitor, a fault-injection test on powered glass or a
test of IRQ-to-OE abort latency. Do not remove any live polling based
on it. Full fault/acknowledgment race validation requires a separate
safe fixture and later experiment. Benchmark timings exclude the
extra mask read and IRQ checks from the individual component times.

## Single-row native BCK logic probe

Build the release demo with `--features native16-probe` on classic ESP32.
After operator authorization and verified initialization, run the ordinary
`ARM LOGIC CHECK`. Only after all 32 rows pass and digital shutdown returns
Idle, separately send `ARM NATIVE16 CHECK`. The latter consumes the two
benchmark allocations, uses one 672-byte finite transfer, and leaves the
controller Faulted even on success. Never follow it with a powered command.
Stop on any anomaly. No bias, OE, vertical start or full refresh.

The existing 8-bit HAL owner and clock guards stay live. The detached
profile from the DMA benchmark selects 16-bit mode before logic power.
The [pinned HAL I2S1 mapping](https://github.com/esp-rs/esp-hal/blob/7d89defe15b838fd0171f168c84c5d684748b65a/esp-hal/src/i2s/parallel.rs#L885-L918)
offsets 16-bit data by eight. D0–D7 use signals 8–15, SPH uses 16 and
CL uses native BCK. CKV and LE retain software control. After checked
logic power, count from before routing through the selector handover
while GPIO0 stays driven low. Require 336 CL at the before-TX, latch,
settle and disconnect checkpoints, then pause PCNT before tri-stating
GPIO0. The external 1 kΩ pull-up must then raise the released pad with
the count still 336. Require 320 SPH-low clocks, one LE, 96 D0-high and
160 D1-high. Physical active clock indices 16–111 carry 0x55 and
128–287 carry 0xaa, all other active and padding data zero. The timing
report's uniform pattern and software SPH guard fields are unused (zero).
Any error retains the primary failure and cleanup status. Counts cannot
verify word order, setup, hold, edge spacing, final idle level or optical
behavior.

### Native logic bring-up

On 2026-12-17 the strict 8-bit baseline passed before each native
trial. The baseline counts a routed row. The native probe also counts
connection and release, so its final count covers a longer interval.

| Firmware | Before TX | After latch | After GPIO disable request | Before disabling input | Final CL |
| --- | ---: | ---: | ---: | ---: | ---: |
| 5fa12b1, retry | — | — | — | — | 337 |
| a210bcc | 0 | 336 | — | — | 337 |
| 3a1d736 | 0 | 336 | 336 | 337 | 337 |
| 69a640f | 0 | 336 | 336 | 337 | 337 |

Dashes indicate missing checkpoints. These four complete reports
matched SPH-low, LE and both data counts. The [first attempt](testing.md#native-16-bit-single-row-logic-attempt-2026-12-17)
had incomplete UART evidence. The [release trial](testing.md#gpio0-release-checkpoints-on-3a1d736)
verified digital shutdown and left the controller faulted as designed.

The [disconnect checkpoint](testing.md#bck-disconnect-checkpoint-on-6c6b875)
showed 336 counts before BCK disconnect and 337 before the GPIO latch
write. The sampled pad level was low on both sides of the disconnect.
The extra count is visible before the latch write.

The 337th count is attributed to GPIO0's external pull-up, not a BCK
edge. The pinned HAL routes peripheral outputs with `OEN_SEL=0`,
selecting the peripheral output-enable signal. [TRM v5.9](https://documentation.espressif.com/esp32_technical_reference_manual_en.pdf)
Table 6.9-1 lists I2S1O_BCK's output enable as `1'b1`, so clearing
`GPIO_ENABLE` does not release GPIO0 while BCK is still selected. HAL
disconnect only rewrites `OUT_SEL` to `0x100` (GPIO); TRM section 6.13.1
states that value uses `GPIO_ENABLE` as output enable. Because that bit
was already cleared, the pad goes high-impedance at disconnect and the
board's 1 kΩ pull-up (R20/R21 in the V1.1.0 CTRL & COMS schematic)
raises CL, producing one counted rising edge. An immediate level read
can still observe low before the line rises. The revised probe keeps
`GPIO_ENABLE` asserted and the GPIO latch low across the selector switch,
then pauses PCNT before releasing the pad and checks that the pull-up
raises it. This explains the recorded trials and was confirmed by a
2026-12-17 [hardware trial](testing.md#gpio0-release-cause-and-hardware-validation-2026-12-17):
the revised probe returned Ok on one row with state Faulted and verified
digital shutdown after a passing 32-row baseline, while still counting
and checking every required checkpoint. No analog edge measurement was
made. Keep all 336 clocks and the final count check before advancing to
multiple rows, bias or optical testing.

## Multi-row native BCK sequencing

Status, 2026-12-17: logic-only multi-row hardware validation passed on
commit `91082ef` for two asymmetric rows, 32 rows and 720 rows (see
[the hardware record](testing.md#multi-row-native-16-bit-hardware-result-2026-12-17)).
Physical setup/hold, scope and optical checks remain open. The single-row
probe remains available unchanged as `ARM NATIVE16 CHECK`. The 16 MHz
source-clock profile, fixed panel row sequence and validated 8-bit
fallback transport are unchanged.

### Architecture investigation

In classic ESP32 LCD master transmitting mode, `I2S1O_BCK` is generated
while the transmitter is active; it is not a per-word gated clock. A
single DMA chain containing row words plus latch/guard words would keep
emitting CL edges through the 1 us CKV-low and 1 us LE-high/low guards
and add clocks beyond the required 336. `TX_STOP_EN` stops BCK when the
TX FIFO empties, not at an arbitrary word boundary, and adjacent linked
descriptors continue without a guaranteed clock gap. [TRM v5.9](https://documentation.espressif.com/esp32_technical_reference_manual_en.pdf)
section 22.4.6 and register 22.28 describe TX data looping while started
and stopping BCK/WS only on stop or FIFO-empty auto-stop. Streaming latch
words with native BCK therefore introduces unwanted source clocks and
violates the documented row timing.

The explicit CL lane (bit 11) could encode clock-low/high pairs and idle
guards in one stream, but a true 16 MHz CL needs two 16-bit words per
period: 32 Mword/s, 64 MB/s peak, double the current modeled 16 Mword/s
and above the measured detached overlap rate. It also requires a
different HAL clock profile. Keep that as a separate future candidate,
not part of this native-BCK step, and preserve the 16 MHz target.

The chosen coordination uses one finite native transfer per row:

- Each row is 336 native words (672 bytes): active D0..D7/SPH words and
  16 zero-data SPH-high padding words. SPH is entirely hardware driven by
  word bit 8; CKV and LE remain direct CPU pins.
- Before each row the stopped predicate is checked. Between rows the
  minimum retained sequence is: verified stopped state, local reset while
  BCK is silent and pads are routed, HAL descriptor preparation, bounded
  FIFO readiness, CKV raised before `TX_START`, fresh EOF and independent
  TX idle, link stop, `TX_START` clear, bounded stop predicate and fence,
  then the 1 us CKV-low / 1 us LE-high / 1 us LE-low latch. No CKV or LE
  transition is encoded while BCK is running, so the latch guards have no
  source clocks by construction.
- The next row starts only after that latch: reset/relink/verify again,
  raise CKV, start the next finite transfer. PCNT is cleared before the
  reset/prepare so stray clocks during reset, relink or start are counted
  with that row; the first row also counts routing. PCNT is paused before
  every return and before final detachment.
- The two asymmetric rows are preloaded into the two caller DMA buffers.
  The 32-row and 720-row sequences stage one immutable row once and repeat
  finite transfers from the same buffer with no per-row CPU packing.
  Descriptors are still HAL-prepared per transfer, with no circular list,
  auto-writeback or raw descriptor access. Route ownership tracks the
  8-bit and native mappings explicitly; quiesce detaches the native data,
  SPH (DATA16), CKV and LE routes and releases GPIO0 across the selector
  handover. All failures remain fault-latched with primary and cleanup
  outcomes retained.
- Logic power is verified before routing, before each subsequent row and
  after detach. No bias, OE, vertical start, SPV or refresh is requested.

Open hardware validation for the first two-row run: confirm the second
row's SPH falling setup before its first CL (whether reset/idle returns
the data lane low is not established), exact per-row 336/320/1 counts,
absence of CL edges during reset/relink and latch guards, and physical
CKV/LE setup/hold. A 319 or 337 count is a stop condition, not a reason to
add an arbitrary delay. Counts still do not verify word order, setup/hold
or optical behavior.

### Multi-row commands and acceptance

Build the release demo with `--features native16-probe` on classic ESP32.
After operator authorization, verified initialization and a passing
`ARM LOGIC CHECK` with Idle, run a separate terminal command:

- `ARM NATIVE16 TWO ROWS`
- `ARM NATIVE16 32 ROWS`
- `ARM NATIVE16 720 ROWS`

Each consumes both benchmark DMA buffers, leaves the controller Faulted
even on success, and does not set any refresh authorization flag. Reset
and reinitialize before another test. No bias, OE, vertical start/SPV or
refresh is issued.

Every row must report `CL=336`, `SPH-low=320`, `LE=1`, zero D0/D1-high
outside its declared active regions, and zero data in padding words:

| Command | Rows | Row pattern | D0-high | D1-high |
| --- | ---: | --- | ---: | ---: |
| `TWO ROWS` | 2 | row 0 clocks 16..111 = 0x55; row 1 clocks 128..287 = 0xaa | 96 then 0 | 0 then 160 |
| `32 ROWS` | 32 | original mixed probe row repeated | 96 | 160 |
| `720 ROWS` | 720 | all 320 active clocks = 0xaa | 0 | 320 |

The 720-row command exercises 720 logic-only row transmissions; it does
not include vertical start, SPV, bias, OE or full-refresh waveform
validation. Stop on the first mismatch, retain the complete error and
cleanup report, and do not retry. The single-row `ARM NATIVE16 CHECK`
remains the regression gate for the original routing/release checkpoints.

### Implementation progress and conclusion (2026-12-17)

Completed on `experiment/native16-multirow` based on the passing PR #67
head `77652ecf78d7b5816f270e7db11586c9dc445da7`:

- Added independent native row patterns, the fixed two-row/32-row/720-row
  plans, explicit standard/native route ownership and native cleanup, the
  per-row finite-transfer state machine, terminal demo commands and
  per-field failure-injection tests.
- Retained the single-row `ARM NATIVE16 CHECK` code path and its original
  routing/release checkpoints unchanged.
- Added a native-probe release demo build to CI and recorded provenance.

Local verification on the implementation tree `6f9c8e3` (host and target
only; this documentation follow-up changes no code):

- `cargo +stable fmt --check`: pass.
- `cargo +stable clippy --all-targets -- -D warnings`: pass; only the
  pre-existing unused `embedded-graphics-core` manifest warning appeared.
- `cargo +stable test`: 140 lib tests plus integration tests pass.
- `cargo +stable test --lib --tests --features transport-profile,lean-transport`:
  143 lib tests plus integration tests pass.
- `cargo +stable test --lib --tests --features native16-probe`:
  142 lib tests plus integration tests pass.
- `cargo +esp check --lib --features esp32 --target xtensa-esp32-none-elf -Zbuild-std=core`:
  pass.
- Release demo builds with `native16-probe`, `encoded-demo` and
  `encoded-demo,lean-transport`: pass.

Conclusion: under the retained 16 MHz source-clock profile and native BCK,
the safe deterministic multi-row architecture is one finite native transfer
per row with hardware SPH, verified TX stop between rows and CPU CKV/LE
latch guards. A single continuous native-BCK chain cannot include the
latch guards without emitting unwanted source clocks; explicit CL remains
a separate 32 Mword/s clock-profile candidate and is not part of this step.
The staged two-row, 32-row and 720-row logic-only hardware trials passed on
`91082ef` (see [hardware record](testing.md#multi-row-native-16-bit-hardware-result-2026-12-17));
the elapsed values include per-row I2C verification and are not isolated
DMA timings. No scope, rail or optical validation has been performed.
Next: instrument DMA preparation/startup/transmission/stop/latch separately
from I2C verification, investigate descriptor reuse and reset avoidance,
measure detached explicit-rate DMA throughput, and compare architectures
before committing further production development. The completed
instrumentation and comparison follow below.

## Instrumentation and architecture comparison (2026-12-17)

Status: opt-in diagnostics and detached benchmarks only; no production
transport change. Hardware evidence is recorded in
[testing.md](testing.md#native-profiling-and-explicit-rate-dma-experiment-result-2026-12-17).
Instrumentation lives behind `transport-profile` and separates seven
CPU-observed native phase totals (precheck, reset, preparation, startup,
transmit, stop, latch) from I2C verification time/count. The reset bucket
includes the per-row PCNT clear/begin and post-reset stopped check on rows
after the first; these are CPU-observed boundaries, not pad edge timing.

Measured native baseline (32 rows, two repeats) summed DMA phases to
2.62 ms (run 1 2.62 ms, run 2 2.61 ms) and I2C verification to 95.6 ms
across 33 checks. At 720 rows the
DMA phase sum was 57.96 ms while 721 I2C checks took 2,087.77 ms; the I2C
verification dominates the diagnostic command, not the DMA/latch path.
Descriptor reuse preserved all row counts and reduced the summed
preparation bucket from 192–193 us to 67 us in both repeats; the measured
stop bucket also fell (305 to 164 us) without an isolated cause. Skipping
the full inter-row reset failed at row 1 (CL=0, SPH-low=0, LE=1, data
counts 0) with cleanup stages Ok; the per-row TX reset is required by the
pinned HAL and the combined reset cannot be removed. Individual fifo/out
reset components were not isolated.

Detached benchmark at 16 versus 32 Mword/s (the explicit-clock word rate)
measured 30.18 versus 56.06 MB/s prefilled, 13.98 versus 17.75 MB/s
sequential, and 24.38/24.52 versus 23.95/24.10 MB/s direct/cached overlap.
At 32 Mword/s, maximum prefilled throughput is 87.6% of the 64 MB/s peak;
the 8-row block transfer wait is 190.4 us (23.8 us per 1536-byte row) and
the per-row time including finite start/stop is 27.4 us. CPU-only
expansion on the same build took ~57.0 us per explicit row direct
(56.5 us cached), exceeding the 24–27 us explicit transfer window; the
overlap trials are therefore producer-limited and stay near 24 MB/s.
A 720-row explicit stream also needs 1,105,920 bytes of row storage or a
validated repeated-descriptor chain; neither is implemented or validated.

Architecture comparison and conclusion: native BCK already passes
logic-only row validation and uses one 672-byte row buffer with finite
stops; its measured 720-row DMA/latch sequence is ~80.5 us/row including
per-row stop/reset/latch, and descriptor reuse yields only a small
preparation saving (about 3.9 us/row) while full reset removal is unsafe.
The explicit-CL architecture offers a ~2.9x lower raw transport time
(27.4 us/row prefilled versus 80.5 us/row), but image content is currently
producer-limited at ~57 us/row, requires the separate 32 Mword/s clock
profile and a repeated/block descriptor design, and has no validated
panel transport. Do not commit production development to explicit CL
until CPU expansion, descriptor/storage and clock profile validation
show a real end-to-end latency gain. Keep native BCK and the fallback
8-bit transport as the validated path; keep descriptor reuse gated as an
opt-in strategy pending broader validation, and do not omit the full
inter-row reset. Production frame checks remain at frame boundaries
rather than per-row diagnostic I2C verification.
