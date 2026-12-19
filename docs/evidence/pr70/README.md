# Detached input controls, 2026-12-18

Same operator-confirmed Inkplate 5 Gen 2, ESP32 v3.1, 40 MHz crystal,
4 MB flash, WROVER-E per board specification. Configured maximum CPU
clock (240 MHz), Evenodd, automatic detection, no panel routing or power.
The [experiment notes](../../explicit-frame-engine.md#detached-input-locality-controls)
describe the independent references and clock limitations.

Rustc 1.100.0-nightly (860c29730 2026-11-16), Cargo 1.100.0-nightly
(3acc79c0c 2026-11-05), espflash 4.7.0. Cargo.lock SHA-256
`dfc1ea574a14384e0f3f0f3e222c94f8dc1e5e4c0d1851850429794eae7ada63`.

```sh
cargo +esp build --release --example demo --features "$features" --target xtensa-esp32-none-elf -Zbuild-std=core
espflash flash --port /dev/ttyUSB0 --baud 115200 --monitor --log-format serial "$elf"
```

The logs include boot, the command marked with > and the UART report.
Line endings and trailing whitespace are normalized. [CSV](timings.csv)
contains all block sizes. The staging cost is per boot, repeated on
each trial record for convenience. Validation precedes timing, so these
are warmed trials. No explicit cache invalidation or cold timing.

## 40 MHz locality

Commit `f3e557a1f252c072d9af768be1c052f3a213e7d6`, feature
`explicit-input-controls`, ELF SHA-256
`653e2c5ef2ca288ce42a1f23d545e8f37ee9d76f04fa8e1fe8aefeb38afb19df`.
All four boots passed both 1,904,640-byte generations and all 21 cases
each. Each ended terminal Faulted as designed. Times in µs for 640
rows at 32 rows per block.

| Input | Stage once | Single CPU | Dual CPU | Dual + DMA | Max refill | Max barrier | Idle/refills |
|---|---:|---:|---:|---:|---:|---:|---:|
| [Full PSRAM](40-full.log) | 0 | 57030 | 43200 | 45773 | 2155 | 18 | 19/19 |
| [PSRAM window](40-psram.log) | 0 | 32767 | 19449 | 22925 | 952 | 15 | 19/19 |
| [SRAM window](40-sram.log) | 1956 | 28813 | 15609 | 17119 | 776 | 13 | 19/19 |
| [SRAM repeated](40-repeat.log) | 1959 | 28813 | 15609 | 17090 | 776 | 13 | 19/19 |

The changing SRAM window costs 19,075 µs with one copy included.
The two SRAM controls differ by only 29 µs in this run. Reusing the
PSRAM window also reduces elapsed time substantially. This implicates
source locality, but copying each new block would incur additional
cost. Even the fastest maximum refill exceeds the nominal 768 µs
budget before handoff. No continuous image cadence is established.

## Matched full-chart clock profiles

Commit `6598444486a69a226bef738e31ee23a17794db7a`. Both builds
use `explicit-input-controls`. Only the faster profile adds
`explicit-psram-80`. Tested 80 first, then restored 40. Run A follows
flashing and B follows a reset. Each boot used `BENCH STREAM ALL`.

| HAL request | UART | ELF SHA-256 |
|---|---|---|
| F80mS80m | [A](80-a.log), [B](80-b.log) | `78fce13741b819497da67b52cb94def5c469450363276696ab77b9bffe85f57c` |
| F80mS40m | [A](40-a.log), [B](40-b.log) | `cbd31c49a288ae051f40fa550383709627f902e8a4eef37f76ae720f71e63933` |

All four boots detected 4,194,304 bytes, verified both patterns on
both cores over 1,904,640 bytes and passed reference equality and all
21 cases per boot. Each ended terminal Faulted as designed. No watchdog
reset occurred during a trial. I2S readbacks were clkm_conf 1081602,
sample_rate_conf 4259905 and fifo_conf 1652768 throughout. The serial
clock labels record HAL requests. No PSRAM clock readback or physical
frequency measurement was available. The module was identified from
Soldered's board specification without opening the sealed case.

| Metric (µs except where indicated) | F80mS40m | F80mS80m |
|---|---:|---:|
| 720 uniform rows, A / B | 17343 / 17344 | 17343 / 17343 |
| Two-stage, 5760 rows, min–max of six | 630067–630922 | 516052–516494 |
| Fused direct, same work | 497025–497041 | 383260–383277 |
| Fused cached, same work | 500263–500272 | 386501–386509 |
| Single CPU, 640 rows, 32 per block | 57032 | 44414–44415 |
| Single + DMA | 59634 | 46964 |
| Dual CPU | 43215 | 30137 |
| Dual + DMA | 45823 | 32706 |
| Dual + DMA equivalent MB/s | 21.45 | 30.06 |
| Dual + DMA worst refill | 2153 | 1498 |
| Dual + DMA max barrier | 16 | 16 |
| Dual + DMA idle after refill, each boot | 19/19 | 19/19 |
| Expanded PSRAM copy + DMA | 71344 | 40963 |

Equivalent throughput divides 640 × 1536 bytes by elapsed microseconds.
The 80 MHz profile reduced dual overlap time by 28.6%, to 51.10 µs/row.
Its worst refill still exceeded the nominal 768 µs by 730 µs before
handoff. Uniform transfer time barely changed. Keep 40 MHz as the
control. Two boots per profile provide repeatability evidence only.
Long-duration stress, WDT-3.15 mitigation, sustained deadlines and any
routed or powered qualification remain open.

## Compact phase follow-up and CSV correction

See the [compact comparison](compact/README.md) for the later matched
trials. The original CSV export picked up the first encoder trial's
`two_stage_us` as `stage_us` in all 168 rows. The corrected column comes
from `StreamReport.stage_us`. The UART logs and summary tables above
were unaffected. Check all four exports with
`python3 docs/evidence/pr70/check_timings.py` from the repository root.

## Aligned fused word controls

See the [word comparison](word/README.md) for the matched 40/80 MHz
`BENCH STREAM ALL` and `BENCH WORD DIRECT`/`LUT`/`DIRECT4`/`LUT4`
boots on `e0b5ed0`. The [word CSV](word/timings.csv) has all 210
stream trials; `check_timings.py` verifies it against the logs.

## Encoder close-out follow-up

See the [encoder close-out](encoder-closeout/README.md) for LUT4
window locality and optimized compact controls on `1f98ce4`. The
[CSV](encoder-closeout/timings.csv) has all 294 stream trials and
the decision table; `check_timings.py` verifies it against the logs.
