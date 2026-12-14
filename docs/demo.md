# On-device demo target

Provide a dedicated Cargo example named `demo` (not a second display driver). Intended build command:

```sh
cargo +esp build --release --example demo --features demo --target xtensa-esp32-none-elf -Zbuild-std=core
```

The example will own the board resources, allocate one 460800-byte packed Gray4 image in PSRAM, and use the public `Inkplate5V2` and `Framebuffer` API. It must not bypass the production power and scan controller.

Test screen: native 1280×720, asymmetric orientation markers, eight large shade patches (including white and black), fine horizontal/vertical alternating patterns, checkerboard, a clean border and corner markers. Use a second inverted frame to detect retained images and repeated-refresh faults. No external image assets or additional full-size framebuffer.

Boot into digital preflight, report board state over serial, and wait for an explicit operator command before any powered refresh. Provide separate normal and inverted commands; no automatic powered refresh on reset, timeout, or error. Print elapsed refresh time, result, and shutdown evidence. On failure retain the board and report recovery, never retry automatically. Start with a logic-only transport validation before the first authorized powered demo. Verify the original full-flash backup and ROM recovery before flashing.

CI must compile the actual example for classic ESP32, without executing it on hardware. Host tests should verify the pattern layout. The demo remains to be implemented after the board API; the build command above is the intended target, not a claim that it already exists.
