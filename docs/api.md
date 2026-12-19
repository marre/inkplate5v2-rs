# API contract

Portable image API implemented; board and display operations remain design proposals.

## Application example

```rust,ignore
let p = esp_hal::init(Default::default());
// Construct BoardResources from only the required fields of p.
// Allocate DMA-capable internal storage and a PSRAM image separately.
let mut board = Inkplate5V2::new(resources)?;
let mut fb = Framebuffer::new(image_bytes)?;
image.draw(&mut fb)?;
board.display().refresh(fb.as_frame())?;
```

The board constructor must not consume unused peripherals. Do not embed esp-hal initialization or allocation. Accept typed board resources, not arbitrary GPIO numbers or a preconfigured I2S driver whose configuration cannot be checked. Own I2C0 and the expander; later external I2C access should borrow the same owner and cannot bypass reserved addresses or register coordination. Do not lock in a public raw I2C accessor yet.

## Resource binding prototype

The target-only `esp32` feature exposes `BoardResources<'d>`, holding exactly the typed pin, I2C0, I2S1 and DMA channel tokens needed by the initial BSP plus a caller-supplied `DmaTxBuf`. The prototype bundles the DMA buffer with the resources rather than supplying it as a separate constructor argument. This is provisional.

`BoardResources::validate(&self)` rejects buffers with capacity below 336 bytes (320 drive bytes + 16 trailing clocks), without consuming resources or touching GPIO/I2C/I2S. The HAL buffer constructor remains responsible for DMA memory and descriptors. On failure, the caller retains all tokens and can replace the buffer. No `Inkplate5V2` constructor or hardware operation exists yet.

The target compile probe verifies partial moves from esp-hal Peripherals, leaving TIMG0 available to the caller. The host build keeps the image API portable. Check the target API with:

```sh
cargo +esp check --lib --features esp32 --target xtensa-esp32-none-elf -Zbuild-std=core
```

The next hardware integration must retain the validated ordering: configure only the I2C bus first, inspect/contain retained power, and do not enable display pads or configure live I2S outputs before preflight. The existing transport uses disconnected HAL pin placeholders and owns GPIO routing separately; do not replace this with an eager TxEightBits constructor. A consuming HAL constructor can fail after consuming a token; the eventual initialization error/recovery design must account for partially constructed state rather than promise recovery of all original tokens. Do not equate this capacity-only validation with board readiness.

## Image contract

- Fixed landscape 1280 x 720, row stride 640 bytes, exactly 460800 bytes, no row padding.
- Packed Gray4; high nibble is left pixel, low nibble is right pixel, 0 black and 15 white. Adjacent pairs map to the eight supported physical shades. This is a logical input layout, not DMA ordering.
- Frame<'a> is a checked immutable borrowed slice; Framebuffer<'a> is a checked mutable borrowed slice and implements embedded_graphics_core DrawTarget<Color = Gray4, Error = Infallible> and OriginDimensions. No rotation or dirty tracking in v0.1.
- Constructors reject incorrect lengths, do not allocate and do not silently initialize or truncate existing image data. Explicit fill/clear sets pixels. Clipped drawing is infallible; raw slice access preserves length.
- Framebuffer::as_frame borrows immutably without copying; Frame::from_bytes allows direct refresh of correctly formatted downloaded images. Frame::as_bytes and Framebuffer::as_bytes/as_bytes_mut expose the documented layout. Pixel access uses embedded-graphics Point and Gray4; out-of-bounds reads return None, writes clip. Framebuffer::fill sets every logical pixel.
- Test exact length, row edges, nibble preservation, clipping, color mapping, fill, and zero-copy borrow behavior on host.

## Initial power observation

The private power module reads output latches, direction, polarity, input-latch settings and input levels through the shared I2C owner. It distinguishes an inactive candidate, possibly active signals and unreliable input configuration. An inactive candidate is **not** an off-state proof or authorization to configure display GPIOs. PGOOD is a digital signal; low can also indicate a fault or partial rails. Snapshot transactions are not atomic and input-port reads may acknowledge expander interrupts. Future recovery must perform explicit containment, rail-state checks and verified shutdown. The internal recovery path now combines ordered deassertion, bounded PMIC discharge polling, guarded logic-supply shutdown after settling, best-effort WAKEUP and clock-gate deassertion and final digital checks. It is not called by a board constructor yet. All errors are retained and a successful recovery does not authorize refresh; explicit reinitialization remains necessary. Unknown directions are not reconfigured in this path. A separate cold-start preparation primitive accepts only an inactive candidate, preloads and verifies low output latches before configuring display-owned pins as outputs, and verifies the resulting digital state. It never asserts WAKEUP or accesses the PMIC; a subsequent standby check is required. Any error must retain ownership and fault the board.

## Display lifecycle

