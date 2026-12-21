# Issue #89 stage 1 — esp-hal 1.3.0 migration evidence

Date: 2026-12-20. Branch base: merged PR #99, `e0bc78f` on `main`.
This record covers the dependency migration, watchdog/interrupt ownership,
host/target/ELF verification, the staged panel-off/logic-only checks, and the
separately authorized single-core powered A/B plus ordinary normal/invert
checks. **Operator visual acceptance is recorded below; multicore activation
is not.** Implementation source commit:
`f2b32e7be68f533001af8e16777f3955a8b42406`; the ELF below was built from that
tree. This evidence update is a docs-only follow-up, so exact-head CI and
review must be repeated on the final PR head. The ELF/lock hashes below are
the exact artifacts flashed and inspected for this stage.

## Dependency resolution

| Component | Resolved | Identity |
| --- | --- | --- |
| esp-hal | 1.3.0 | crates.io checksum `e4674fd3b84d1c4bc941ce78d18961aca1121f80de7b339de87929b40541f88f` |
| esp-bootloader-esp-idf | 0.7.0 | crates.io checksum `5ab29fbac6e381319df12f943869c98846be35face209e3cbac2cc1aa7333ab2` |
| esp32 PAC | 0.43.0 | crates.io checksum `72ddbdc27ce06bcd2898e3cd34d71bebe18aef6684f77cf72dd8cba222ed31b8` |
| esp-sync | 0.4.0 | crates.io checksum `f0ad3b5b0bddac18f240d78f25fcbafd0b44c4d1f6130a734e281fc69439663d` |
| Cargo.lock | archived here | SHA-256 `c9d299b2cd36054765467031d868bd03e9eb119747b9da7caf198ce0d5b26318` |

The manifest pins the top-level crates exactly (`=1.3.0`, `=0.7.0`) and the
BSP `esp32` feature enables `esp-hal/rt` explicitly. `cargo tree -e features`
shows esp-hal features `esp32`, `rt` and `unstable`; the PAC resolves to 0.43.0
from crates.io. No local HAL patch is used.

Toolchains: rustc/cargo `+esp` 1.100.0-nightly (`860c29730 2026-11-16`),
rustc/cargo stable 1.100.1 (`20ddd0171 2026-11-25`), espflash 4.7.0.
Raw resolution and symbol output: [cargo-tree-features.txt](cargo-tree-features.txt)
and [elf-audit.txt](elf-audit.txt).

### Upstream WDT-3.15 workaround present

