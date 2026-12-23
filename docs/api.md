# API contract

The crate is `no_std`, allocation-free and portable for image types. The
target board API is compiled for classic ESP32 (`xtensa-esp32-none-elf`)
with the `esp32` feature. Public raw I2C, GPIO, I2S register, power-rail or
waveform controls are not exposed.

## Features

| Feature | Purpose |
| --- | --- |
| default (none) | Portable `Framebuffer`, `Frame`, geometry and error types |
| `defmt` | Optional formatting for errors, state and diagnostic values; forwards to an already selected esp-hal; no global logger or runtime |
| `defmt-demo` | Experimental application-owned logging example, panel-off only; see [logging](logging.md) |
| `esp32` | Target board API, explicit 16-bit DMA refresh and power lifecycle |
| `demo` | Adds `esp-bootloader-esp-idf` for the ordinary serial example |
| `diagnostics` | Enables profiled refresh and routed logic-only diagnostics (`demo` implied) |
| `embassy` | Adds pinned esp-rtos/Embassy runtime crates plus the opt-in compatibility and async display examples (`demo` implied); the core BSP and async display API remain runtime-independent |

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
  peripherals/pins stay with the application. Token collection is inert: it
  does not configure GPIO, I2C, I2S, DMA or panel power.
- `pgood_interrupt: Option<PgoodInterruptResources<'d>>` is the explicit
  optional transfer of `IO_MUX` + `GPIO34` for the JP6 expander-INT path.
  `None` selects the validated polled supervision path and leaves GPIO34 and
  the shared GPIO interrupt dispatcher with the application. `Some` registers
  one BSP-owned shared GPIO handler and selects the supported simple
  IRQ-supervised cached-SPV scan policy; it is selected once before any
  power-up and is not switched mid-session. Do not supply these tokens if the
  application uses GPIO interrupts concurrently: one shared dispatcher is
  registered globally. The diagnostics demo's boot prompt (`INIT POLLED` /
  `INIT IRQ` normal simple / `INIT SHADOW` archived comparison, selected before
  initialization) is a measurement surface, not a production per-session API.
  See [PGOOD supervision](pgood-supervision.md).
- The BSP owns the static
  internal DMA arena/descriptors and board I2C/expander/PMIC; callers do not
  pass a DMA buffer. Memory/ownership: application supplies the 460,800-byte
  PSRAM framebuffer, `CPU_CTRL` and any watchdog; the BSP uses static internal
  RAM for its DMA arena/descriptors and timing/LUT storage. Use an independent
  reset supervisor such as the RTC WDT. Do not use the TIMG1 watchdog when the
  selected HAL's cache-livelock workaround can run (PSRAM mapped and APP core
  running); the HAL then owns TIMG1 stage 0 and level-4 CPU interrupt 24.
  If the application configures PSRAM itself, note that esp-hal 1.3.0 defaults
  to `LowHigh`; the demo explicitly selects `Normal` to keep the validated
  single-core 4 MiB mapping.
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
  ordered shutdown and verified digital state. When IRQ tokens were supplied,
  the normal path arms after verified stable bias and before OE, writes one
  verified cached SPV value per transition with bounded IRQ line/sticky
  checkpoints (no intermediate frame audits or healthy-path input ACKs), runs
  one final full monitored audit, and disarms with masked/unlatched
  configuration restore before shutdown. Without IRQ tokens the validated
  polled path keeps its frame-boundary checks and six-transaction SPV
  transitions. Any unexplained event, uncertain read/write, plan invalidation,
  failed disarm or failed final audit fails closed; all existing waveform,
  timing guards and the 500 ms dwell remain. Accepted residual coverage
  trade-offs (deferred non-PGOOD/expander-POR detection to final audit; no
  in-scan heartbeat) are documented in [PGOOD supervision](pgood-supervision.md).
  On success the board is Idle and the same instance accepts another refresh
  (persistent static DMA storage is reused only after verified
  stop/detach/shutdown). On failure the board is Faulted, primary and cleanup
  evidence is retained in `Debug` (`RefreshFailure`), cleanup was attempted,
  and no automatic retry occurs.
- `Display::recover() -> Option<RecoveryOutcome>` requests containment and
  prints/retains primary and cleanup outcomes. `digital_shutdown_verified()`
  is digital evidence only; recovery never clears Faulted or rearms. Returns
  None if no I2C owner exists.
- Calling `refresh` authorizes panel power-up; the application must provide
  an independent watchdog/reset policy before calling it. A reset, including
  the RTC WDT `ResetSystem`, is not proof of safe panel power-down; boot
  containment and retained-power inspection remain mandatory.

### Diagnostics feature (not stable production API)

With `diagnostics`:

- `Display::refresh_profiled(Frame<'_>) -> Result<ExplicitRefreshReport, ExplicitRefreshFailure>`
  performs the same refresh and returns `RefreshProfile` (power-up, scan,
  shutdown, uniform/image frame groups; rail_before is nonzero only on frame
  0, shared boundary checks count in rail_after), `CycleReport` (frame/
  block counts, ranges, refill/margin/late/handoff maxima),
  `SupervisionReport` (selected mode, `simple_scan`, arm/disarm/checkpoint/
  input/line-check counts and event count for the latest session; polled
  mode reports zero counts), and `TransactionProfile` (per-phase I2C
  transaction counts and measured arm/disarm timing). Failure evidence
  retains line cycle timestamps. Returned only after verified shutdown.
- `Inkplate5V2::initialize_shadow_irq()` is a diagnostics-only comparison
  selector for the archived IRQ-shadow control; it requires the optional IRQ
  tokens (`IrqRequired` otherwise). Normal applications must use
  `initialize`, which selects the supported simple IRQ policy when tokens are
  supplied and polled when omitted. Never switch modes under bias.