Proposed methods: Inkplate5V2::new, board.display(), Display::refresh(Frame<'_>), Display::clear(), Display::recover(), and Display::last_refresh_stats(). Names and resource lifetimes are not frozen yet. Refresh is blocking and returns only after digital shutdown verification or an error. It cleans the entire panel before drawing, does not depend on a prior frame, and does not mutate the source. Clear is a real panel update, not merely a framebuffer fill.

Initialization must never energize HV. Establish a checked idle state; if retained power is detected, attempt only a reviewed recovery path. No scan until recovery and preflight succeed. A failed initialization must not silently lose ownership of possibly live hardware: compile and review a resource-retaining error or a two-stage constructor before selecting the final signature. Do not expose release until verified shutdown and ownership-return semantics are designed; Drop is not a substitute for fallible hardware cleanup. Explicit recovery may fail; faulted is not equivalent to off. Record both primary error and cleanup result; no raw public GPIO or PMIC mutation. Stats are diagnostic data, not safety evidence.

## Dependency and integration gates

Keep the known validated esp-hal revision 7d89defe15b838fd0171f168c84c5d684748b65a initially. Released esp-hal 1.2.0 documents classic ESP32 I2sParallel, but register, DMA buffer and lifetime compatibility need a compile spike and hardware regression before switching. Pin exact tested dependency revisions and preserve notices. Use embedded-graphics-core for the image adapter, not an owned full-frame array. Do not expose more unstable HAL types than required by resource handoff.

Test with caller-owned Wi-Fi, timers and watchdog resources. Validate timing under realistic interrupt load; never disable interrupts for a complete refresh. App must configure watchdog for bounded refresh/recovery and supervise reset. Deep-sleep entry remains application responsibility, and the next boot must recheck retained panel state. No board-wide sleep method until its peripheral contract is implemented.

The guarded standby inspection requires fresh prepared controls, asserts only WAKEUP, verifies digital PMIC standby (ENABLE=0 and both power-good indicators low), attempts sleep even after uncertain wake writes, and verifies the final prepared state. It retains separate standby and sleep outcomes. It is not connected to the constructor and does not enable logic or high voltage.

The internal owning lifecycle now holds the bus and scan controller together. It transitions to Faulted before each fallible active operation, requires fresh rail verification before each frame, and retains the resources and separate primary/cleanup outcomes. A normal verified shutdown returns to Idle; recovery does not automatically rearm. The scan implementation must start detached, establish powered idle after logic activation, and attempt stop and pad detachment even on failure. This internal contract is not yet a public board API or a target transport implementation.

The owning controller now implements the complete blocking refresh: one verified power-up, 48 cleaning frames, nine image frames and one final park frame, followed by checked shutdown. Every frame retains its individual safety checks. The initial scan-only deadline is 15 seconds, checked at frame boundaries, in addition to the per-frame and hardware transaction deadlines; recovery is independently bounded. A failure reports the zero-based frame index and step, or the number of completed frames on a scan deadline, retaining the primary and cleanup outcomes. No automatic retries or second framebuffer. Public construction, hardware validation and diagnostics remain outstanding. The 15-second budget is a conservative bring-up choice, not a measured refresh duration.

## Target board API

`Inkplate5V2::new(resources)` is inert; `board.initialize()` performs bounded 400 kHz I2C preflight and checked standby, followed by detached transport preparation. This two-stage API retains the board object on failure. A HAL I2C configuration failure consumes the I2C token (HAL API limitation); all untouched scan and I2C pin tokens remain held, and reset is required. `board.state()` exposes Uninitialized, Idle or Faulted. `board.display().refresh(frame)` uses the full production refresh and returns only after checked shutdown or a retained error; `recover()` attempts containment without rearming. Detailed error evidence is available in Debug output. No public raw bus, release, or power operations. Initial bring-up requires explicit operator authorization before refresh; initial successful powered results and remaining validation gaps are recorded in [testing.md](testing.md#first-powered-hardware-result). Clear convenience and stats may be added after initial validation.


## Explicit optical proof-of-concept demo API

The opt-in `explicit-optical-demo` feature adds two hidden/demo-only
methods on `Display`, retaining the board ownership and failure model:

- `refresh_explicit_profiled(Frame<'_>) -> Result<ExplicitRefreshReport, ExplicitRefreshFailure>`
  performs one blocking 58-frame refresh using the powered explicit engine. It uses the existing verified logic/bias/rail and shutdown lifecycle and returns profile groups plus `CycleReport` scheduling metrics only after verified digital shutdown. The HAL DMA storage is initialized once per boot; after verified shutdown plus confirmed stop/detach the active session ends, the board returns to Idle and another explicit refresh reuses that persistent storage; a fault remains Faulted and requires reset. This is an explicitly armed PoC entry point, not a production default; initial powered use requires operator authorization.
- `explicit_logic_check(Frame<'_>) -> Result<ExplicitLogicReport, ExplicitLogicFailure>`
  runs the routed logic-only self-check with bias/OE/GMODE/SPV inactive and always ends Faulted with checked cleanup; reset is required afterwards. It reports sampled pad masks, the 30-block image count and scheduling margins.

Both methods require `explicit-optical-demo`, which forces the Normal
single-core 40 MHz PSRAM profile and LUT4 encoding; enabling
`explicit-psram-80` with it is a compile error. Neither method is part of
the stable production API or a claim of electrical validation. The
existing `refresh()`/`refresh_profiled()` fallback and detached experiment
guards remain unchanged.
