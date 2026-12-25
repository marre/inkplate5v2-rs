# Persistent settings reference application — issue #120

Initial implementation, not hardware-qualified. This standalone package uses
the same library architecture as SLPanel PR #16, but a separate Inkplate
schema/magic and independently authored code. No new BSP dependency, runtime
or allocator requirement. No imported SLPanel, EPDPi or vendor implementation.
The small runtime structure uses owned bounded strings because this example
does not otherwise need an allocator; it is not a zero-copy optimization.

- One CRC-protected map snapshot under key 1, two 4 KiB sectors.
- Native esp-hal 1.3.0 + esp-bootloader-esp-idf 0.7.0 partition FlashRegion.
- Standard Embassy BlockingAsync adapter; synchronous operations do not yield.
- Compatible older revisions may be rewritten; newer revisions are read-only
  if decodable. Missing key is not proof of virgin flash. Reads can repair
  journal metadata; never run them concurrently with display/radio operations.
- Explicit reset erases and verifies the whole dedicated region, leaving no
  settings record. It does not claim success after an interrupted erase.
- Settings fields are bounded, but application Wi-Fi/URL policy and user-facing
  provisioning are follow-up work. Credentials are not encrypted; never log
  the settings. Plaintext partition only.

## Offline verification

Install protoc; use the repo's Rust toolchains and linker configuration.
Run commands from the repository root:

```sh
cargo +stable test --manifest-path apps/config-storage/Cargo.toml
cargo +esp build --manifest-path apps/config-storage/Cargo.toml --release \
  --features device --bin partition-probe --target xtensa-esp32-none-elf \
  -Zbuild-std=core
```

The device binary is a read-only probe, not a provisioning application.
It never calls journal load/save/reset, never touches panel I2C or GPIO,
and never enables PSRAM, APP core or radio. Run on a separately verified
panel-off board only. The current stock partition table has no settings
entry; the probe must refuse it. Do not flash this PR or install a new
partition table without separate operator authorization and a full backup.

Candidate partition table: partitions-4m.csv, based on the archived
2026-12-21 diagnostic boot log (4 MiB SPI flash). It preserves NVS, PHY and
factory start, reduces the factory application by 8 KiB and reserves the
tail. It is not yet validated by the installed espflash parser or hardware.
Validate application size, table and exact target capacity before adoption;
all later flash and HIL commands must preserve the layout. No erase-all.

The HAL cache-off path requires internal DRAM stack/bounce buffers and
optimization level 2 or 3. Both the root BSP repository and this standalone
application use level 2 for dev and release (no per-package override).
The former size-optimized display build is historical evidence; requalify
logic-only timing, scan margins and powered refresh on the exact new release
ELF before claiming equivalence. The probe selects the
fail-closed other-core strategy. The bootloader region stages byte accesses
through a 256-byte word-aligned DRAM buffer. No raw flash offsets in Store.

## Remaining work

- Check target link and exact dependencies; capture lockfile for device tests.
- Validate CSV with espflash and the existing flashing/HIL workflows.
- Extend host fault injection, maximum capacity/invalid field tests and
  schema revision CI guard.
- Add an explicitly armed, panel-off storage/provisioning example.
- Perform on-device partition/persistence/power-loss/erase/watchdog tests last.
