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
