# Detached grayscale cycle qualification

2026-12-18, source [e8d62e3561e6b26faa249978e68582fde6370b98](https://github.com/marre/inkplate5v2-rs/commit/e8d62e3561e6b26faa249978e68582fde6370b98).
Build and host evidence only. No flash, serial log, hardware result or
authorization. Reproduce in a clean checkout of that source with the
[archived resolution](Cargo.lock) copied to the repository root.
Its SHA-256 is `9acbab9af504ac65c40d8fc0faed70e124daeb8f7cf5e818a87f7a198b147c40`,
different from the #73 evidence. HAL remains 7d89def, PAC 24c4ff8.
Do not attribute cross-build timing changes to the scheduler alone.

```sh
cargo +stable fmt --check
cargo +stable clippy --all-targets -- -D warnings
cargo +stable test
cargo +stable test --lib --tests --features transport-profile,lean-transport
. ~/export-esp.sh
cargo +esp check --lib --features esp32 --target xtensa-esp32-none-elf -Zbuild-std=core
cargo +esp build --release --example demo --features explicit-input-controls,explicit-normal-control --target xtensa-esp32-none-elf -Zbuild-std=core
sha256sum target/xtensa-esp32-none-elf/release/examples/demo Cargo.lock
size -A target/xtensa-esp32-none-elf/release/examples/demo
```

Local stable 1.100.1 (20ddd0171), esp 1.100.0-nightly (860c29730).
Format, Clippy, 179 default tests, 184 profiled tests, ESP32 library
check and release link passed. Existing manifest unused dependency and
profile dead-code warnings remain. 40 MHz ELF SHA-256
`58f0ce6035e19df815f8ee84d81bedbbb5fe1cb8c40939190f9cb9ce47ef3637`.
The linked demo includes experiments outside this command. Static .data
1960 B, .bss 141040 B, .rwtext 8648 B. CPU0 stack reservation 53584 B
(0x3ffd2eb0 to 0x3ffe0000), **high-water unknown**. DMA uses two
36864-byte slots and 3560 bytes shared filler in the existing 98304-byte
arena plus 720 twelve-byte descriptors. One 2048-byte positioned LUT.
No new full-frame DMA copy. Demo freezes a copy in PSRAM as before.

## Procedure and stop conditions

Follow [staged testing](../../testing.md) and obtain separate operator
authorization even for detached device work. Confirm board, jumpers,
recovery backup, watchdog and exact ELF. On fresh boot require APP=false,
Normal F80mS40m, both probe generations and initialized Idle. Send
`DETACHED CYCLE` once. All isolated benchmark fields are unused. Require
Ok, cycle.frames=58, blocks=319 (49 + 9 × 30), strictly positive minimum
margin, no timing/control/descriptor failure, final Faulted by design.
Record the complete serial transcript, date/operator, chip revision,
reset cause, clocks, firmware and lock hashes, tool versions, minimum
margin, maximum fill, handoff and lateness, both duration ranges and total.
A second invocation without reset must be rejected. Never automatically
retry on a fault. Keep all resources until verified containment.

The detached command samples inactive controls around each frame and
session. It never routes pads or requests power. Vertical waits and
settle execute, SPV and CKV start edges are virtual. Sleeping PG is
unqualified. Digital snapshots cannot exclude transients between reads.
The native-chart host oracle checks every pair, including odd-pixel
features. Per frame expect 241920 CL rises, 230400 with SPH low, 720 SPH
pulses, 720 row CKV pulses and 720 LE rises. Across all row streams
expect 14031360 CL, 13363200 gated, 41760 each SPH/CKV/LE. CL rises
with D0 through D7 high respectively should total
5753300, 5681476, 5654745, 5661765, 5753470, 5681510, 5654625, 5661741.
The histogram counts each nonzero image drive at lane
2 × (x mod 4) + drive − 1, plus cleaning and park. A real vertical
start adds four CKV pulses per frame (41992 total CKV), one SPV low per
frame, with the last CKV rise shared with row zero.

## Remaining stages, not commands in this ELF

* Repeat clean detached boots before any routing. Require controlled
  cold and warm runs with inverse and changing PSRAM patterns, separately
  built and hashed. Instrument stack watermark with interrupts and worst
  cleanup paths. Measure at and across 2^32 µs uptime and through a
  multi-hour soak. Sustained same-boot sessions need a reviewed owner
  retaining all storage across verified stops. Never clear CLAIMED.
* First establish pad idle through reset, FIFO prime and stop with the
  [uniform procedure](../../uniform-logic-qualification.md). A new routed
  build must verify awake logic, gate, PGOOD pull, PG=0, ENABLE=0x20,
  and inactive OE, PWRUP and VCOM before/after each frame. Keep GMODE
  and SPV inactive for row-only tests. Separate vertical authorization
  and supervisor required before SPV transitions. Verify ordered recovery,
  physical GPIO0 release and final digital shutdown. Stop on any mismatch.
* Start with asymmetric 1/2 rows, then 24/48/720. Repeat identical inputs
  rotating PCNT lanes, retaining CL and SPH references. Count CKV and
  LE independently. Compare each block, full frame and session. A 24-row
  block has 8064 clocks, below signed saturation. For long uniform chains
  use #71's exact accumulator with its gap rejection. Snapshot before
  start, between blocks and after stop. Reject extra edges or ambiguous
  wraps. Sample GPIO levels and register progress during filler, inspect
  final EOF address, error bits, TX idle and stopped state. Separate
  GPIO0 pull-up release from scan counts. SPV is on the expander, so
  verify latch and input around transitions. No direct PCNT route.
* On host and detached fixtures inject late refill, premature idle,
  missing EOF, descriptor failure, stopped clock, stuck TX, control loss,
  I2C failure and cleanup failure. Confirm first error plus cleanup,
  no next launch and no return of pending storage. Never fabricate bad DMA
  addresses or inject faults on powered glass. Host budget and poll tests
  cover individual predicates, not live integrated fault injection.

PCNT cannot prove pulse widths, data order from equal totals, pad skew,
setup/hold, FIFO drain timing, analog rails or exposure. No scope or
analyzer is available. The [timing gates](../../panel-timing.md) remain.
