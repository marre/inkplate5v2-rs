# inkplate5v2-rs

Native `no_std` Rust board support package (BSP) for Soldered Inkplate 5 Gen 2, powered by esp-hal and embedded-graphics. The first release supports the display only.

**Status: planning / pre-alpha. Portable image types are implemented; no functional display driver yet. Do not energize the panel using this repository.**

## Scope

- Inkplate 5 Gen 2 only: classic ESP32 WROVER-E, ED052TC4 (1280 × 720, eight physical grayscale shades).
- Blocking full refresh, caller-owned framebuffer in PSRAM, embedded-graphics integration.
- Automatic checked power-up and shutdown; no application-facing waveform or rail controls.
- Stock esp-hal with narrowly isolated I2S1 DMA hardware access if needed.

Battery, SD card, RTC and expansion GPIO support can be added later. Partial refresh, async operation, other panels and other boards are out of scope for the first release. The application owns networking, scheduling and deep sleep.

## Development

See [architecture](docs/architecture.md), [board resource map](docs/board-resources.md), [API contract](docs/api.md), [implementation roadmap](docs/roadmap.md) and [code provenance](docs/provenance.md). The existing [EPDPi fork](https://github.com/marre/epdpi/pull/5) is a hardware-validation baseline, not a source-code dependency.

See the [development guide](docs/development.md) for host and ESP32 toolchain setup, exact CI commands and review workflow, and the [testing guide](docs/testing.md) for staged validation and the planned demo firmware.

## License

Apache-2.0. See [LICENSE](LICENSE). Contributions must comply with [CONTRIBUTING.md](CONTRIBUTING.md).
