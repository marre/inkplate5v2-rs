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

## Fixed scan profile

The detached owner now has an isolated register configuration method. It checks the HAL-selected PLL clock and 5 + 0/1 module divisor before and after the operation, refuses TX/RX start bits, and never writes CLKM_CONF or system clocks. The pinned HAL parallel clock calculation uses MCLK = 2 × sample rate and BCK divisor 2 for eight bits; for 16 MHz the classic ESP32 PLL160 source gives divisor 5. Confirm the readback on the board rather than assuming clock selection.

The local profile is derived from the [MIT MicroPython I2S reference](https://github.com/SolderedElectronics/Inkplate-micropython/blob/7496fca35f6ccce1acccb6efdf4bce5a15e42df9/firmware/usermods/inkplate/display/epd_i2s.c) and the independently recorded successful Inkplate 5 Gen 2 register observations. CONF=0 (stopped, right-first clear), CONF2=0x22 (LCD mode, WRX2), SAMPLE_RATE_CONF=0x00208082 (8-bit, BCK divisors 2), FIFO_CONF=0x00183041 (forced FIFO modes, TX mode 1, thresholds 1 and descriptor enable), CONF1=0x108 (TX PCM bypass and auto-stop), CONF_CHAN=9 (both modes 1), TIMING=0. Auto-stop is intentionally on for single rows, as observed in the successful board-specific regression; the MIT reference warns about corruption on other board variants and leaves it off there. Do not generalize this profile to other boards or repeated DMA frames without validation.

Each programmed word is read back. The root lint is deny(unsafe_code), with one local allow on the register module for PAC raw writes. The unsafe block is justified by exclusive I2S1 ownership, detached pins, fixed configuration values and absence of an active transfer. No DMA or routing API is added; the next integration must enforce the configured/stopped state and retain the buffer until DMA is known stopped. No GPL source imported or new hardware validation claimed.

## Bounded single-row transfer

The private detached owner now has Unconfigured, Ready, Staged and Faulted states. Only Ready/Staged may modify the static DMA buffer, and only Staged may transfer. Configuration or transfer failures latch Faulted; no restart or buffer release API exists. The HAL validates burst configuration and prepares descriptors. The classic ESP32 link address is checked before reducing it to 20 bits. Configure only I2S-local DMA state, preserving HAL clock ownership.

Stop the transmitter and request DMA link stop before resetting; require link park and TX idle with a bounded wait. Hold TX_RESET for 1 us (the pinned HAL documents the minimum module-clock period). Clear observed stale interrupts, enable bursts with no automatic descriptor write-back, start DMA then TX, poll descriptor EOF and errors, notify the EOF boundary, request link stop and separately wait for park plus transmitter idle. A fence precedes transfer and buffer reuse. Each wait has a 25 ms monotonic deadline plus a finite poll cap. A failed transfer attempts stop and retains the primary and stop results, but even successful cleanup cannot rearm the faulted owner. Static DMA backing memory remains owned; no safe code path reuses or returns it after an uncertain stop. Callbacks are private timing placeholders and must not touch DMA; the next integration must bind these to direct-pin operations.

Sources: [pinned HAL DMA engine](https://github.com/esp-rs/esp-hal/blob/7d89defe15b838fd0171f168c84c5d684748b65a/esp-hal/src/dma/engine/i2s.rs), [HAL DMA buffer API](https://github.com/esp-rs/esp-hal/blob/7d89defe15b838fd0171f168c84c5d684748b65a/esp-hal/src/dma/buffers/mod.rs), the MIT MicroPython reference above, and observed board regression requirements. No GPL source import. The actual park/idle semantics, timeout behavior, clock edges and reset timing require logic-only hardware validation; no powered panel or real GPIO routes are enabled here.

## GPIO routing and direct row control

The scan owner now routes D0–D7 to I2S1O_DATA_0–7 and CL to I2S1O_BCK using the pinned HAL public GPIO matrix APIs. LE, CKV and SPH remain direct GPIO. Route only after the owning power controller has verified logic and clock gate, and while bias and OE remain off. Check DMA park and transmitter idle before connecting pads. On quiescence request stop and always detach every physical output even if stop fails; a failed DMA transfer remains faulted and its buffer unavailable. Normal verified stop may return a healthy owner to Ready for the next refresh. Direct row-start, DMA EOF and post-idle latch edges are now bound to the owned pins, not arbitrary callbacks. Preserve the three explicit 1 us latch guards. Vertical SPV remains with the shared I2C owner and will be wired in the frame integration. This is still a private implementation, not a live constructor or power activation path. Provenance: board resource map, pinned esp-hal GPIO public API, MIT MicroPython reference and previously validated timing requirements. No GPL source import. Physical pin levels, drive timing, and stop behavior require hardware validation.

## Complete native frame

The shared power lifecycle now owns the frame operation. The fixed scanner executes vertical-start timing, exactly 720 rows and the 230 us settle. Uniform frames encode one row once; image frames encode each top-to-bottom native row using the selected GrayPhase and DMA packing. Top-to-bottom row order follows the validated EPDPi native-frame observation, rather than the differently oriented MicroPython framebuffer. The conservative 500 ms per-frame deadline is a bring-up limit; bounded per-row and I2C operations remain required. Every frame checks live rails before and after the scan. SPV transitions use the same I2C owner and checked expander state as bias activation; the transport only handles direct timing and packed rows. Any frame failure retains the original error and cleanup report and latches the controller fault. The ESP32 transport implements the private scan-control and frame contracts. No public activation or hardware test yet. This uses ordinary single-row transfers even for uniform frames; the optimized repeated-frame path is deliberately deferred until functional validation. Original Apache-2.0 composition of existing modules.

DMA startup now explicitly waits for the FIFO readiness flag (`TX_REMPTY`, as used by the pinned HAL) with the same bounded deadline and descriptor-error checks, followed by a 1 us guard before establishing row-start signals and asserting TX_START. This removes dependence on incidental software timing. No hardware validation yet.
