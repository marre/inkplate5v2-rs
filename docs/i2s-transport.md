# Classic ESP32 I2S1 transport

Use the unmodified esp-hal revision [7d89defe15b838fd0171f168c84c5d684748b65a](https://github.com/esp-rs/esp-hal/tree/7d89defe15b838fd0171f168c84c5d684748b65a).

## Ownership and initialization

The private transport splits BoardResources into I2C tokens and pending scan tokens without accessing hardware. The future constructor can initialize and inspect the shared I2C owner first, and retain scan tokens on preflight failure. Only after verified standby may it configure the actual scan pads. The detached scan owner checks DMA capacity before any configuration, retains the HAL I2sParallel and clock guards, and uses NoPin placeholders for the eight data routes and clock. Actual pads are parked with GPIO output/input disabled, no pull and low output latch. No panel GPIO is routed to I2S.

The pinned HAL's [I2sParallel implementation](https://github.com/esp-rs/esp-hal/blob/7d89defe15b838fd0171f168c84c5d684748b65a/esp-hal/src/i2s/parallel.rs) owns the peripheral and directional clock guards. Its normal constructor configures and connects its supplied outputs. Do not bypass these clock guards or hand over real panel pins at this stage. The detached owner is private and not connected to a live board constructor.

The DMA buffer is supplied by the caller; exact 336-byte packed rows are staged using the HAL's fill API, which sets descriptor length. No second lane permutation is applied. No DMA transfer is started, and the generic HAL parallel configuration is not claimed to be the verified ED052TC4 configuration.

## Remaining transfer work

- Configure the documented I2S LCD 8-bit mode, BCK routing and validated sample clock while pads remain detached, without changing shared system-clock ownership.
- Implement bounded DMA start, EOF, transmitter-idle and stop. A HAL send/wait wrapper alone is not sufficient if internal waits are unbounded.
- Retain exclusive buffer/descriptor ownership until transmission is stopped, including on timeout; isolate and review any unsafe register access.
- Establish powered idle pads only after logic supply verification; detach and quiesce in the owning power lifecycle.
- Integrate SPV using the existing shared I2C owner and execute the panel timing boundaries in order. Verify digital power state before each frame.
- Validate a logic-only row and frame on hardware before authorized bias or optical tests.

Provenance: original Apache-2.0 ownership code using the pinned HAL public APIs and documented fixed board mapping. The regression baseline provides functional requirements; no GPL source imported. Target compile checking is required. No register-level transfer, electrical validation or measured output timing is claimed.
