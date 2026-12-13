# inkplate5v2-rs

Native `no_std` Rust driver for the Soldered Inkplate 5 Gen 2 e-paper display, powered by esp-hal and embedded-graphics.

**Status: planning / pre-alpha. No functional display driver yet. Do not energize the panel using this repository.**

## Scope

- Inkplate 5 Gen 2 only: classic ESP32 WROVER-E, ED052TC4 (1280 × 720, eight physical grayscale shades).
- Blocking full refresh, caller-owned framebuffer in PSRAM, embedded-graphics integration.
- Automatic checked power-up and shutdown; no application-facing waveform or rail controls.
- Stock esp-hal with narrowly isolated I2S1 DMA hardware access if needed.

Partial refresh, async operation, other panels and other boards are out of scope for the first release.

## Development

See [architecture](docs/architecture.md), [implementation roadmap](docs/roadmap.md) and [code provenance](docs/provenance.md). The existing [EPDPi fork](https://github.com/marre/epdpi/pull/5) is a hardware-validation baseline, not a source-code dependency.

Run `cargo test`, `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` for the host-side crate. Hardware builds and tests will be added when a transport exists.

## License

Apache-2.0. See [LICENSE](LICENSE). Contributions must comply with [CONTRIBUTING.md](CONTRIBUTING.md).
