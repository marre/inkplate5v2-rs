# Development guide

Read [AGENTS.md](../AGENTS.md) for mandatory rules, [architecture](architecture.md) for design boundaries, [API](api.md) for contracts, [board resources](board-resources.md) before touching hardware, and [provenance](provenance.md) before importing material. Read [ESP32 engineering guidelines](esp32-guidelines.md) before target-specific changes; they identify the primary chip references, errata and open verification items. This guide describes how to work within those constraints.

## Environment

The host library uses Rust edition 2024, stable Rust, Cargo, rustfmt and Clippy. The hardware target is classic ESP32 (Xtensa), not ESP32-S3 or RISC-V. Use Git and rustup; no ESP-IDF project or device is required for host tests.

```sh
rustup toolchain install stable --profile minimal --component rustfmt --component clippy
cargo +stable fmt --check
cargo +stable clippy --all-targets -- -D warnings
cargo +stable test
```

For target compilation, install [espup](https://github.com/esp-rs/espup) following the [Rust on ESP toolchain guide](https://docs.espressif.com/projects/rust/book/getting-started/toolchain.html). On a POSIX shell, with rustup already installed:

```sh
cargo +stable install espup --locked
espup install --targets esp32
. "$HOME/export-esp.sh"
cargo +esp check --lib --features esp32 --target xtensa-esp32-none-elf -Zbuild-std=core
```

Use the export file reported by espup if customized; on Windows use the platform-specific instructions. Prebuilt installers are an alternative if the host compiler cannot build espup. Do not set a repository-wide default Xtensa target: portable tests must remain runnable on the host. A target check does not link a firmware image or validate hardware. Install [espflash](https://github.com/esp-rs/espflash) only when device work is needed; follow the [testing guide](testing.md) before flashing.

## Reproducibility

The checked-in [CI workflow](../.github/workflows/ci.yml) is the authoritative set of mandatory checks for merging. Keep local commands aligned with it. CI currently selects stable Rust and the ESP32 toolchain through the Xtensa action; neither compiler is pinned to an exact release. The esp-hal git revision is pinned in Cargo.toml. Record actual versions (including `rustc +stable -Vv`, `rustc +esp -Vv`, and espflash version when used), resolved dependencies, commit and relevant build flags when reporting results. Do not claim reproducibility beyond what has been pinned or recorded. Investigate dependency/toolchain drift separately from driver changes; do not silently change versions to make a check pass. A future exact toolchain pin should be coordinated with CI and validated on both targets.

## Rust and BSP conventions

- Use ordinary Rust ownership, borrowing, enums and concrete types by default; introduce generics or private traits for actual hardware/test boundaries, not anticipated boards. Keep implementation details private and public APIs small, documented and consistent with the API contract.
- Preserve `no_std` and allocator independence of the library. Caller-owned image storage and DMA-capable internal memory have different requirements. Do not hide whole-frame copies or large stack arrays in convenient APIs.
- Keep unsafe code narrowly scoped. Document the concrete safety invariant at each operation and the safe caller contract; review pointer validity, lifetimes, aliasing, alignment and CPU/DMA ordering together. Prefer supported HAL facilities; isolate local register access when needed without bypassing shared clock or resource ownership. Never assume a destructor runs or that a DMA timeout implies quiescence.
- Use typed errors and explicit state transitions; maintain the original failure and cleanup status. The `?` operator is welcome when it cannot skip required cleanup. Avoid reachable panics on runtime inputs or powered paths, including indexing, arithmetic and conversions; tests and demonstrably invariant-safe uses need not avoid unwrap/assert mechanically.
- Keep pure image, waveform and timing logic host-testable. Add regression tests for changed behavior; avoid tests that just reproduce the algorithm. Use rustfmt and Clippy as configured in CI; explain any lint exception instead of disabling broad classes of checks.
- Prefer readable code and measured performance. During equivalence validation preserve the known electrical sequence; do not optimize away checks. After validation, profile before changing timing, data layout or allocation strategy.

## AI-assisted development

Choose by capability and risk, not a fixed vendor model identifier. If an environment offers adjustable reasoning effort, use it proportionately; do not claim a model or effort setting was selected unless it actually was.

| Work | Recommended capability |
| --- | --- |
| Documentation, small mechanical changes | Fast coding-capable model |
| Routine implementation and tests | Capable reasoning/coding model |
| Architecture, public API, complex debugging | High reasoning effort |
| Unsafe Rust, DMA, timing, power and licensing uncertainty | High or highest available reasoning effort; consult primary evidence |
| Independent review | Codex review separate from implementation, on final exact commit |

Give agents the relevant contracts, current branch and acceptance criteria. Prefer a single focused change over broad speculative refactors. Agents must distinguish executed tests from proposed tests and facts from inferences. Escalate unresolved hardware safety, licensing or contradictory evidence rather than guessing. AI cannot authorize powering a panel or invent test results. A self-review is useful but does not replace independent Codex review. If the necessary tools or reviewer are unavailable, report the limitation and leave the merge gate intact.

## Local development

Local builds, flashing and supervised hardware tests can proceed without waiting for GitHub CI or independent Codex review, even with an open PR. No override is needed. Run the applicable local checks and follow the [device validation gates](testing.md#device-validation-gates). Report local results separately from CI and review status.

## Pull request workflow

1. Read the relevant documents, inspect open PR dependencies and base work on the appropriate branch. Keep changes small and provenance explicit.
2. Implement and run the host checks above, plus the target check for hardware-facing changes; CI runs both. Follow the [testing guide](testing.md) for evidence beyond compilation.
3. Open or update the PR with rationale, actual tests and outcomes, safety/provenance impact and remaining limitations. Do not disguise failed or unavailable checks.
4. Once CI is green, request independent review with `@codex review`. Inspect the bot's completed summary for the exact head SHA and all findings; address and resolve findings, rerun CI and request a fresh review after changes.
5. Merge in dependency order only when the exact final head has successful CI and completed independent review. A request, stale review or passing self-review is not completion. Do not merge while unresolved findings remain.

Avoid needless new dependencies. Audit source licenses and notices, and document why a dependency is needed. Upstream improvements are welcome but not a prerequisite for this BSP. Do not combine toolchain/dependency upgrades, performance changes and safety-sensitive implementation work without a concrete reason.
