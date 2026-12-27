# Panel-off configuration test firmware — issue #120

The storage implementation was device-tested on the recorded 4 MiB board below; this relocated build is not yet hardware-qualified and is not
a general provisioning UI or production service. The [reusable storage crate](../../crates/config-storage/README.md) uses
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
cargo +stable fmt --manifest-path crates/config-storage/Cargo.toml -- --check
cargo +stable clippy --manifest-path crates/config-storage/Cargo.toml --all-targets -- -D warnings
cargo +stable test --manifest-path crates/config-storage/Cargo.toml --locked
cargo +stable fmt --manifest-path apps/config-demo/Cargo.toml -- --check
python3 -m unittest discover -s crates/config-storage/tools -p 'test_*.py'
python3 crates/config-storage/tools/check_schema_revision.py --base origin/main --head HEAD
cargo +esp build --manifest-path apps/config-demo/Cargo.toml --release \
  --features device --bins --target xtensa-esp32-none-elf \
  -Zbuild-std=core --locked
```

The host tests include a guarded 4-byte-write/4 KiB-erase NOR model with
fault injection before and during writes and erases, interrupted first saves,
overwrites and compaction erases, interrupted reset retry, incompatible/newer
revision write refusal, malformed/oversized records and readback failures.
The schema revision guard requires additive field evolution, reserved retired
tags and a `REVISION` bump for semantic or capacity changes; a newly added
schema is accepted with a positive `REVISION` and matching capacity. The relocation guard also checks the previous schema path.

## Partition table and flashing

The device binaries are panel-off only. `partition-probe` never calls journal
load/save/reset, never touches panel I2C or GPIO, and never enables PSRAM, APP
core or radio. Run on a separately verified panel-off board only. The stock
partition table has no settings entry and the probe refuses it.

Candidate partition table: [`partitions-4m.csv`](../../crates/config-storage/partitions-4m.csv), based on the archived
2026-12-21 diagnostic boot log (4 MiB SPI flash). It preserves NVS, PHY and
factory start, reduces the factory application by 8 KiB and reserves the
tail. It was validated by the installed espflash 4.7.0 parser with a
CSV-to-binary-to-CSV round-trip (3072-byte table). Validate application size,
table and exact target capacity before adoption. No erase-all.

Take a full 4 MiB backup before installing or changing the partition table;
this is a one-time layout migration, distinct from a schema update:

```sh
espflash partition-table --to-binary crates/config-storage/partitions-4m.csv \
  -o /tmp/partitions-4m.bin
espflash partition-table --to-csv /tmp/partitions-4m.bin
espflash flash --port /dev/ttyUSB0 --baud 460800 --non-interactive \
  --partition-table crates/config-storage/partitions-4m.csv \
  apps/config-demo/target/xtensa-esp32-none-elf/release/partition-probe
```

For routine updates reject any unknown or incompatible live layout. A full
ELF flash must pass `--partition-table crates/config-storage/partitions-4m.csv`.
Omitting it restores the stock table and expands factory over settings.
An application-only update (#110) must verify the installed layout first
and stay inside the reduced factory slot. Never erase all or migrate layouts
during a routine update.

## Panel-off storage test (`config-demo`)

`config-demo` is a minimal explicitly armed serial test, not a provisioning
transport. It never touches panel I2C/GPIO, Wi-Fi, PSRAM or the APP core, and
never writes at boot. The RTC watchdog is fed only while waiting at the
command prompt, not during a flash transaction. No operation is retried
automatically and no setting value or password is printed. The deterministic
dummy generation `n` uses `test-*` fields and WiFi security `n % 3`.

```text
Commands: ARM STATUS | ARM CHECK <n> | ARM SAVE <n> | ARM RESET | ARM SLEEP <n>
```

- `ARM STATUS` loads and prints only `present=true`/`false` and elapsed time.
- `ARM CHECK <n>` loads and compares exactly against dummy generation `n`
  (`OK`, `EMPTY` or `MISMATCH`, never printing the stored values).
- `ARM SAVE <n>` writes and readback-verifies dummy generation `n`; a newer
  stored revision is refused without overwrite.
- `ARM RESET` erases both sectors and verifies every byte is `0xff`.

The HAL cache-off path requires internal DRAM stack/bounce buffers and
optimization level 2 or 3. The root BSP, storage crate and this standalone
application use level 2 for dev and release (no per-package override). The
former size-optimized display build is historical evidence; logic-only and
powered normal/invert/repeat timing requalification on the exact new release
demo ELF, with operator visual acceptance, is in
[the device evidence](../../docs/evidence/config-storage/README.md). The probe selects the
fail-closed other-core strategy. The bootloader region stages byte accesses
through a 256-byte word-aligned DRAM buffer. No raw flash offsets in Store.

## Wake and replacement acceptance (#120, #110)

The new sleep path is unqualified. Use a reserved test board with verified
panel isolation, explicit authorization, no other serial owner, no real
credentials, radio off and APP dormant. Record source, toolchain, build
commands, lock and both ELF hashes, board ID, watchdog/reset reasons, elapsed
times and continuous UART logs. Stop on any unexpected output, missing wake,
watchdog, mismatch or flash error. Never infer PMIC state from reset.

1. Independently confirm 4 MiB plaintext flash and compare the current
   0x8000 table (3072 bytes) byte-for-byte with the CSV conversion above.
   Reject differences. Back up flash securely. Routine updates must keep
   the table and fit factory (0x3ee000 bytes), including image padding.
2. On disposable settings only, explicitly reset, confirm empty, then save
   and check generation 119. Record the hash of the two settings sectors.
3. Issue `ARM SLEEP 119`. Only a matching complete load may enter five-second
   timer sleep. Require the sleep marker, deep-sleep ROM reset, CONFIG READY
   and timer wake cause. Then explicitly issue `ARM CHECK 119` once during
   startup before any other work. Boot stays inert because even a load can
   repair flash. Repeat ten cycles and compare sector hashes after quiescence.
   No ordinary wake calls save. Separately test a mismatched generation
   on a fresh setup and require MISMATCH without sleep.
4. Replace with the exact HIL image using the same table, restore config-demo
   with that table, compare sector hashes and check 119. Keep manual resets
   and flash operations separate from HIL sessions. Confirm no writes outside
   the intended image/table ranges and no changes to NVS or PHY.
5. Separately authorize physical supply interruption on disposable hardware
   during save and compaction. After inspection and a fresh boot require the
   entire prior or new generation. An interrupted reset has no erasure
   guarantee. Only a separately authorized completed reset with all 8192
   bytes verified erased establishes removal. Record worst transaction times
   against the 30 s watchdog. Serial reset evidence does not cover rail loss.

## SLPanel comparison

Reviewed [SLPanel #16 store at a342747](https://github.com/marre/slpanel-rust/blob/a34274715c55b40a374a4ab37665dc774da473bf/crates/slpanel-firmware/src/store.rs)
while still open. Both use a single uncached map snapshot, BlockingAsync,
on-flash revision checks before replacement and fresh readback. SLPanel
saves an empty model after verified erase. Inkplate leaves the key absent
until explicit provisioning. Formats and revision numbers are independent.
No implementation is shared. Recheck the final reviewed revision before
closure. Application radio/display exclusion and integration remain outside
this storage-only test. See [prior device evidence](../../docs/evidence/config-storage/README.md).
