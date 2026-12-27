# Persistent settings reference application — issue #120

Initial implementation, device-tested on the recorded 4 MiB board below; not
a general provisioning UI or production service. This standalone package uses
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
- Two standalone `device` binaries: the read-only `partition-probe` and the
  explicitly armed `config-demo` storage test described below.

## Offline verification

Install a `protoc` binary (CI installs `protobuf-compiler`); use the repo's
Rust toolchains and linker configuration. Run commands from the repository
root:

```sh
cargo +stable fmt --manifest-path apps/config-storage/Cargo.toml -- --check
cargo +stable clippy --manifest-path apps/config-storage/Cargo.toml --all-targets -- -D warnings
cargo +stable test --manifest-path apps/config-storage/Cargo.toml --locked
python3 -m unittest discover -s apps/config-storage/tools -p 'test_*.py'
python3 apps/config-storage/tools/check_schema_revision.py --base origin/main --head HEAD
cargo +esp build --manifest-path apps/config-storage/Cargo.toml --release \
  --features device --bins --target xtensa-esp32-none-elf \
  -Zbuild-std=core --locked
```

The host tests include a guarded 4-byte-write/4 KiB-erase NOR model with
fault injection before and during writes and erases, interrupted first saves,
overwrites and compaction erases, interrupted reset retry, incompatible/newer
revision write refusal, malformed/oversized records and readback failures.
The schema revision guard requires additive field evolution, reserved retired
tags and a `REVISION` bump for semantic or capacity changes; a newly added
schema is accepted with a positive `REVISION` and matching capacity.

## Partition table and flashing

The device binaries are panel-off only. `partition-probe` never calls journal
load/save/reset, never touches panel I2C or GPIO, and never enables PSRAM, APP
core or radio. Run on a separately verified panel-off board only. The stock
partition table has no settings entry and the probe refuses it.

Candidate partition table: `partitions-4m.csv`, based on the archived
2026-12-21 diagnostic boot log (4 MiB SPI flash). It preserves NVS, PHY and
factory start, reduces the factory application by 8 KiB and reserves the
tail. It was validated by the installed espflash 4.7.0 parser with a
CSV-to-binary-to-CSV round-trip (3072-byte table). Validate application size,
table and exact target capacity before adoption. No erase-all.

Take a full 4 MiB backup before installing or changing the partition table;
this is a one-time layout migration, distinct from a schema update:

```sh
espflash partition-table --to-binary apps/config-storage/partitions-4m.csv \
  -o /tmp/partitions-4m.bin
espflash partition-table --to-csv /tmp/partitions-4m.bin
espflash flash --port /dev/ttyUSB0 --baud 460800 --non-interactive \
  --partition-table apps/config-storage/partitions-4m.csv \
  target/xtensa-esp32-none-elf/release/partition-probe
```

All later flashing on a provisioned board must either preserve this layout
with `--partition-table apps/config-storage/partitions-4m.csv` (for images
that fit the reduced factory partition) or explicitly declare that the stock
table and `ink_cfg` entry are being replaced. Existing demo/HIL flash commands
that omit `--partition-table` use espflash's default table and therefore
remove the settings entry and expand `factory` over the reserved tail. The
offline HIL host tool does not open or flash a device; live HIL/flashing
integration remains a separate gate. Never use erase-all for routine updates.

## Panel-off storage test (`config-demo`)

`config-demo` is a minimal explicitly armed serial test, not a provisioning
transport. It never touches panel I2C/GPIO, Wi-Fi, PSRAM or the APP core, and
never writes at boot. The RTC watchdog is fed only while waiting at the
command prompt, not during a flash transaction. No operation is retried
automatically and no setting value or password is printed. The deterministic
dummy generation `n` uses `test-*` fields and WiFi security `n % 3`.

```text
Commands: ARM STATUS | ARM CHECK <n> | ARM SAVE <n> | ARM RESET
```

- `ARM STATUS` loads and prints only `present=true`/`false` and elapsed time.
- `ARM CHECK <n>` loads and compares exactly against dummy generation `n`
  (`OK`, `EMPTY` or `MISMATCH`, never printing the stored values).
- `ARM SAVE <n>` writes and readback-verifies dummy generation `n`; a newer
  stored revision is refused without overwrite.
- `ARM RESET` erases both sectors and verifies every byte is `0xff`.

The HAL cache-off path requires internal DRAM stack/bounce buffers and
optimization level 2 or 3. Both the root BSP repository and this standalone
application use level 2 for dev and release (no per-package override). The
former size-optimized display build is historical evidence; logic-only and
powered normal/invert/repeat timing requalification on the exact new release
demo ELF, with operator visual acceptance, is in
[the device evidence](../../docs/evidence/config-storage/README.md). The probe selects the
fail-closed other-core strategy. The bootloader region stages byte accesses
through a 256-byte word-aligned DRAM buffer. No raw flash offsets in Store.

## Remaining work

- Deep-sleep/wake, Wi-Fi/fetch/display integration and any provisioning wire
  format; this example is storage-only and panel-off.
- Physical supply-rail loss (device interruption used serial reset) and
  concurrent radio/display flash-phase exclusion; host fault injection covers
  interrupted writes/erases and interrupted reset.
- Independent Codex review after final green CI; live HIL serial/flashing
  integration remains its own gate.