esp-hal 1.3.0 contains [PR #6821](https://github.com/esp-rs/esp-hal/pull/6821)
(merged `64e3ec65`; release commit `7d67ff7`). In the downloaded crate:

- `esp_config.yml` defines `cache-livelock-workaround`, default `true` on
  `esp32`.
- `src/soc/esp32/cache_livelock.rs` sets TIMG1 watchdog stage 0 to 20 ms,
  level interrupt, maps `TG1_WDT_LEVEL` to level-4 CPU interrupt 24 on both
  cores, and implements the assembly handler used above the level-3
  critical-section mask.
- Activation requires PSRAM mapped **and** the APP core running. The
  single-core demo never starts the APP core, so the code is linked but
  dormant in this stage.

### PSRAM mapping behaviour change

esp-hal 1.3.0 changed the classic-ESP32 `PsramVaddrMode` default from `Normal`
to `LowHigh` (upstream #6682). With the default, the first flashed build
reported only `PSRAM capacity: 2097152` bytes: in `LowHigh` the PRO core sees
the low 2 MiB window, so the HAL's 4 MiB auto-detection probe on the PRO core
stops at 2 MiB. The single-core baseline requires `Normal`, where both cores
map the full 4 MiB window. The demo now selects
`PsramConfig { psram_vaddr_mode: PsramVaddrMode::Normal, ..Default::default() }`
explicitly; the reflashed build reports 4,194,304 bytes and both 460,800-byte
probes pass. The default-LowHigh boot log is retained as
[device-boot-default-lowhigh.log](device-boot-default-lowhigh.log), and the
corrected boot as [device-status.log](device-status.log). This is a dependency
default change, not a PSRAM size loss.

## Ownership change

The demo previously used `TimerGroup::new(p.TIMG1).wdt` as a 30 s outer
watchdog. That directly conflicts with the HAL workaround once PSRAM and the
APP core are both active. The demo now uses the independent RTC WDT:

- `Rtc::new(p.RTC_TIMER)` -> `rwdt.set_timeout(Stage0, 30 s)` ->
  `enable()` -> feed only at idle command boundaries.
- Stage 0 is `ResetSystem`; it resets the internal main system/PMU/RTC
  peripherals and does not deassert external panel power.
- TIMG0 remains the LACT monotonic timer. TIMG1 is left to the HAL.
- `src/resources.rs` now documents the boundary and its compile probe proves
  `TIMG0`, `RTC_TIMER` and `CPU_CTRL` stay outside `BoardResources`.

| Resource | Owner in this stage |
| --- | --- |
| TIMG0 / LACT | HAL `Instant`; not claimed by BSP/demo |
| TIMG1 WDT stage 0 + level-4 CPU int 24 | esp-hal workaround; dormant single-core, active only with PSRAM + APP core |
| RTC WDT | demo/application reset supervisor |
| GPIO34 / IO_MUX + shared GPIO dispatcher | BSP only when optional IRQ tokens are supplied |
| CPU_CTRL / PSRAM | application | Demo explicitly selects `PsramVaddrMode::Normal`; the HAL default in 1.3.0 is `LowHigh`. |
| I2C0 / expander / PMIC | BSP |
| I2S1 + DMA_I2S1 + display pads | BSP |

## Local verification

All commands were run from the implementation tree. Host results:

```text
cargo fmt --check                                      pass
cargo clippy --all-targets -- -D warnings              pass
cargo clippy --lib --tests --features diagnostics       pass
cargo test                                             153 library + 8 integration
cargo test --lib --tests --features diagnostics        153 library + 8 integration
```

Target results:

```text
cargo +esp check --lib --features esp32 ...            pass
cargo +esp build --release --example demo --features demo ...          pass
cargo +esp build --release --example demo --features diagnostics ...   pass
```

No new host tests were added; the migration changes dependency resolution,
the demo's reset supervisor and documentation, not pure BSP logic. Test counts
therefore remain 153 library + 8 integration (161 per feature run).

## Exact ELF identities and size deltas

| Artifact | SHA-256 | App size | text | data | bss | `.rwtext` |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| baseline `e0bc78f` diagnostics | `60f5f67cbce0f328f842acabd8d4cc68d44c31aafa0ab5284f28f695c957b1f4` | 213,072 | 171,805 | 2,064 | 194,544 | 0x27a0 |
| new diagnostics (flashed) | `2dd21be141119cac8c251440935688db57050ee256a1ae3149b46dc07c033470` | 209,216 | 168,427 | 2,392 | 194,472 | 0x2b18 |
| baseline `e0bc78f` ordinary | `c84efa1f50043e46d7014dd2ce6ff3410113de73b3f2de988d927cd5bdb6026c` | 174,048 | 126,957 | 1,724 | 194,884 | — |
| new ordinary | `d4d71723e536b5381be58951f8001aa7da786725a0b53d89b346a8493db4e6e6` | 170,304 | 123,703 | 2,052 | 194,812 | — |

Deltas (diagnostics): app -3,856 B; text -3,378 B; data +328 B; bss -72 B;
`.rwtext` +888 B (0x378). Ordinary: app -3,744 B; text -3,254 B; data +328 B;
bss -72 B. The text reduction comes from the 1.3.0 dependency/compiler
resolution; the IRAM section grows because the workaround handler and its
literal state are linked even when dormant.

## ELF audit

Commands used `xtensa-esp32-elf-nm`, `readelf` and `objdump` on the exact
diagnostics ELF above (also copied to `/tmp/inkplate-89/diag.elf`). Raw output
is in [elf-audit.txt](elf-audit.txt).

```text
40080400  sym_livelock_state        .rwtext
40080404  sym_livelock_saved        .rwtext
40080790  __naked_level_4_interrupt  .rwtext
40080b38  __default_naked_level_4_interrupt  .rwtext
400de90c  cache_livelock::try_start .text  (startup path, not the handler)
.rwtext range: 0x40080400 .. 0x40082f18
```

The disassembled level-4 handler contains only local `call0` targets
`0x40080b38` (default level-4 handler) and `0x400808d4`
(`.Lrestart_watchdog`); both are inside `.rwtext`. It uses `rfi 4`, no
windowed calls and no flash-resident callees. The handler's state is in
internal DRAM (`STATE`/`SAVED` at `0x3ffb0668`/`0x3ffb08f0`) and its literals
are in `.rwtext`.

Our own IRAM path remains in `.rwtext`:

| Symbol | Baseline `e0bc78f` | New |
| --- | ---: | ---: |
| `transport::registers::now_us` | 0x400825a8 | 0x400828c0 |
| `explicit::stream::fill` | 0x400828dc | 0x40082bd0 |
| `WordKernel::fill` | 0x40082958 | 0x40082c4c |
| `pgood_gpio_interrupt` | 0x40082a40 | 0x40082d34 |

The `fill`/`WordKernel`/GPIO-ISR gaps are unchanged (0x7c and 0xe8); the whole
group shifts by about 0x2f4. This is a measured layout change, not an
assumption of neutrality; the single-core device regression below is required
before relying on the recorded margins.

GPIO binding was checked in the resolved source: ESP32 `gpio/low_level/v1.rs`
binds `Interrupt::GPIO` through the HAL dispatcher. The BSP's `#[handler]` uses
the default priority 1, which
`interrupt/xtensa.rs::priority_to_cpu_interrupt` maps to CPU interrupt 1;
higher HAL priorities map to 19/23. It never uses the level-4 interrupts
24/25/28/30 owned by the workaround. The BSP still registers exactly one GPIO
handler and only when the optional `IO_MUX`/`GPIO34` tokens are supplied. No
BSP or demo code registers a TIMG1 WDT handler or writes TIMG1;
`esp_hal::init` disables both TIMG watchdogs before returning. The BSP and
demo contain no `critical_section::with` or interrupt-free calls, so the
level-3 mask change does not wrap any scan or power sequence.

## Device results — staged panel-off/logic-only

Board: Inkplate 5 Gen 2, ESP32 revision v3.1, 40 MHz crystal, 4 MB flash,
MAC `d0:ef:76:05:69:98`, CH340 on `/dev/ttyUSB0`
([device-board-info.txt](device-board-info.txt)). Before flashing, the full
4 MB flash was read in 1 MiB chunks and assembled:
`/tmp/inkplate-89/flash-before.bin`, SHA-256
`07815530bb9d5de63a516a61350db8b54a79abdf113dd0e1cb6c3196fac5b6a9`
([device-backup.sha256](device-backup.sha256)). The original stock backup
`/tmp/inkplate-b4c27ce/original-flash.bin` remains available. The flashed
diagnostics ELF is `2dd21be1…` above, app 209,216 B
([device-flash.log](device-flash.log)).

Every run below used a fresh reset/boot and the `INIT IRQ` or `INIT POLLED`
selection before initialization. No command requested bias, HV, OE, GMODE or
SPV.

1. **Boot/status** ([device-status.log](device-status.log)): RTC-watchdog
   boot line, `Initialize: Ok(()); state=Idle`, 4 MiB PSRAM Normal 40 MHz
   single-core, both 460,800-byte probes `APP=false`, then `State: Idle`.
2. **Panel-off P1.7/GPIO34 fixture** ([device-fixture.log](device-fixture.log)):
   `Ok(PgoodFixtureReport { ... })` in 618,401 us, terminal `state=Faulted`.
   Low/high status before input `[0,128]`, input `[0,4]`/`[0,132]`, status
   after `[0,0]`, sticky retained 1; edge-to-observe CCOUNT
   43,613/32,665 cycles; select-to-ACK 923/843 us; disarm-active high/sticky
   1/1, post-high/sticky 1/1; arm/disarm 118/17 us; transport aborted and
   event observed; cleanup verified. No panel power was requested.
3. **Routed logic-only, IRQ selection**, fresh boot each:
   - NORMAL ([device-logic-normal-irq.log](device-logic-normal-irq.log)):
     masks `2/2/10/10/2/2`, 30 blocks, max refill 1,588 us, min margin
     252 us, max late 1 us, max handoff 193 us; 680,346 us; terminal
     `state=Faulted`.
   - INVERT ([device-logic-invert-irq.log](device-logic-invert-irq.log)):
     same masks/30 blocks, max refill 1,588 us, min margin 254 us, max late
     1 us, max handoff 194 us; 680,346 us; terminal `state=Faulted`.
4. **Routed logic-only, POLLED selection**, fresh boot
   ([device-logic-normal-polled.log](device-logic-normal-polled.log)):
   `Supervision selected: POLLED`; same masks/30 blocks, max refill 1,588 us,
   min margin 254 us, max late 1 us, max handoff 194 us; 678,189 us; terminal
   `state=Faulted`.

Compared with `#99` (`3e5b475` logic: max refill 1,637 us, min margin
238/239 us; `590b88d`: max refill 1,635 us, min margin 241 us, max late 1 us,
max handoff 184 us), this exact ELF improved refill/margin and added at most
10 us handoff. No panic, watchdog reset, unexpected event or reduced check
was observed. This is panel-off/logic-only evidence, not powered or optical
qualification.

## Powered results — separately authorized

The operator authorized the powered stage after the panel-off/logic checks.
Diagnostics runs used the flashed ELF `2dd21be1…`; the ordinary runs used the
ordinary ELF `d4d71723…` (app 170,304 B,
[device-flash-ordinary.log](device-flash-ordinary.log)). Every mutating
command was preceded by a fresh reset/boot. All nine powered refreshes
returned `Refresh: Ok`, `Digital shutdown verified` and board `Idle`.

`device-powered-polled.log` begins with two stale UART lines from the
preceding session; the reset boot immediately below them selects POLLED.

| Mode | Run | Serial (us) | Profile total | Power-up | Scan | Shutdown | I2C | Max refill | Min margin | Max late | Max handoff |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| POLLED | 1 | 2,509,053 | 2,508,945 | 86,370 | 1,722,107 | 700,468 | 2,642 | 1,591 | 250 | 1 | 194 |
| POLLED | 2 | 2,501,991 | 2,501,883 | 86,367 | 1,722,223 | 693,293 | 2,626 | 1,590 | 251 | 1 | 195 |
| POLLED | 3 | 2,501,977 | 2,501,869 | 86,372 | 1,722,204 | 693,293 | 2,626 | 1,590 | 251 | 1 | 195 |
| IRQ | 1 | 2,284,540 | 2,284,423 | 93,276 | 1,491,810 | 699,337 | 1,071 | 1,591 | 248 | 1 | 194 |
| IRQ | 2 | 2,291,737 | 2,291,620 | 93,315 | 1,491,792 | 706,513 | 1,087 | 1,591 | 248 | 1 | 194 |
| IRQ | 3 | 2,284,538 | 2,284,421 | 93,313 | 1,491,776 | 699,332 | 1,071 | 1,591 | 249 | 1 | 193 |

All IRQ runs reported `mode_irq: true, simple_scan: true, arm_successes: 1,
disarms: 1, checkpoints: 9, input_checks: 0, line_checks: 47,943/47,944,
events: 0`. Logs:
[POLLED](device-powered-polled.log), [IRQ](device-powered-irq.log).

Comparison with `#99` (`3e5b475` repeat): POLLED full -12,488 us and scan
-6,198 us; IRQ full -12,748 us and scan -6,505 us. The two repeat runs with
2,626/1,071 I2C transactions have exactly 16 fewer shutdown transactions
than the 2,642/1,087 runs: shutdown 393/411 → 377/395, consistent with one
fewer `discharge::wait` poll sample; setup/SPV/rail/disarm counts are
identical. Maximum margin is 248 us (IRQ) versus `#99` 255 us, still above
the earlier `a7e70e3` 248 us; max late stays 1 us and max handoff is
193-195 us versus 188 us. No `ProducerLate`, fault, event or reduced check
was observed.

Ordinary demo (normal IRQ path): `ARM REFRESH NORMAL` 2,286,422 us and
`ARM REFRESH INVERT` 2,286,480 us on one boot, then a fresh-boot
`ARM REFRESH NORMAL` repeat 2,293,597 us; all Ok/verified/Idle
([normal/invert](device-powered-ordinary.log),
[normal repeat](device-powered-ordinary-normal.log)).

The operator visually confirmed that the powered normal and inverted output
looks good on this board. This is visual acceptance of the tested images, not
a measured optical, analog-rail or pulse-width qualification.

## Remaining gates

1. Green exact-head CI and a completed independent Codex review on the final
   PR head after this evidence-only update. The implementation/ELF source
   commit is `f2b32e7`; that exact head passed both before this docs change.
2. Issue #89 stage 2: detached dual-core/shared-PSRAM activation and stress,
   periodic ISR/livelock latency measurement and support decision. No
   powered-panel fault injection, analog rail or pulse-width qualification is
   authorized.

## Limitations

- The workaround is **linked and configured** but dormant in these
  single-core runs. Runtime activation on both cores is issue #89 stage 2.
- Operator visual acceptance is not optical/analog measurement; Wi-Fi,
  deep-sleep, flash/cache-off, analog rails, pulse widths and application
  coexistence are not qualified by this stage.
- The device results cover one board and these exact ELFs; they do not
  establish release qualification.
