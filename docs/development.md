# Development guide

Read [AGENTS.md](../AGENTS.md), [architecture](architecture.md),
[API](api.md), [board resources](board-resources.md),
[PGOOD supervision](pgood-supervision.md) and
[provenance](provenance.md) before changes. Target-specific work also needs
[ESP32 guidelines](esp32-guidelines.md). Current status/history are in
[README](../README.md) and [HISTORY](../HISTORY.md).

## Environment and checks

The repository, standalone configuration storage crate and config-demo application use `opt-level = 2`
for dev and release profiles, including HAL dependencies, to satisfy the native
flash/cache-off implementation requirements. Release LTO, debug information and
codegen-units remain unchanged. The previous `opt-level = "s"` device evidence
is historical: compare exact release ELFs and requalify timing, resource budgets,
logic-only and powered behavior through the existing staged hardware gates.
Downstream applications own their own profiles and qualification.

Target dependencies are pinned to `esp-hal = "=1.3.0"` and
`esp-bootloader-esp-idf = "=0.7.0"` (crates.io). The opt-in `embassy` feature
also pins `esp-rtos = "=0.5.0"` (`esp32`, `embassy`), `embassy-executor =
"=0.10.0"` and `embassy-time = "=0.5.2"` (`tick-hz-1_000_000`) for the
single-core compatibility and async display examples; see [Embassy compatibility](embassy.md) and [async display](async-display.md). The async display core adds no runtime dependency: it uses the already pinned `embedded_hal::delay::DelayNs` and application-supplied timer/clock traits.
esp-hal 1.3.0 includes the
classic-ESP32 WDT-3.15 cache-livelock workaround; the BSP enables
`esp-hal/rt` so its handler is linked. Record the resolved PAC/toolchain and
archive the exact `Cargo.lock` with any hardware evidence. Do not use the
TIMG1 watchdog when PSRAM is mapped and the APP core runs; see
[ESP32 guidelines](esp32-guidelines.md).

Host uses stable Rust edition 2024, rustfmt and Clippy:

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo clippy --lib --tests --features diagnostics -- -D warnings
cargo test
cargo test --lib --tests --features diagnostics
```

Target requires the Xtensa Rust toolchain via `espup` (currently
1.100.0-nightly, matching esp-hal 1.3.0's MSRV):

```sh
. "$HOME/export-esp.sh"
cargo +esp check --lib --features esp32 --target xtensa-esp32-none-elf -Zbuild-std=core
cargo +esp build --release --example demo --features demo --target xtensa-esp32-none-elf -Zbuild-std=core
cargo +esp build --release --example demo --features diagnostics --target xtensa-esp32-none-elf -Zbuild-std=core
cargo +esp build --release --example embassy_demo --features embassy --target xtensa-esp32-none-elf -Zbuild-std=core
cargo +esp build --release --example embassy_demo --features embassy,diagnostics --target xtensa-esp32-none-elf -Zbuild-std=core
cargo +esp build --release --example embassy_async_demo --features embassy --target xtensa-esp32-none-elf -Zbuild-std=core
```

CI (`.github/workflows/ci.yml`) is authoritative. Pin/record actual
toolchain versions, archived ELF/lock hashes and exact source commit for
hardware evidence. Do not claim hardware validation from host checks.

For optional `defmt::Format` support and the outstanding application-side
logging qualification, see [logging](logging.md). Ordinary serial examples
remain the baseline for device regression evidence.

## Conventions

- Keep the crate `no_std`, allocator-free and single-board; do not expose
  raw power/transport controls or speculative abstractions/public reports.
- Preserve the explicit 16-bit row format/layout, waveform, 58-frame plan,
  timing guards, checked power/shutdown sequence, fault latching and session
  reuse invariants; keep unsafe code narrowly justified and audit DMA/
  pointer lifetimes, alignment and ordering.
- Keep pure logic host-tested and failure injection meaningful; avoid
  algorithm-repeating assertions. Follow existing rustfmt/Clippy rules and
  avoid new dependencies. Power-lifecycle waits use the shared resumable
  wait-point machinery in `src/power/resume.rs`; see
  [resumable lifecycle](resumable-lifecycle.md) before adding yield points.
- Update [HISTORY.md](../HISTORY.md) for major engineering decisions,
  rejected approaches and measured changes; distinguish measured results,
  derived values, projections and informal visual observations.

## Device and PR workflow

1. Build the exact revision; run host/CI checks and target compilation.
2. Stage logic-only checks on fresh boots before any powered stage; use
   explicit operator authorization, fresh reset/isolation and independent
   watchdog policy. Stop on faults, timing/margin anomalies or uncertain
   shutdown; never auto-retry. Record source/ELF/lock, commands, serial
   output, margins and limits in `docs/evidence/` and link it.
3. Keep changes small and reviewable; update canonical docs and archived
   experiment citations. For merge, require green exact-head CI and a
   completed independent Codex review; address findings and re-request on
   the new head. Do not merge automatically if owner approval is required.
