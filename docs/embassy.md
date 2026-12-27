# Embassy compatibility example (issue #88, step 1)

Before flashing, apply the [mandatory layout check](testing.md#testing-and-hardware-validation).
Historical commands that omit the partition table can destroy settings.

Date: 2026-12-21. This is an opt-in demonstration that esp-hal 1.3.0 and the
existing synchronous BSP driver work under a supported Embassy runtime. The
later step-3 async display API is runtime-independent and uses Embassy only
through the thin example adapter; see [async-display.md](async-display.md).
The BSP core, blocking demo and host tests do not depend on Embassy.

## Pinned compatibility stack

The exact target pins in `Cargo.toml` are:

| Crate | Version | Role |
| --- | --- | --- |
| esp-hal | `=1.3.0` | Existing board HAL, timer base, I2S/DMA, GPIO and IRQ dispatcher |
| esp-bootloader-esp-idf | `=0.7.0` | Existing ordinary/diagnostics app descriptor |
| esp-rtos | `=0.5.0` (`esp32`, `embassy`) | Single-core scheduler, context switching and 1 MHz embassy-time driver |
| embassy-executor | `=0.10.0` | Task storage, spawner and `#[task]`/`#[embassy_executor::task]` |
| embassy-time | `=0.5.2` (`tick-hz-1_000_000`) | Async `Timer`, `Instant` and `Duration` on the esp-rtos time driver |

esp-rtos 0.5.0 depends on `esp-hal ~1.3.0` and registers the
`embassy-time-driver` implementation itself (`tick-hz-1_000_000`), using the
HAL `Instant` (TIMG0 LACT) for `now()` and a TIMG general-purpose timer alarm
for wakeups. Do **not** enable an embassy-executor `arch-*`/platform feature:
esp-rtos supplies its own thread-mode `esp_rtos::embassy::Executor` used by
`#[esp_hal::main] async fn main(spawner: Spawner)`. No local HAL patch, heap
allocator or `esp-rtos/alloc` feature is used.

The feature is `embassy`:

```toml
embassy = ["demo", "dep:embassy-executor", "dep:embassy-time", "dep:esp-rtos"]
```

Enabling `embassy` enables the target library and optional runtime crates; the
default feature set and the blocking/diagnostics examples remain
runtime-independent.

## Startup and resource ownership

The example boots inert (`no automatic panel refresh`) and starts the runtime
before mapping PSRAM:

```rust
let p = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
// RTC WDT: 30 s Stage0 ResetSystem, fed only at idle command boundaries.
let mut rtc = Rtc::new(p.RTC_TIMER);
// ... configure/enable RTC WDT ...
// TIMG0 LACT is left untouched for esp_hal::time::Instant.
// TIMG1 timer0 is the esp-rtos scheduler/time-driver alarm (single core).
let timg1 = TimerGroup::new(p.TIMG1);
esp_rtos::start(timg1.timer0);
// ... BSP initialize, PSRAM Normal 40 MHz single-core, spawn heartbeat task ...
```

| Resource | Owner in the Embassy example | Notes |
| --- | --- | --- |
| TIMG0 / LACT | esp-hal `Instant` | Never create `TimerGroup::new(TIMG0)`: its peripheral reset would clear LACT and break the monotonic clock used by the BSP. |
| TIMG1 timer0 | `esp-rtos` scheduler/time driver | Created once before PSRAM/APP-core start; the timer alarm is a HAL priority-1 interrupt. `timer1` and the TIMG1 watchdog are not used. |
| TIMG1 WDT stage 0 + level-4 CPU interrupt 24 | esp-hal 1.3.0 cache-livelock workaround | PSRAM is mapped, but the example never starts the APP core, so the workaround remains dormant (single-core only). Do not use the TIMG1 watchdog. Multicore interaction with the TIMG1 timer claim is #103 multicore qualification and is not qualified here. |
| RTC WDT | Application/demo reset supervisor | 30 s `Stage0` `ResetSystem`; fed only at idle command boundaries, never inside refresh, the heartbeat task or panic handler. A reset is not proof of panel power-down. |
| FROM_CPU_INTR0 / FROM_CPU_INTR1 | esp-hal IPC / esp-rtos context switching | Reserved on Xtensa by esp-hal 1.3.0. The example uses only the thread-mode executor; do not enable an embassy-executor arch feature or construct an `InterruptExecutor` on these interrupts. |
| GPIO34 / IO_MUX + shared GPIO dispatcher | BSP (optional tokens supplied) | One HAL GPIO handler at priority 1 (CPU interrupt 1); the TIMG1 timer0 tick also uses the HAL priority-1 dispatcher. The cache workaround uses level-4 interrupt 24 and is untouched. |
| CPU_CTRL / PSRAM | Application | Single ProCpu; APP core is never started. PSRAM `Normal` 40 MHz single-core keeps the validated 4 MiB mapping (`LowHigh` is the esp-hal 1.3.0 default and exposes only 2 MiB on the PRO core). |
| I2C0 / expander / PMIC / I2S1 + DMA_I2S1 / display pads | BSP | Unchanged from the blocking driver. |
| Heap | None | No allocator is installed; the example uses caller-owned PSRAM for the framebuffer and static storage for the heartbeat counters/executor. |

## Example behavior

`examples/embassy_demo.rs` supplies the optional IRQ tokens (normal simple IRQ
scan policy) and uses the unchanged synchronous `Display::refresh` /
`refresh_profiled` / `explicit_logic_check` / `explicit_pgood_fixture`
methods.

- Boot performs inert preflight/standby verification (`Initialize: Ok;
  state=Idle`), PSRAM `Normal` setup and `0x55`/`0xaa` probes, then spawns an
  independent `heartbeat` task on the same single-core thread-mode executor.
- The heartbeat task waits on `embassy_time::Timer` every 100 ms, records its
  interval and maximum scheduling lateness in static `AtomicU32` counters, and
  never touches I2C, the board, the watchdog or serial I/O.
- The main task polls UART0 (115200 baud) every 10 ms using `Timer::after`, so
  the executor yields to the heartbeat task while idle. It prints a
  `HEARTBEAT count/last_interval_us/max_late_us` line once per second, and
  `STATS` prints it on demand.
- A synchronous refresh blocks the executor's only task thread for the full
  blocking interval (approximately 2.3 s total, about 1.5 s scan on the normal
  IRQ path). An `async fn` around that call does not provide concurrency during
  scan: the independent heartbeat task cannot run until `refresh` returns.
  Pattern drawing in the demo is application work and also blocks the task
  (about 1 s); before each measured operation the example yields for 120 ms so
  the heartbeat task observes the draw work and starts a fresh period. After
  each operation returns, it yields for 50 ms so the heartbeat task records the
  blocking gap; the printed `last_interval_us` is the elapsed time since the
  previous heartbeat (including up to one 100 ms period phase offset) and the
  refresh/check elapsed time is reported separately. Scanline/DMA refill, link
  handoff, SPV/CKV transitions and the IRQ/sticky checkpoints remain
  synchronous and unchanged; there are no await points inside the scan engine.

### Commands

Exact complete lines; commands are rejected unless the board is Idle.

| Command | Build | Action |
| --- | --- | --- |
| `STATUS` | both | Print board state and current heartbeat counters |
| `STATS` | both | Print heartbeat count, last interval and maximum lateness |
| `RECOVER` | both | Explicit checked containment without rearming |
| `ARM REFRESH NORMAL` / `ARM REFRESH INVERT` | both | Draw the native chart/inverse and run one blocking `Display::refresh` |
| `ARM PROFILED NORMAL` / `ARM PROFILED INVERT` | `embassy,diagnostics` | Same refresh via `refresh_profiled`; prints profile, cycle margins, supervision and transactions |
| `ARM LOGIC NORMAL` / `ARM LOGIC INVERT` | `embassy,diagnostics` | Panel-off routed logic-only check (terminal Faulted) |
| `ARM PGOOD FIXTURE` | `embassy,diagnostics`, IRQ tokens | Panel-off P1.7/GPIO34 fixture plus logic-only transport abort (terminal Faulted) |

`ARM PGOOD FIXTURE` and the logic checks are panel-off (no bias/OE/GMODE/SPV).
Refresh commands authorize one power cycle. Commands queued while a blocking
refresh is running are discarded.

## Build and flash

```sh
. "$HOME/export-esp.sh"
# Ordinary Embassy compatibility build
cargo +esp build --release --example embassy_demo --features embassy \
  --target xtensa-esp32-none-elf -Zbuild-std=core
# Diagnostics build for panel-off logic checks and profiled refreshes
cargo +esp build --release --example embassy_demo --features embassy,diagnostics \
  --target xtensa-esp32-none-elf -Zbuild-std=core
espflash flash --partition-table crates/config-storage/partitions-4m.csv --chip esp32 --port /dev/ttyUSB0 \
  target/xtensa-esp32-none-elf/release/examples/embassy_demo
```

Host checks such as `cargo clippy --all-targets`, `cargo test` and the existing
`demo`/diagnostics target builds remain unchanged. CI additionally builds both
Embassy example configurations on the exact pinned stack.

## Staged validation

1. Flash the `embassy,diagnostics` ELF. On a fresh boot confirm the ownership
   lines, `Initialize: Ok(()); state=Idle`, 4 MiB PSRAM `Normal`, both probes,
   heartbeat task running and periodic heartbeat lines while idle. Send
   `STATS` and confirm the count advances and lateness stays small.
2. With the panel unpowered, run `ARM LOGIC NORMAL` on a fresh boot and
   `ARM LOGIC INVERT` on another fresh boot. Require `Ok(...)`/Faulted,
   expected pad masks `0x02/0x02/0x0a/0x0a/0x02/0x02`, 30 blocks, positive
   margins and heartbeat progress resuming after the blocking check. Run
   `ARM PGOOD FIXTURE` on a fresh boot and require the same restoration and
   transport-abort evidence as the blocking diagnostics procedure.
3. Separately authorized powered stage: on a fresh boot run
   `ARM PROFILED NORMAL` -> `ARM PROFILED INVERT` -> `ARM PROFILED NORMAL`
   (with `STATUS` between) and/or the ordinary `ARM REFRESH` commands. Record
   refresh time, scan/power-up/shutdown groups, transaction counts, supervision
   event/checkpoint counts, producer refill/margin/late/handoff margins and the
   heartbeat blocking gap/lateness. Require `Ok`, verified digital shutdown,
   Idle, no fault/event and no unexplained regression from the blocking demo
   baseline. Stop on any fault, margin anomaly or uncertain shutdown; do not
   retry without a fresh boot and authorization.
4. Record exact source/ELF/lock hashes, commands, serial output, measurements
   and limitations in the evidence record. Device evidence for the current
   commit is in [Embassy compatibility evidence](evidence/embassy-compat/README.md).

## Async display example

`examples/embassy_async_demo.rs` uses the runtime-independent async display API on the same esp-rtos runtime, with a thin `DisplayWait` implementation over `embassy_time::Timer` (plus synchronous `Delay` for the short logic-enable waits) and `SystemClock`. It keeps inert startup and explicit `ARM REFRESH` commands, transfers framebuffer ownership through the worker, awaits `Ready`/`Fault`, and reports per-phase wait counts/requested CPU-wait milliseconds/maximum lateness plus heartbeat progress. See [async-display.md](async-display.md).

## Limits

This example demonstrates single-core runtime compatibility with the unchanged
synchronous scan engine; the separate [async display API](async-display.md)
and resumable lifecycle cover qualified ramp/shutdown awaits and cancellation,
while background scan execution remains #90 and is not provided. It does not
qualify multicore, Wi-Fi, interrupt coexistence, analog rails or optical
output. A heartbeat task on the same executor cannot run during a synchronous
scan; the measured blocking interval is expected to be visible in its lateness.
Initialization and short logic-enable waits remain synchronous in the async
example as well.