- `Display::explicit_logic_check(Frame<'_>) -> Result<ExplicitLogicReport, ExplicitLogicFailure>`
  performs a routed logic-only check (logic supply + clock gate only; bias,
  OE, GMODE and SPV inactive): samples pad masks, executes one 30-block LUT4
  image frame and always ends Faulted with checked cleanup. Reset required.
- `Display::explicit_pgood_fixture(Frame<'_>) -> Result<PgoodFixtureReport, ExplicitPgoodFixtureFailure>`
  is diagnostics-only and panel-off: it requires Idle, supplied IRQ resources
  and an unarmed supervisor; uses the unconnected P1.7 weak-pull stimulus to
  exercise the production GPIO34 ISR/sticky path, status-before-input ACK,
  masking-active capture and restoration, then exercises the production
  transport-abort callback in a logic-only stage. It never enables panel
  bias/OE/GMODE/SPV; success ends Faulted with verified cleanup and errors
  retain the primary/restoration outcome in Faulted (reset required).
  Unavailable in polled mode. See
  [fixture evidence](evidence/pgood-fixture-ab/README.md).

## Timing and safety contract

- Fixed 58-frame plan, 16 MHz CL nominal (336/320/1 row split + 16 padding
  clocks), 24 us base row, 24-row paced image blocks (1911 us nominal,
  2120 us launch slots), 230 us settle, 15 s scan budget, 50 ms chain
  deadline, bounded I2C/DMA polls, 20 us launch-late and 10 us spin bounds,
  500 ms shutdown discharge dwell.
- The normal IRQ path writes one verified cached SPV byte per transition with
  line/sticky checkpoints (116 writes for 58 frames, no input ACK or
  intermediate frame audit) and one final full audit; the polled path keeps
  the six-transaction SPV transition (read output/direction/input, masked
  write, read output/input) and full frame-boundary checks. Polarity/latch/
  pull/config changes between checks can be deferred to the final audit in the
  IRQ policy; the maintainer accepted that documented trade-off with no
  in-scan heartbeat. This is not an electrical qualification.
- IRQ supervision is input latch/mask/pull setup plus a bounded IRAM sticky
  ISR and GPIO34 token ownership; it is not a hardware interlock. Host tests
  and target compilation do not establish physical interrupt timing, fault
  latency, electrical pull-up integrity or analog behavior. The exact tested
  `590b88d` optical normal path was visually accepted by the operator; the
  final consolidated `3e5b475` ELF was staged and powered-verified separately
  without a new visual observation, and no powered-fault/analog qualification
  is claimed.
- Explicit-build `now_us` is in IRAM and still uses the pinned HAL LACT clock
  source; the paced LUT fill wrapper and word kernel are IRAM-resident. First
  image phase pre-fills both 24-row slots before vertical start and skips
  block-0 refill (progress and early-EOF observation remain active), moving
  post-draw cache work out of the 1911 us producer budget. No shared
  clock configuration is modified.
- The P1.7/GPIO34 fixture and same-ELF A/B on `8f74f1a` are digital evidence
  only; async mid-DMA stimulus/edge latency, analog rails, optical output and
  a hardware interlock remain unverified. The simplified hybrid policy in
  [PGOOD supervision](pgood-supervision.md) is a proposal, not an enabled
  mode; the current production paths keep all existing checks.
- All failures stop further scan, suppress outputs, quiesce/detach and attempt
  ordered recovery while retaining primary and cleanup errors.

## Limitations

No physical pulse-width/setup/hold or analog rail measurements are available.
The ED052TC4 XSTL 240-period hold upper bound conflicts with the accepted
320-clock low window; see [panel timing](panel-timing.md). Final consolidated
longer-term physical/async/analog gates remain documented in [PGOOD
supervision](pgood-supervision.md); no powered authorization follows from
host or target-compile checks. The normal IRQ path deliberately defers
expander POR/mask-loss/stuck-high and missed non-PGOOD PMIC detection to the
final audit without a heartbeat; that maintainer-accepted coverage trade-off
is not an analog or hardware-safety claim. Temperature, endurance,
watchdog/reset-under-bias, Wi-Fi/interrupt coexistence and deep-sleep behavior
remain unverified.

## Async display API (target, runtime-independent)

The target build also exports an allocation-free worker/client API with no executor, allocator or runtime crate dependency; see [async-display.md](async-display.md). Applications supply a `DisplayWait` async timer (extending `embedded_hal::delay::DelayNs` for the remaining short blocking waits) and a `DisplayClock`; the opt-in Embassy example provides a thin adapter. `DisplayWorker` owns the exclusive controller and transferred static framebuffer from accepted submission through terminal `Ready` or fault cleanup; `DisplayClient` uses bounded single-operation storage and a four-entry event ring with explicit `Busy`/frame return. `Ready` is never reported from `ScanComplete`, timer expiry or reset alone; `Fault` records whether containment was digitally verified, latches sticky fault, and requires explicit `submit_recover` (which never rearms). Dropping a waiter, timeout/select future, client or consumer never cancels the operation; cancellation is accepted only while queued and explicitly rejected with the active phase otherwise. Terminal failures/recovery retain a bounded allocation-free `FailureReport`; rejected worker construction returns the original board in `WorkerRejected`; each recovery attempt replaces containment evidence from that attempt while the fault latch stays sticky; completion/event waiting supports up to four concurrent waiters per registry and reports TooManyWaiters on saturation. The blocking API is unchanged.
