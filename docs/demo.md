# On-device demo target

The dedicated Cargo example `demo` uses the public board and framebuffer API, with one 460800-byte packed Gray4 image in PSRAM and one internal SRAM DMA row buffer. There is no separate display driver or extra image allocation.

Build:

```sh
cargo +esp build --release --example demo --features demo --target xtensa-esp32-none-elf -Zbuild-std=core
```

The example is checked by target CI. Confirm the original full-flash backup and ROM recovery before flashing. This is unvalidated bring-up firmware, not a release. Perform a separate logic-only transport validation before first authorized powered testing.

UART0, 115200 baud. Boot initializes PSRAM and performs digital standby and detached transport preparation. No refresh at boot. Commands are exact complete lines:

- `STATUS`: print board state.
- `ARM DEMO NORMAL`: draw the native chart and refresh, only when Idle.
- `ARM DEMO INVERT`: draw its inverse and refresh, only when Idle.
- `RECOVER`: explicit containment attempt; does not rearm.

The chart has a white margin, black border, four distinct corner markers, eight native physical shade patches, one-pixel vertical and horizontal patterns, an 8-pixel checkerboard and black/striped bars. The host test checks shade values, orientation markers, native detail and exact bytewise inversion.

After refresh, serial reports elapsed microseconds, result and board state. Success requires verified digital shutdown, not measured physical rail voltage. Faults retain the board and prevent retries. No powered test has been performed. This minimal demo does not configure a custom watchdog policy; review watchdog and panic/reset behavior before powered validation. No external images or assets are used.
