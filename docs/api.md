# API contract

The crate is `no_std`, allocation-free and portable for image types. The
target board API is compiled for classic ESP32 (`xtensa-esp32-none-elf`)
with the `esp32` feature. Public raw I2C, GPIO, I2S register, power-rail or
waveform controls are not exposed.

## Features

| Feature | Purpose |
| --- | --- |
| default (none) | Portable `Framebuffer`, `Frame`, geometry and error types |
| `defmt` | Optional formatting for BSP errors, state and diagnostic values; no HAL log forwarding, global logger or runtime; see [logging](logging.md) |
| `esp32` | Target board API, explicit 16-bit DMA refresh and power lifecycle |
| `demo` | Adds `esp-bootloader-esp-idf` for the ordinary serial example |
| `diagnostics` | Enables profiled refresh and routed logic-only diagnostics (`demo` implied) |
| `embassy` | Adds pinned esp-rtos/Embassy runtime crates plus the opt-in compatibility and async display examples (`demo` implied); the core BSP and async display API remain runtime-independent |

The retired experiment features (`encoded-demo`, `explicit-frame-demo`,
`explicit-input-controls`, `explicit-normal-control`, `explicit-optical-demo`,
`explicit-psram-80`, `explicit-uniform-logic`, `transport-profile`,
`iram-transport`, `lean-transport`) were removed in the consolidation. Their
evidence and older branches remain archived. PSRAM profile selection is a
typed startup parameter (not a Cargo feature).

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
let profile = PsramProfile::default();       // Normal80MHz; explicit Normal40MHz rollback
let psram = Psram::new(p.PSRAM, profile.config()); // application-owned HAL PSRAM init
let (ptr, capacity) = psram.raw_parts();
let verified = profile.verify()?;            // fail closed on clock/mapping mismatch
let mut board = Inkplate5V2::new_with_profile(
    BoardResources { /* typed tokens */ },
    verified,
);
board.initialize()?;                        // preflight + checked standby
let mut fb = Framebuffer::new(psram_bytes)?; // application-owned PSRAM
board.display().refresh(fb.as_frame())?;    // blocking refresh + shutdown
board.display().recover();                   // containment; never rearms
```

- `PsramProfile` selects one single-core Normal PSRAM operating profile once
  at startup, before board initialization: `Normal80MHz` (BSP default; HAL
  `PsramCacheF80mS80m`, 60 us in-block target) and `Normal40MHz` (explicit
  conservative/compatibility option; HAL `PsramCacheF80mS40m`, existing
  79.625 us target). `PsramProfile::config()` returns the HAL-owned
  `PsramConfig` with `AutoDetect` size and Normal mapping; the application
  retains ownership of `Psram::new` and no shared clock is changed by the
  BSP. `PsramProfile::verify()` reads SPI0/DPORT and returns the private
  `VerifiedPsramProfile` token only when the mapping and cache-speed
  readback match. `Inkplate5V2::new_with_profile(resources, verified)` is
  the production constructor; the profile is fixed before initialization
  and never changes under bias or at runtime. The legacy infallible
  `Inkplate5V2::new(resources)` retains the 40 MHz 79.625 us timing schedule
  so an existing caller with 40 MHz PSRAM does not silently acquire the
  60 us cadence; new applications should use `new_with_profile` with
  `PsramProfile::default()` or an explicitly verified `Normal40MHz` token.
  Verify actual board/module scope and #91 profile qualification before
  relying on 80 MHz; no runtime clock or profile switching is supported.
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
  performs the same refresh with the startup-selected cadence and returns `RefreshProfile` (power-up, scan,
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
- `Display::explicit_logic_check_counted(Frame<'_>, &mut PadCounters<'_>) -> Result<ExplicitLogicReport, ExplicitLogicFailure>`
  runs the same panel-off logic-only lifecycle with application-owned
  `PadCounters` (constructed from five otherwise unused `PCNT0_UNIT*`
  tokens). It uses only the HAL's frozen read-only peripheral input route,
  steals no pin ownership and leaves bias/OE/GMODE/SPV inactive. Each block's
  exact CL, SPH-low, LE and D0/D1 data-high counts are compared against the
  encoded row stream; `PadCounters::report()` returns block/row totals,
  actual and expected counts, mismatch count, and the captured refill
  distribution (`refill_samples`, min/mean/p50/p95/p99/max microseconds).
  Call `pad_counters.disconnect()` after the terminal check. The counted
  diagnostic adds instrumentation/precomputation overhead and is not a
  production cadence or optical measurement; return to normal logic checks/
  refresh after reset. Reset required; errors retain primary and cleanup
  evidence with terminal Faulted.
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
  clocks), 24 us base row, 24-row paced image blocks with selected profile
  schedule: default 80 MHz Normal PSRAM uses 60 us in-block target
  (1440 us block, 1649 us launch slots); explicit 40 MHz Normal PSRAM keeps
  the existing 79.625 us target (1911 us block, 2120 us slots). The 209 us
  nominal slot gap, grammar/row data, 230 us settle, 15 s scan budget,
  50 ms chain deadline, bounded I2C/DMA polls, 20 us launch-late, 10 us spin,
  progress-stall and 500 ms shutdown discharge dwell are unchanged for both
  profiles.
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
  post-draw cache work out of the selected profile's producer window
  (1440 us at 80 MHz or 1911 us at 40 MHz). The bounded launch-target spin
  is IRAM-resident beside `now_us` so a post-PSRAM flash cache miss cannot
  consume the documented 10 us spin envelope. No shared clock configuration
  is modified.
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
320-clock low window; see [panel timing](panel-timing.md). The 80 MHz default
profile changes CKV-low dwell (60 us in-block target) and requires separate
powered/optical qualification (normal/invert and representative grayscale
refreshes with verified shutdown) under separate operator authorization;
issue #91 owns production operating-profile qualification and this PR does
not waive that gate. Board/module scope is the specified Inkplate 5 Gen 2
WROVER-E (4 MiB mapped Normal window); physical PSRAM ID, voltage/temperature
margins, energy-per-refresh (no suitable instrumentation) and long-duration
stability remain unqualified. The legacy 40 MHz/79.625 us path remains the
explicit rollback; no runtime clock switching is supported. Final
consolidated longer-term physical/async/analog gates remain documented in
[PGOOD supervision](pgood-supervision.md); no powered authorization follows
from host or target-compile checks. The normal IRQ path deliberately defers
expander POR/mask-loss/stuck-high and missed non-PGOOD PMIC detection to the
final audit without a heartbeat; that maintainer-accepted coverage trade-off
is not an analog or hardware-safety claim. Temperature, endurance,
watchdog/reset-under-bias, Wi-Fi/interrupt coexistence and deep-sleep behavior
remain unverified.

## Async display API (target, runtime-independent)

The target build also exports an allocation-free worker/client API with no executor, allocator or runtime crate dependency; see [async-display.md](async-display.md). Applications supply a `DisplayWait` async timer (extending `embedded_hal::delay::DelayNs` for the remaining short blocking waits) and a `DisplayClock`; the opt-in Embassy example provides a thin adapter. `DisplayWorker` owns the exclusive controller and transferred static framebuffer from accepted submission through terminal `Ready` or fault cleanup; `DisplayClient` uses bounded single-operation storage and a four-entry event ring with explicit `Busy`/frame return. `Ready` is never reported from `ScanComplete`, timer expiry or reset alone; `Fault` records whether containment was digitally verified, latches sticky fault, and requires explicit `submit_recover` (which never rearms). Dropping a waiter, timeout/select future, client or consumer never cancels the operation; cancellation is accepted only while queued and explicitly rejected with the active phase otherwise. Terminal failures/recovery retain a bounded allocation-free `FailureReport`; rejected worker construction returns the original board in `WorkerRejected`; each recovery attempt replaces containment evidence from that attempt while the fault latch stays sticky; completion/event waiting supports up to four concurrent waiters per registry and reports TooManyWaiters on saturation. The blocking API is unchanged.
