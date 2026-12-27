# Inkplate configuration storage

Reusable Apache-2.0, `no_std` storage library for applications, extracted from the issue #120 reference application without changing its storage implementation. It has no HAL, BSP, radio, or allocator dependency. A consumer supplies a validated NOR flash region to `Store::new`; use ..Settings::default() for new fields. The application owns partition discovery, flash access, provisioning, radio/display exclusion and watchdog supervision.

Use as a path dependency, for example from an application under `apps/`:

```toml
inkplate-config-storage = { path = "../../crates/config-storage" }
```

Revision 2 reads revision 1 records and adds four scalar fields. Existing key 1, two 4 KiB sectors and the [4 MiB partition table](partitions-4m.csv) are unchanged. Plaintext credentials: never log settings. Loads may repair journal metadata; only access storage in an application-safe phase. Do not erase or change a live partition table for this directory relocation.

Install `protoc`. From the repository root:

```sh
cargo +stable fmt --manifest-path crates/config-storage/Cargo.toml -- --check
cargo +stable clippy --locked --manifest-path crates/config-storage/Cargo.toml --all-targets -- -D warnings
cargo +stable test --locked --manifest-path crates/config-storage/Cargo.toml
python3 -m unittest discover -s crates/config-storage/tools -p 'test_*.py'
python3 crates/config-storage/tools/check_schema_revision.py --base origin/main --head HEAD
```

The library and device-test application remain standalone Cargo packages to avoid changing the BSP's dependency resolution. The consuming application owns its lockfile and target build profiles (opt-level 2 for the validated HAL cache-off path). See [config-demo](../../apps/config-demo/README.md) for panel-off device verification, partition flashing and existing evidence. Prior hardware results apply to the previously tested exact ELF, not to the relocated build.
