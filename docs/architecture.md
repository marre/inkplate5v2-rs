# Architecture decision: minimal board support package

Status: accepted project direction, 2026-12-13. Public signatures remain provisional until compile-checked.

One Apache-2.0 no_std crate for Soldered Inkplate 5 Gen 2 (classic ESP32 WROVER-E, ED052TC4, TPS65186, PCAL6416A). First release implements the display, not a complete set of board peripherals. Compatible imported material retains its existing license.

## Boundaries

- Inkplate5V2 owns the board-specific resources it needs; the application retains unused MCU peripherals. Do not take the entire esp-hal Peripherals object or call esp_hal::init internally.
- BoardResources bundles typed display pins, I2S1, DMA_I2S1 and I2C0 with fixed board pin mapping. Exact lifetimes and DMA storage types must pass a target compile spike.
- One internal I2C and expander owner. Display, future battery, storage and GPIO functionality borrow that owner. No separate register caches or independently operating expander drivers.
- board.display() provides a short-lived exclusive mutable view of display operations; hardware remains owned by the board. No public raw panel power controls.
- Frame and Framebuffer are separate, host-testable borrowed image types. Caller supplies PSRAM; caller provides DMA-capable internal memory. No required heap allocator.
- Fixed blocking grayscale refresh, clear and explicit recovery. No previous-image storage needed. No public generic transport, refresh mode or waveform API.
- Networking, filesystem, image decoding, scheduling, watchdog ownership and actual deep-sleep entry stay with the application. Future board sleep preparation may coordinate supported peripherals only.

## Internal modules (provisional)

    src/
      lib.rs
      board.rs
      resources.rs
      framebuffer.rs
      error.rs
      display/
        mod.rs
        refresh.rs
        waveform/
        encoder.rs
        timing.rs
        i2s.rs
      hardware/
        mod.rs
        pcal6416a.rs
        tps65186.rs

Do not create empty modules for planned peripherals. Keep internal mock interfaces narrow. Gate actual ESP32 implementation separately from portable host image/encoder tests; do not make a host-only build pretend to drive hardware. Isolate unsafe register access and audit it; the current scaffold forbids unsafe code until that boundary is implemented.

## Safety and verification

Preflight must establish a verified digital idle/off state, not assume a fresh object implies fresh hardware. Handle retained state after reset. Every powered operation must attempt shutdown on failure, preserve original error plus cleanup status, and prevent further scan attempts after faults until explicit recovery succeeds. Bounded I2C/DMA waits and explicit timing guards are required. No factory VCOM or EEPROM modifications. Do not change unrelated expander bits, direction, pull or latch settings. No powered panel until staged logic and bias checks plus explicit operator authorization. Host tests and digital PGOOD do not prove physical voltage or edge timing. Keep existing validated performance and electrical behavior; optimization is later work.

See [API contract](api.md), [resource map](board-resources.md), [roadmap](roadmap.md), [provenance](provenance.md), and [authorship audit](epdpi-authorship-audit.md).

See [scan verification investigation](scan-verification.md) for proposed verification scopes and the four/five-transaction SPV trade-off. This is a design investigation, not a relaxation of the implemented safety contract.
