# Embassy compatibility example evidence (issue #88, step 1)

Date: 2026-12-21. Branch base: `docs/100-rwdt-expiration` (PR #101,
`2716fb8`). Implementation source commit:
`5b424cc918fe12e0bcee4245433bebcdad77695c`. This record covers the pinned
compatibility stack, local builds, ELF audit and staged single-core device
checks. Board: Inkplate 5 Gen 2, ESP32 revision v3.1, 40 MHz crystal, 4 MB
flash, MAC `d0:ef:76:05:69:98`, CH340 on `/dev/ttyUSB0`
(see [board info](../esp-hal-1.3-migration/device-board-info.txt)). The
original stock full-flash backup from the #100 investigation remains
`07815530bb9d5de63a516a61350db8b54a79abdf113dd0e1cb6c3196fac5b6a9`
([#100 backup](../esp-hal-1.3-migration/device-backup.sha256)). No new
visual observation or optical/analog qualification is claimed for these
ELFs; the #100 visual acceptance remains scoped to its tested source/ELF.

## Dependency resolution and compatibility

The `embassy` feature is opt-in and adds three exact target dependencies
while leaving the default BSP, blocking demo, diagnostics and host tests
runtime-independent:

| Component | Resolved | Identity |
| --- | --- | --- |
| esp-hal | 1.3.0 | crates.io checksum `e4674fd3…f88f` (unchanged) |
| esp-bootloader-esp-idf | 0.7.0 | crates.io checksum `5ab29fba…3ab2` (unchanged) |
| esp32 PAC | 0.43.0 | crates.io checksum `72ddbdc2…31b8` (unchanged) |
| esp-sync | 0.4.0 | crates.io checksum `f0ad3b5b…663d` (unchanged) |
| esp-rtos | 0.5.0 (`esp32`, `embassy`) | crates.io checksum `80b5f19329207f8380c5de01abd80a3d29d4a2219500c93d44c8283d01127d59` |
| embassy-executor | 0.10.0 | crates.io checksum `5d0d3b15c9d7dc4fec1d8cb77112472fb008b3b28c51ad23838d83587a6d2f1e` |
| embassy-executor-macros | 0.8.0 | crates.io checksum `d11a246f53de5f97a387f40ac24726817cd0b6f833e7603baac784f29d6ff276` |
| embassy-time | 0.5.2 (`tick-hz-1_000_000`) | crates.io checksum `1652ffc1adabf45158c1d03766cce56726ec9b39c869c06df4d4f46cf7192595` |
| embassy-time-driver | 0.2.3 | crates.io checksum `8e63151c2a3f1f2a4e632de8e96430681b4cac6c4ed45dfcc47a2329a8829916` |
| embassy-time-queue-utils | 0.3.2 | crates.io checksum `168297bf80aaf114b3c9ad589bf38b01b3009b9af7f97cd18086c5bbf96f5693` |
| Cargo.lock | archived here | SHA-256 `408a8ec1cabb8921ec827b291dc5fcb1e2b0082c29995a5abfbf7cb5f1ae28d7` |

Toolchains: rustc/cargo `+esp` 1.100.0-nightly (`860c29730 2026-11-16`),
stable 1.100.1 (`20ddd0171 2026-11-25`), espflash 4.7.0. No local HAL or
runtime patch is used.

`esp-rtos` 0.5.0 depends on `esp-hal ~1.3.0`, `embassy-executor 0.10`,
`embassy-time-driver 0.2` with `tick-hz-1_000_000`, and
`embassy-time-queue-utils 0.3`; it registers the embassy-time driver itself
(`timer/embassy.rs`) and supplies `esp_rtos::embassy::Executor`, which
`#[esp_hal::main] async fn main(spawner: Spawner)` uses. No embassy-executor
`arch-*`/platform feature and no `esp-rtos/alloc` or heap allocator is
enabled. `cargo tree --features embassy --target xtensa-esp32-none-elf -e
features` is in [cargo-tree-features.txt](cargo-tree-features.txt).

### Startup and ownership decisions

The startup path was verified against the resolved sources and the running
device:

```rust
let p = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
// RTC WDT: 30 s Stage0 ResetSystem; fed only at idle command boundaries.
let mut rtc = Rtc::new(p.RTC_TIMER);
// ... configure/enable ...
let timg1 = TimerGroup::new(p.TIMG1);
esp_rtos::start(timg1.timer0);
```

- **TIMG0/LACT left to esp-hal.** On classic ESP32, `Instant` reads TIMG0's
  LACT counter. `TimerGroup::new(TIMG0)` resets the TIMG0 peripheral, which
  would clear LACT; the example therefore uses TIMG1 timer0 instead of the
  upstream doc's TIMG0 example. TIMG0/LACT is preserved for the HAL and the
  BSP's timing/monotonic checks.
- **TIMG1 timer0 is the esp-rtos alarm.** It is created once before PSRAM
  mapping/APP-core start and handed to `esp_rtos::start`. Its HAL priority-1
  timer tick shares the HAL level-1 dispatcher with the optional GPIO34
  IRQ handler; `timer1` and the TIMG1 watchdog are not used.
- **TIMG1 WDT/level-4 interrupt 24 remains the HAL workaround resource.**
  PSRAM is mapped in `Normal` 40 MHz single-core mode, but the APP core is
  never started, so the cache-livelock workaround is linked and dormant.
  Multicore interaction between the TIMG1 timer0 claim and the workaround is
  #89 stage-2 work and is not qualified here.
- **RTC WDT is the independent reset supervisor.** It uses the same 30 s
  `Stage0` `ResetSystem` configuration as the blocking demo, fed only at
  idle command boundaries and never inside refresh or the heartbeat task.
- **FROM_CPU_INTR0/1 remain HAL IPC/esp-rtos context-switch resources.**
  esp-hal 1.3.0 sets `context_switch_source="ipc"` on ESP32 and reserves
  these interrupts; esp-rtos switches through the HAL implementation. The
  example uses only the single-core thread-mode executor and never
  constructs an interrupt-mode executor (which would also use esp-rtos's
  `FROM_CPU_INTR0..3` pender contexts).
- **Single-core ProCpu, PSRAM Normal.** The example never starts the APP
  core and keeps `PsramVaddrMode::Normal` so both cores map the full 4 MiB
  window (the esp-hal 1.3.0 default `LowHigh` exposes only the 2 MiB PRO
  window).
- **No heap, no runtime in the BSP core.** The heartbeat counters are static
  `AtomicU32`s, the executor tasks are statically stored, and the
  framebuffer remains caller-owned PSRAM.

## Local host and target checks

All commands were run from implementation tree `5b424cc`:

```text
cargo fmt --check                                                    pass
cargo clippy --all-targets -- -D warnings                            pass
cargo clippy --lib --tests --features diagnostics -- -D warnings     pass
cargo test                                                           153 library + 8 integration
cargo test --lib --tests --features diagnostics                      153 library + 8 integration
cargo +esp check --lib --features esp32 --target xtensa-esp32-none-elf -Zbuild-std=core   pass
cargo +esp build --release --example demo --features demo ...         pass
cargo +esp build --release --example demo --features diagnostics ...  pass
cargo +esp build --release --example embassy_demo --features embassy ...              pass
cargo +esp build --release --example embassy_demo --features embassy,diagnostics ...  pass
```

No new host tests were added in this step: it changes dependencies, adds an
example and documents the runtime boundary, not pure BSP logic. Test counts
remain 153 library + 8 integration (161 per feature run).

## Exact ELF identities and audit

| Artifact | SHA-256 | Flash app size | text | data | bss | `.rwtext` |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| ordinary Embassy (`--features embassy`) | `b6ebb9a89307168fb9a69280495147105654c4f13a2a405f634f7bc72e92fc5d` | 176,240 B | 133,187 | 3,516 | 193,344 | 0x36e8 |
| diagnostics Embassy (`--features embassy,diagnostics`) | `e69915230187eefec1708a72bfd3c9eec062c6ec6be98db0c1a5fc500fe81bef` | 215,872 B | 178,639 | 3,804 | 193,056 | 0x36e8 |

The diagnostics ELF grew in `.rwtext` from #100's 0x2b18 to 0x36e8 due to
the linked runtime/time-driver code; `.text` is 0x24af3. The full section
and symbol audit for both ELFs is in [elf-audit.txt](elf-audit.txt). Key
diagnostics addresses:

```text
400807f0  __naked_level_4_interrupt          .rwtext
40080b98  __default_naked_level_4_interrupt  .rwtext
40082c94  esp_rtos::timer::timer_tick_handler .rwtext
40083380  __pender                            .rwtext
40083428  transport::registers::now_us        .rwtext
40083738  explicit::stream::fill              .rwtext
400837b4  WordKernel::fill                    .rwtext
4008389c  pgood_gpio_interrupt                .rwtext
3ffb0668  cache_livelock STATE / SAVED / STARTED in internal .data/.bss
400e78a4  cache_livelock::try_start            .text (startup path only)
```

All scan-critical BSP paths and the esp-rtos timer handler/pender remain in
internal `.rwtext`; the cache-livelock handler is linked and dormant as in
#100. No BSP or example code registers TIMG1's watchdog or claims HAL IPC.

## Device verification

The board was flashed via `espflash` and reset to a fresh boot before each
stage. Host serial capture used a raw 115200 termios reader with
host-monotonic timestamps; `espflash reset --after hard-reset` reset the
target while capture was open. Logs are the exact captured serial output.
No panel power was requested in the boot/logic/fixture stages; the powered
stages are documented separately below.

### Panel-off staged checks (diagnostics ELF `e6991523…`)

- **Inert boot and heartbeat** ([device-boot-diag.log](device-boot-diag.log)):
  ownership lines, `Initialize: Ok(()); state=Idle`, 4,194,304-byte PSRAM
  `Normal` 40 MHz, both 460,800-byte probes `APP=false`, then heartbeat task
  and command list. Idle heartbeat intervals are 100,025–100,026 us with
  `max_late_us=32`; `STATS` increments the count while idle.
- **Logic NORMAL** ([device-logic-normal.log](device-logic-normal.log)):
  `Ok(ExplicitLogicReport { idle_pads: 2, begin_pads: 2, vertical_pads: 10,
  handover_pads: 10, rows_pads: 2, second_begin_pads: 2, blocks: 30,
  max_refill_us: 1629, min_margin_us: 210, max_late_us: 1, max_handoff_us:
  184 })`, 680,134 us, terminal `Faulted`. Heartbeat after the blocking
  check: `delta=1 last_interval_us=700052` (check + phase offset; max_late
  1,041,572 includes the ~1 s pattern draw).
- **Logic INVERT** ([device-logic-invert.log](device-logic-invert.log)):
  same pad masks/30 blocks, `max_refill_us: 1628, min_margin_us: 209,
  max_late_us: 1, max_handoff_us: 182`, 680,136 us, terminal `Faulted`;
  heartbeat `last_interval_us=700054`, `delta=1`.
- **P1.7/GPIO34 fixture** ([device-fixture.log](device-fixture.log)):
  `Ok(PgoodFixtureReport { low_status_before: [0, 128], low_input: [0, 4],
  low_status_after: [0, 0], low_sticky_retained: 1,
  low_edge_to_observe_cycles: Some(41665), low_select_to_ack_us: 892,
  high_status_before: [0, 128], high_input: [0, 132], high_status_after:
  [0, 0], high_sticky_retained: 1, high_edge_to_observe_cycles:
  Some(32665), high_select_to_ack_us: 823, disarm_active_high: true,
  disarm_active_sticky: 1, disarm_post_high: true, disarm_post_sticky: 1,
  line_arm_us: 79, line_disarm_us: 26, transport_aborted: true,
  transport_event_observed: true, cleanup_verified: true })`, 618,073 us,
  terminal `Faulted`; heartbeat `last_interval_us=637969`, `delta=1`.

The logic-only margins are lower than #100's 1,588/252–254 us (here
1,628–1,629/209–210 us), while `max_late_us` stays 1 us and no fault/event
occurs. The example's 100 ms heartbeat timer generates a TIMG1 timer0
priority-1 tick during the blocking check; it preempts the producer once in
the same block on both fresh boots. This is an explained runtime load, not a
check reduction: guards, waveform and timing sequence are unchanged and the
powered normal path below retains its margin. No `ProducerLate` occurred.

### Powered diagnostics sequence (fresh boot, ELF `e6991523…`)

[device-powered-diag.log](device-powered-diag.log) records
`ARM PROFILED NORMAL` -> `STATUS` -> `ARM PROFILED INVERT` -> `STATUS` ->
`ARM PROFILED NORMAL` -> `STATUS` on one boot. All three returned
`Refresh: Ok(())`, `Digital shutdown verified`, terminal `Idle`, `valid=true`,
zero supervision events, no fault and no automatic retry.

| Run | Serial (us) | Profile total | Power-up | Scan | Shutdown | I2C | Max refill | Min margin | Max late | Max handoff | Last heartbeat interval |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| NORMAL | 2,284,262 | 2,284,169 | 93,094 | 1,491,520 | 699,555 | 1,071 | 1,588 | 251 | 1 | 183 | 2,304,169 |
| INVERT | 2,284,355 | 2,284,263 | 93,172 | 1,491,532 | 699,559 | 1,071 | 1,588 | 251 | 1 | 183 | 2,304,260 |
| NORMAL repeat | 2,284,374 | 2,284,281 | 93,182 | 1,491,540 | 699,559 | 1,071 | 1,588 | 251 | 1 | 183 | 2,304,280 |

All runs reported `mode_irq: true, simple_scan: true, arm_successes: 1,
disarms: 1, checkpoints: 9, input_checks: 0, line_checks: 47,938, events: 0`
and `TransactionProfile` total 1,071 (`power_up: 536, arm: 27, rail_before:
0, setup: 116, spv: 116, rows: 0, settle: 0, rail_after: 24, disarm: 15,
shutdown: 395`; arm/disarm 4,107–4,113/2,064 us). Frame groups: uniform 49
frames, image 9 frames, 58 total, 319 blocks; `elapsed_us` 1,491,515–1,491,535.

Compared with #100's diagnostics IRQ runs (serial 2,284,538–2,291,737;
scan 1,491,776–1,491,810; max refill 1,591; min margin 248–249; I2C
1,071–1,087; shutdown 395–411; events 0; checkpoints 9), these Embassy-runtime
runs are equal or slightly faster and preserve all checks/transaction shapes.
The heartbeat task resumes immediately after each refresh: `delta=1` and
`last_interval_us` 2,304,169–2,304,280 us (the blocking interval includes up
to one 100 ms period phase offset), while the internal scan phase is
1,491.5 ms and total blocking refresh is 2,284.3–2,284.4 ms. The preceding
`previous_max_late` of 1,043,658 us shows the synchronous pattern-draw block;
the periodic heartbeat cannot run during either blocking interval.

