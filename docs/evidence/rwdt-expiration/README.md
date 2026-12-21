# Panel-off RTC watchdog expiration test (follow-up to PR #100)

Date: 2026-12-21. Base source: `main` `5d0412c` (merged PR #100). This closes
the outstanding #100 check that the independent 30 s RTC watchdog actually
expires and resets the processor; the panel was not powered and no display
resource was touched.

## Why this check was outstanding

PR #100 moved the demo's outer reset supervision from the TIMG1 watchdog to
`Rtc::new(p.RTC_TIMER)` with `RwdtStage::Stage0` set to 30 s and
`RwdtStageAction::ResetSystem`, because esp-hal 1.3.0's WDT-3.15 cache-livelock
workaround owns TIMG1 watchdog stage 0 and level-4 CPU interrupt 24 when PSRAM
is mapped and the APP core runs. The #100 powered runs lasted about 2.3 s and
the demo feeds the watchdog at idle command boundaries, so none of them
exercised expiration. Intentional reset/fault injection under panel bias is
not authorized, so expiration was verified with the panel unpowered and the
BSP, I2C, scan pads and PSRAM untouched.

## Probe firmware and build

The temporary probe is archived as
[`rwdt_probe.rs`](rwdt_probe.rs) (SHA-256
`d471f601ebc60e1a345992a15444dd967c57ac599f4aa788501858f81fa2610d`). It was
registered during the experiment as `[[example]] name = "rwdt_probe"` with
`required-features = ["demo"]`; that temporary manifest entry is not kept in
production.

The probe:

- initializes only `esp_hal::init` with maximum CPU clock, the RTC watchdog and
  UART0 (TX GPIO1, RX GPIO3, 115200 baud);
- applies the same watchdog configuration as the demo (`Rtc::new`, 30 s
  `Stage0`, `ResetSystem`, enable);
- feeds once per second for 35 s and prints at 5 s intervals, proving that
  feeding keeps the watchdog from expiring;
- then prints a stop marker and enters a tight loop that never feeds again;
- never constructs `Inkplate5V2`, never touches I2C, GPIO0/2/4/5/18/19/23/25/26/27/
  32/33/34, I2S1 or PSRAM.

Build and flash commands (from a temporary manifest entry as above):

```sh
. "$HOME/export-esp.sh"
cargo +esp build --release --example rwdt_probe --features demo \
  --target xtensa-esp32-none-elf -Zbuild-std=core
espflash flash --chip esp32 --port /dev/ttyUSB0 \
  target/xtensa-esp32-none-elf/release/examples/rwdt_probe
```

| Item | Value |
| --- | --- |
| Toolchain | rustc/cargo `+esp` 1.100.0-nightly (`860c29730 2026-11-16`) |
| Dependencies | unmodified #100 lock: esp-hal 1.3.0, PAC 0.43.0, esp-sync 0.4.0, esp-bootloader-esp-idf 0.7.0 |
| Cargo.lock SHA-256 | `c9d299b2cd36054765467031d868bd03e9eb119747b9da7caf198ce0d5b26318` (same archive as [the #100 evidence](../esp-hal-1.3-migration/Cargo.lock)) |
| Probe ELF SHA-256 | `cf00d2a69a17e06028972fb3b8d97c3400a22a6ca5306ba6fa87c45f320a2a11` |
| Flashed app size | 85,216 B of 4,128,768 B (2.06%) |
| Board | Inkplate 5 Gen 2, ESP32 revision v3.1, 40 MHz, MAC `d0:ef:76:05:69:98`, `/dev/ttyUSB0` |

The serial capture used a host timestamps-only reader on `/dev/ttyUSB0`
(115200 baud raw, 85 s duration). Timestamps in the log are host-monotonic
seconds from capture start, not target time.

## Result

[`device-rwdt-expiration.log`](device-rwdt-expiration.log) (SHA-256
`bdf16e1bd47b077f8f4ec72e671ba4ab48a7ea72cb840a36f5805359e83cee5c`)
records the run. The program was already at the end of a 35 s fed interval
when capture opened:

```text
[   0.153] RWDT_PROBE fed 35s without reset
[   0.158] RWDT_PROBE stop feeding and stall now; panel untouched/unpowered
[  30.224] ...
[  30.230] rst:0x10 (RTCWDT_RTC_RESET),boot:0x12 (SPI_FAST_FLASH_BOOT)
...
[  30.366] RWDT_PROBE boot: 30s stage0 ResetSystem; panel untouched/unpowered
[  35.362] RWDT_PROBE fed 5s without reset
...
[  65.364] RWDT_PROBE fed 35s without reset
[  65.369] RWDT_PROBE stop feeding and stall now; panel untouched/unpowered
```

Key observations:

- The watchdog did **not** reset while fed for a full 35 s period (both the
  pre-capture interval ending at 0.153 s and the full post-reset interval
  30.366–65.364 s).
- After feeding stopped at 0.158 s, reset occurred at 30.224 s: 30.066 s
  later, matching the programmed 30 s stage-0 timeout plus boot/serial
  measurement overhead.
- The reset reason printed by the ROM is `rst:0x10 (RTCWDT_RTC_RESET)`, and
  the application restarted normally, re-enabled the RTC watchdog and again
  fed for 35 s without reset.
- The probe printed its own `panel untouched/unpowered` marker and never
  called the board/BSP initialization, I2C, scan or PSRAM paths.

## Decisions and limitations

- No production code or demo configuration changed; the demo keeps 30 s
  `Stage0` `ResetSystem` fed only at idle command boundaries.
- This verifies processor expiration/reset with the panel unpowered on one
  board. An RTC `ResetSystem` resets internal system/PMU/RTC peripherals and
  is **not** proof of external panel power-down; reset-under-bias behavior,
  panel containment after a watchdog reset, analog rails, pulse timing and
  endurance remain unverified and require the separate #85/#86 gates.
- The probe archive is evidence only, not a production example or API.
