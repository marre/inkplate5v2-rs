# On-device demo target

The dedicated Cargo example `demo` uses the public board and framebuffer API, with one 460800-byte packed Gray4 image in PSRAM and one internal SRAM DMA row buffer. There is no separate display driver or extra image allocation.

Build:

```sh
cargo +esp build --release --example demo --features demo --target xtensa-esp32-none-elf -Zbuild-std=core
```

The example is checked by target CI. Confirm the original full-flash backup and ROM recovery before flashing. This is unvalidated bring-up firmware, not a release. Perform the logic-only transport check and verify physical timing before first authorized powered testing.

UART0, 115200 baud. Boot initializes PSRAM and performs digital standby and detached transport preparation. No refresh at boot. Commands are exact complete lines:

- `STATUS`: print board state.
- `ARM LOGIC CHECK`: run 32 fixed rows with only panel logic enabled; required once per boot before powered demo.
- `ARM DEMO NORMAL`: draw the native chart and refresh, only when Idle and the logic check has passed.
- `ARM DEMO INVERT`: draw its inverse and refresh, only when Idle.
- `RECOVER`: explicit containment attempt; does not rearm.

The chart has a white margin, black border, four distinct corner markers, eight native physical shade patches, one-pixel vertical and horizontal patterns, an 8-pixel checkerboard and black/striped bars. The host test checks shade values, orientation markers, native detail and exact bytewise inversion.

After refresh, serial reports elapsed microseconds, result and board state. Success requires verified digital shutdown, not measured physical rail voltage. Faults retain the board and prevent retries. No powered test has been performed. This minimal demo does not configure a custom watchdog policy; review watchdog and panic/reset behavior before powered validation. No external images or assets are used.

## First hardware session

1. Build and flash the example only after CI and independent review of the exact commit, and confirmation of flash backup/recovery. Record the commit SHA and boot output. No automatic powered refresh.
2. Send `ARM LOGIC CHECK`. The diagnostic uses the production DMA and GPIO path with WAKEUP and logic supply on, but leaves OE, GMODE, SPV, PWRUP and VCOM low. It sends 32 rows cycling AA, 55, 00 and FF and verifies the logic-only state around every row. Three exclusively owned PCNT units count CL rising edges, CL rising edges while SPH is low, and LE rising edges at the ESP32 pads. Each row must match 336/320/1; a mismatch reports the zero-based row index and measured counts, attempts containment and latches the fault. The counters are disconnected afterwards and are not used in ordinary refresh. It requires verified digital shutdown before reporting success. On error, stop and retain the complete serial log; no retries.
3. Compare CL, SPH and LE at the pads using suitable measurement equipment (expected 336 CL cycles per row, 320 while SPH low, one LE pulse). Check actual rail voltages and timing against the validated board baseline. The PCNT results measure edge counts, not pulse width, setup/hold, rail voltage or signal integrity. Use external measurements as needed; a successful count check alone is not authorization for bias testing.
4. Only after independent logic-only validation and watchdog/panic behavior review, explicitly authorize a powered test with `ARM DEMO NORMAL`, followed by `ARM DEMO INVERT` if successful. Record appearance, timings and digital shutdown evidence. A failed operation requires containment and investigation, not automatic retry.

Counter implementation uses only the pinned esp-hal PCNT Unit and frozen GPIO input-route APIs. No additional pins, raw register writes, or changes to the normal display resource bundle. Counter input routing occurs only after checked logic activation; pad detachment and power containment remain the responsibility of the production lifecycle. The expected counts are the previously validated regression values, not yet measurements from this BSP.
