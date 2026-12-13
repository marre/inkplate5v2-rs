# API contract

Portable image API implemented; board and display operations remain design proposals.

## Application example

```rust,ignore
let p = esp_hal::init(Default::default());
// Construct BoardResources from only the required fields of p.
// Allocate DMA-capable internal storage and a PSRAM image separately.
let mut board = Inkplate5V2::new(resources, dma)?;
let mut fb = Framebuffer::new(image_bytes)?;
image.draw(&mut fb)?;
board.display().refresh(fb.as_frame())?;
```

The board constructor must not consume unused peripherals. Do not embed esp-hal initialization or allocation. Accept typed board resources, not arbitrary GPIO numbers or a preconfigured I2S driver whose configuration cannot be checked. Own I2C0 and the expander; later external I2C access should borrow the same owner and cannot bypass reserved addresses or register coordination. Do not lock in a public raw I2C accessor yet.

## Image contract

- Fixed landscape 1280 x 720, row stride 640 bytes, exactly 460800 bytes, no row padding.
- Packed Gray4; high nibble is left pixel, low nibble is right pixel, 0 black and 15 white. Adjacent pairs map to the eight supported physical shades. This is a logical input layout, not DMA ordering.
- Frame<'a> is a checked immutable borrowed slice; Framebuffer<'a> is a checked mutable borrowed slice and implements embedded_graphics_core DrawTarget<Color = Gray4, Error = Infallible> and OriginDimensions. No rotation or dirty tracking in v0.1.
- Constructors reject incorrect lengths, do not allocate and do not silently initialize or truncate existing image data. Explicit fill/clear sets pixels. Clipped drawing is infallible; raw slice access preserves length.
- Framebuffer::as_frame borrows immutably without copying; Frame::from_bytes allows direct refresh of correctly formatted downloaded images. Frame::as_bytes and Framebuffer::as_bytes/as_bytes_mut expose the documented layout. Pixel access uses embedded-graphics Point and Gray4; out-of-bounds reads return None, writes clip. Framebuffer::fill sets every logical pixel.
- Test exact length, row edges, nibble preservation, clipping, color mapping, fill, and zero-copy borrow behavior on host.

## Display lifecycle

Proposed methods: Inkplate5V2::new, board.display(), Display::refresh(Frame<'_>), Display::clear(), Display::recover(), and Display::last_refresh_stats(). Names and resource lifetimes are not frozen yet. Refresh is blocking and returns only after digital shutdown verification or an error. It cleans the entire panel before drawing, does not depend on a prior frame, and does not mutate the source. Clear is a real panel update, not merely a framebuffer fill.

Initialization must never energize HV. Establish a checked idle state; if retained power is detected, attempt only a reviewed recovery path. No scan until recovery and preflight succeed. A failed initialization must not silently lose ownership of possibly live hardware: compile and review a resource-retaining error or a two-stage constructor before selecting the final signature. Do not expose release until verified shutdown and ownership-return semantics are designed; Drop is not a substitute for fallible hardware cleanup. Explicit recovery may fail; faulted is not equivalent to off. Record both primary error and cleanup result; no raw public GPIO or PMIC mutation. Stats are diagnostic data, not safety evidence.

## Dependency and integration gates

Keep the known validated esp-hal revision 7d89defe15b838fd0171f168c84c5d684748b65a initially. Released esp-hal 1.2.0 documents classic ESP32 I2sParallel, but register, DMA buffer and lifetime compatibility need a compile spike and hardware regression before switching. Pin exact tested dependency revisions and preserve notices. Use embedded-graphics-core for the image adapter, not an owned full-frame array. Do not expose more unstable HAL types than required by resource handoff.

Test with caller-owned Wi-Fi, timers and watchdog resources. Validate timing under realistic interrupt load; never disable interrupts for a complete refresh. App must configure watchdog for bounded refresh/recovery and supervise reset. Deep-sleep entry remains application responsibility, and the next boot must recheck retained panel state. No board-wide sleep method until its peripheral contract is implemented.
