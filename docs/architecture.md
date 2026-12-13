# Architecture

## Target and contract

One crate, one board: Inkplate 5 Gen 2, ESP32 WROVER-E, ED052TC4, TPS65186 and PCAL6416A. The initial operation is blocking full refresh at native 1280 × 720 with eight physical shades. Keep display support separate from networking, application rendering and sleep policy.

Public surface (provisional): a display owning exclusive hardware resources, a borrowed packed Gray4 framebuffer implementing embedded-graphics DrawTarget, refresh, clear, and explicit fault recovery. No public raw power toggles or unsupported modes. Caller supplies PSRAM and DMA-capable storage. Full refresh does not require the prior image, so use one 460,800-byte framebuffer.

## Internal boundaries

- framebuffer: geometry, storage and graphics adapter; host-testable.
- waveform: independently sourced panel data and pure row encoder; host-testable.
- display: full-refresh orchestration and error propagation.
- power: expander and PMIC sequencing, readback and deadlines, fault latch.
- scan: verified gate/source timing, DMA transport, row and frame counts.
- diagnostics: optional isolated hardware test programs, never an implicit production mode.

Use narrow internal hardware interfaces to test failure paths without hardware. Keep classic ESP32 register access localized; prefer stock esp-hal interfaces. Do not force async, multiple targets or generic waveform abstractions.

## Safety and verification

Validate input and resources before power-up. Ensure inactive output controls until power readiness is verified. Use bounded I2C/DMA operations, explicit timing guards and an exclusive owner for the shared I2C bus. Preserve original operation failures plus cleanup status. Attempt safe shutdown on every error and refuse further scanning after a fault until explicit recovery succeeds. Software cannot guarantee electrical shutdown after a hardware failure, reset or power interruption. Do not alter factory VCOM calibration or EEPROM.

Host tests cannot establish real edge timings or physical voltages. Require staged logic-only, power and optical validation on the actual board. Compare against the reference implementation without importing its code.
