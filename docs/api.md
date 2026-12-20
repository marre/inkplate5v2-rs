# API contract

The crate is `no_std`, allocation-free and portable for image types. The
target board API is compiled for classic ESP32 (`xtensa-esp32-none-elf`)
with the `esp32` feature. Public raw I2C, GPIO, I2S register, power-rail or
waveform controls are not exposed.

## Features

| Feature | Purpose |
| --- | --- |
| default (none) | Portable `Framebuffer`, `Frame`, geometry and error types |
| `esp32` | Target board API, explicit 16-bit DMA refresh and power lifecycle |
| `demo` | Adds `esp-bootloader-esp-idf` for the ordinary serial example |
| `diagnostics` | Enables profiled refresh and routed logic-only diagnostics (`demo` implied) |

The retired experiment features (`encoded-demo`, `explicit-frame-demo`,
`explicit-input-controls`, `explicit-normal-control`, `explicit-optical-demo`,
`explicit-psram-80`, `explicit-uniform-logic`, `transport-profile`,
`iram-transport`, `lean-transport`) were removed in the consolidation. Their
evidence and older branches remain archived.

## Portable image API

- Fixed landscape 1280 x 720, packed Gray4, 640 bytes/row, 460,800 bytes
  (`FRAME_BYTES`), no row padding. High nibble is the left pixel; 0 black,
  15 white; adjacent pixel pairs address the eight physical shades.
- `Frame<'a>` is a checked immutable borrowed slice;
  `Framebuffer<'a>` is a checked mutable borrowed slice implementing
  `embedded_graphics_core::DrawTarget<Color = Gray4, Error = Infallible>`
  and `OriginDimensions`.
- `Framebuffer::new`, `Frame::from_bytes` reject wrong lengths without
  allocating/copying. `Framebuffer::as_frame` borrows without copying.
  `fill`, pixel writes, clipping and raw byte access preserve the layout.
  `BufferError` reports length mismatches.

## Target board API

```rust,ignore
let mut board = Inkplate5V2::new(BoardResources { /* typed tokens */ });
board.initialize()?;                        // preflight + checked standby
let mut fb = Framebuffer::new(psram_bytes)?; // application-owned PSRAM
board.display().refresh(fb.as_frame())?;    // blocking refresh + shutdown
board.display().recover();                   // containment; never rearms
```

- `BoardResources<'d>` holds the fixed board tokens: `i2c`, `sda`, `scl`,
  `i2s`, `dma_channel`, `cl`, `le`, `ckv`, `sph`, `d0`..`d7`. Unused
  peripherals/pins stay with the application. The BSP owns the static
  internal DMA arena/descriptors and board I2C/expander/PMIC; callers do not
  pass a DMA buffer. Memory/ownership: application supplies the 460,800-byte
  PSRAM framebuffer and any watchdog; the BSP uses static internal RAM for
  its DMA arena/descriptors and timing/LUT storage.
- `Inkplate5V2::new` is inert. `initialize()` performs bounded 400 kHz I2C
  preflight, retained-power containment/standby verification and detached
  scan preparation; it never energizes HV. On error the board retains its
  resources and `state()` is Faulted (`BoardInitError` Debug retains cause).
  A HAL I2C configuration failure consumes the I2C token (reset required).
- `BoardState` is `Uninitialized`, `Idle` or `Faulted`.
- `Display::refresh(Frame<'_>) -> Result<(), RefreshFailure>` performs one
  blocking 58-frame explicit 16-bit DMA full grayscale refresh under one
  verified power cycle: checked logic/bias ramp, geometry-specific CKV/SPV
  vertical start, 48 cleaning chains, 9 paced image phases, park frame,
  ordered shutdown and verified digital state. On success the board is Idle
  and the same instance accepts another refresh (persistent static DMA
  storage is reused only after verified stop/detach/shutdown). On failure the
  board is Faulted, primary and cleanup evidence is retained in `Debug`
  (`RefreshFailure`), cleanup was attempted, and no automatic retry occurs.
- `Display::recover() -> Option<RecoveryOutcome>` requests containment and
  prints/retains primary and cleanup outcomes. `digital_shutdown_verified()`
  is digital evidence only; recovery never clears Faulted or rearms. Returns
  None if no I2C owner exists.
- Calling `refresh` authorizes panel power-up; the application must provide
  an independent watchdog/reset policy before calling it.

### Diagnostics feature (not stable production API)

With `diagnostics`:

- `Display::refresh_profiled(Frame<'_>) -> Result<ExplicitRefreshReport, ExplicitRefreshFailure>`
  performs the same refresh and returns `RefreshProfile` (power-up, scan,
  shutdown, uniform/image frame groups; rail_before is nonzero only on frame
  0, shared boundary checks count in rail_after) and `CycleReport` (frame/
  block counts, ranges, refill/margin/late/handoff maxima). Returned only
  after verified shutdown.
- `Display::explicit_logic_check(Frame<'_>) -> Result<ExplicitLogicReport, ExplicitLogicFailure>`
  performs a routed logic-only check (logic supply + clock gate only; bias,
  OE, GMODE and SPV inactive): samples pad masks, executes one 30-block LUT4
  image frame and always ends Faulted with checked cleanup. Reset required.

## Timing and safety contract

- Fixed 58-frame plan, 16 MHz CL nominal (336/320/1 row split + 16 padding
  clocks), 24 us base row, 24-row paced image blocks (1911 us nominal,
  2120 us launch slots), 230 us settle, 15 s scan budget, 50 ms chain
  deadline, bounded I2C/DMA polls, 20 us launch-late and 10 us spin bounds,
  500 ms shutdown discharge dwell.
- The explicit SPV transition reads output/direction/input pairs before and
  after a masked port-0 write (six transactions); full polarity/latch/pull
  configuration checks remain at every frame boundary, so a configuration
  change between boundaries can escape until the next boundary. This is a
  documented review tradeoff, not an electrical qualification.
- Explicit-build `now_us` is in IRAM and still uses the pinned HAL LACT clock
  source; the paced LUT fill wrapper and word kernel are IRAM-resident. The
  first image phase pre-fills both 24-row slots during preparation and skips
  block-0 refill (progress and early-EOF observation remain active), moving
  post-draw PSRAM cache work out of the 1911 us producer budget. No shared
  clock configuration is modified.
- All failures stop further scan, suppress outputs, quiesce/detach and attempt
  ordered recovery while retaining primary and cleanup errors.

## Limitations

No physical pulse-width/setup/hold or analog rail measurements are available.
The ED052TC4 XSTL 240-period hold upper bound conflicts with the accepted
320-clock low window; see [panel timing](panel-timing.md). Temperature,
endurance, watchdog/reset-under-bias, Wi-Fi/interrupt coexistence and
deep-sleep behavior remain unverified. Final operator visual confirmation of
the consolidated outputs is pending.