### Powered ordinary sequence (fresh boot, ELF `b6ebb9a8…`)

[device-powered-ordinary.log](device-powered-ordinary.log) records
`STATUS` -> `ARM REFRESH NORMAL` -> `STATUS` -> `ARM REFRESH INVERT` ->
`STATUS` -> `ARM REFRESH NORMAL` -> `STATUS` on one boot:

| Run | Serial (us) | Heartbeat last interval (us) | State |
| --- | ---: | ---: | --- |
| NORMAL | 2,279,758 | 2,299,662 | Ok / verified shutdown / Idle |
| INVERT | 2,286,993 | 2,306,895 | Ok / verified shutdown / Idle |
| NORMAL repeat | 2,279,840 | 2,299,742 | Ok / verified shutdown / Idle |

Idle heartbeat intervals remain 100,025–100,026 us with `max_late_us=32`;
after refresh the heartbeat maximum lateness is 2,199,662–2,206,895 us
(cumulative; the draw block was 1,063,615 us first). These ordinary times are
similar to or slightly below #100's 2,286,422 / 2,286,480 / 2,293,597 us.

## Scope, decisions and remaining limits

- This step demonstrates single-core runtime compatibility with the unchanged
  synchronous scan engine and existing blocking API. The core BSP and default
  feature set remain runtime-independent/no_std/allocation-free; no await
  points, callbacks or cancellation logic were added to the scan or power
  lifecycle.
- A synchronous refresh blocks the only task thread for ~2.28–2.29 s total
  (~1.49 s scan) and a logic check for ~0.68 s; the heartbeat's measured
  blocking interval confirms that an `async fn` alone adds no scan
  concurrency. No CPU time is made available during scan in this step; the
  later #88 steps add resumable shutdown waits and the cancellation-safe async
  API (with #90 owning scan concurrency).
- Pattern drawing is application-side synchronous work (~1.0 s) and blocks
  the same executor task; the example yields explicitly before/after measured
  operations so the blocking interval is attributable.
- The TIMG1 timer0 claim and dormant cache-livelock workaround are single-core
  only; multicore activation, APP-core startup, dual-core stress, Wi-Fi/
  interrupt coexistence, deep sleep, flash/cache-off behavior and analog/
  optical measurements remain unverified. No new visual observation is
  claimed for these ELFs.
- Exact-head CI and a completed independent Codex review on the final PR head
  remain merge gates (this evidence update is docs-only; the implementation
  source is `5b424cc`).
