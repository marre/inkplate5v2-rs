# Demo firmware

Before flashing, apply the [mandatory layout check](testing.md#testing-and-hardware-validation).
Historical commands that omit the partition table can destroy settings.

The Cargo example `demo` is an application of the public BSP API. It uses one
460,800-byte packed Gray4 framebuffer in PSRAM; the BSP owns the fixed board
peripherals and persistent static internal DMA storage. No separate driver or
allocator is used.

## Build and flash

```sh
# Ordinary production demo (safe boot, two armed refresh commands)
cargo +esp build --release --example demo --features demo \
  --target xtensa-esp32-none-elf -Zbuild-std=core

# Diagnostics build adds routed logic-only and profiled refresh commands
cargo +esp build --release --example demo --features diagnostics \
  --target xtensa-esp32-none-elf -Zbuild-std=core
```

Confirm the original full-flash backup and ROM recovery, record the exact
commit/ELF/Cargo.lock, and obtain explicit operator authorization before any
powered stage. The example boots inert: no automatic refresh. It configures
an independent 30 s RTC watchdog (stage 0 `ResetSystem`), fed only at idle
command boundaries and immediately before a command, never during a blocking
refresh. TIMG1 is left to the HAL cache-livelock workaround, which takes it
when PSRAM is mapped and the APP core runs; the demo does not claim the TIMG1
watchdog. An RTC reset does not deassert external panel power or replace boot
containment.

UART0 runs at 115200 baud. In the diagnostics build, before initialization
the demo prints
`Select supervision before initialize: INIT POLLED | INIT IRQ | INIT SHADOW`
and accepts `INIT POLLED` (retained polling), `INIT IRQ` (normal supported
simple IRQ path via `initialize`; `INIT SIMPLE` is accepted as an alias) or
`INIT SHADOW` (archived diagnostics shadow comparison); if nothing is received
within 2,000 ms it defaults to normal IRQ. The ordinary demo always supplies
the IRQ tokens and therefore selects the normal simple IRQ path. Selection
happens once before any power-up; there is no live mode switch. Boot then
performs I2C preflight, retained-power containment/standby verification,
PSRAM `Normal` 40 MHz single-core setup and a 460,800-byte probe with masks
`0x55`/`0xaa`. The demo selects `PsramVaddrMode::Normal` explicitly because
esp-hal 1.3.0 otherwise defaults to `LowHigh`, whose PRO-core window is only
2 MiB. Boot prints
`Watchdog: RTC WDT 30 s stage0 ResetSystem; TIMG1 left to HAL cache-livelock workaround`
and `Initialize: Ok(()); state=Idle`; on preflight or PSRAM failure it refuses
commands.

## Commands

Exact complete lines; commands are rejected unless the board is Idle.

| Command | Build | Action |
| --- | --- | --- |
| `STATUS` | both | Print `State: Idle/Faulted` |
| `RECOVER` | both | Attempt checked containment without rearming; prints digital shutdown verification |
| `ARM REFRESH NORMAL` | both | Draw the normal native chart and perform one blocking full refresh via `Display::refresh` |
| `ARM REFRESH INVERT` | both | Draw its exact inverse and refresh |
| `ARM PROFILED NORMAL` | diagnostics | Same refresh via `Display::refresh_profiled`, printing profile groups and cycle margins |
| `ARM PROFILED INVERT` | diagnostics | Inverted profiled refresh |
| `ARM LOGIC NORMAL` | diagnostics | Routed logic-only check with bias/OE/GMODE/SPV inactive; terminal Faulted |
| `ARM LOGIC INVERT` | diagnostics | Inverted routed logic check; terminal Faulted |
| `ARM PGOOD FIXTURE` | diagnostics, IRQ tokens | Panel-off P1.7/GPIO34 safe fixture plus logic-only transport-abort check; terminal Faulted, no bias/OE/GMODE/SPV |

A successful powered refresh reports `Refresh: Ok(...); <us> us; state=Idle`,
`Digital shutdown verified`, and `Refresh complete; board Idle and ready for
another refresh`. The board returns Idle and accepts another refresh on the
same boot. The demo supplies the optional `IO_MUX`/`GPIO34` PGOOD tokens when
IRQ mode is selected (ordinary demo always -> normal simple IRQ; diagnostics
mode via boot selection; `INIT SHADOW` retains diagnostics-only comparison).
Diagnostics `ARM PROFILED` prints
`Supervision: SupervisionReport { ... }` with simple/mode flags and
arm/disarm/checkpoint/input/line-check/event counts and
`Transactions: TransactionProfile { ... }` with per-phase I2C counts and
arm/disarm timing for the latest session (zero counts on the polled fallback).
Any fault reports `Fault; no automatic retry`, leaves the board Faulted and
requires reset. A logic check ends Faulted with verified cleanup; the PGOOD
fixture ends Faulted on success with verified cleanup or retains the
primary/restoration error in Faulted; both require reset. Commands queued
while a refresh runs are discarded.

## Chart and expected appearance

The native 1280 x 720 chart has a white margin, black border, four distinct
corner markers, eight left-to-right grayscale patches, one-pixel vertical and
horizontal stripes, an 8x8 checkerboard, solid and striped bars, three lines
of 5x7 text near the bottom (`INKPLATE 5 GEN 2`, `GRAY4 0123456789`,
`NORMAL / INVERT`) and distinct single-pixel features on all four inner
edges. The inverted command produces the exact bytewise complement. Host
tests check shade values, edges, text/text gap, inversion and the independent
lane histogram.

## Staged validation

1. Flash the diagnostics build; at the boot prompt select `INIT IRQ` (normal
   simple IRQ path), `INIT POLLED` (retained polling) or `INIT SHADOW`
   (archived comparison) (default normal IRQ after 2,000 ms), verify boot
   preflight/PSRAM and `STATUS` Idle.
2. On a fresh boot selecting IRQ, send `ARM LOGIC NORMAL`; on another fresh
   boot send `ARM LOGIC INVERT`. Require Ok/debug report with pad masks
   `0x02/0x02/0x0a/0x0a/0x02/0x02`, 30 blocks, positive margins, Faulted and
   verified digital cleanup. Do not energize after a logic failure.
2a. On a fresh boot selecting IRQ, send `ARM PGOOD FIXTURE` from Idle.
   Require `Ok(PgoodFixtureReport ...)`, status before input `[0, 128]`,
   expected input bit, status after `[0, 0]`, sticky/masking/disarm evidence,
   `transport_aborted`/`transport_event_observed`/`cleanup_verified` true and
   terminal Faulted. No bias/OE/GMODE/SPV is requested. Reset before powered
   work.
3. On a fresh boot choosing one mode before initialization, run the powered
   sequence on one boot without reset: diagnostics `ARM PROFILED NORMAL` ->
   `STATUS` -> `ARM PROFILED INVERT` -> `STATUS` -> `ARM PROFILED NORMAL`;
   on a separate fresh boot choose the other mode (`INIT POLLED` vs normal
   `INIT IRQ`; `INIT SHADOW` is comparison-only) and repeat for a controlled
   same-ELF A/B. For the ordinary demo use `ARM REFRESH NORMAL` -> `STATUS` ->
   `ARM REFRESH INVERT`. Require Ok/verified shutdown/Idle after each and
   inspect the physical images. Record serial profiles, transactions,
   margins, shutdown, errors and visual observations.
4. Stop on any fault, timing/margin anomaly, reset or visual defect. Use
   `RECOVER` only as containment; never treat recovery as permission to rearm.

Final consolidated device results and logs are in
[integration evidence](evidence/integration/README.md). Historical experiment
commands (encoder benchmarks, uniform chains, detached cycle, old native demo)
were retired in the merge-ready branch and are preserved in
[demo-history.md](demo-history.md), [evidence](evidence/integration/README.md) and the
superseded PR branches. No physical pulse/rail/temperature/endurance
qualification is claimed.
