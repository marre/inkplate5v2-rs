# Architecture

Status: current single-board driver (2026-12-20). The explicit 16-bit I2S1
DMA full-grayscale refresh is the only supported display path; the native
8-bit transport and experiment surfaces were retired in the consolidated
integration tree. Historical rationale is in [HISTORY.md](../HISTORY.md) and
[archive](archive.md).

## Boundaries

- `Inkplate5V2` owns the display board I2C0/expander/PMIC, I2S1/DMA
  peripheral guards and all display pads. The application retains unused
  peripherals, allocates the PSRAM framebuffer and supervises watchdog/reset.
- One internal I2C owner (400 kHz) and one expander/PMIC state machine; no
  raw bus, release or power API is public.
- `Framebuffer`/`Frame` are portable borrowed image views with no allocator.
- Blocking full refresh only: no partial refresh, async engine, other panels
  or generic transport abstraction. `diagnostics` is an opt-in build surface,
  not a second driver.

## Modules

```
src/
  lib.rs             public exports; feature gating
  framebuffer.rs     Gray4 image views + embedded-graphics target
  resources.rs       typed board peripheral tokens
  board.rs           Initialize/Display/refresh/recover/state; diagnostics hooks
  waveform/          MIT-derived waveform table + positioned pair tables
  scanline.rs        row bit reversal + test reference packer
  explicit_frame.rs  row stream format, uniform/image plan, LUT4 fill
    cadence.rs       paced slots, progress watchdog, timing bounds
    word.rs          positioned LUT4 kernel/tables
  refresh_plan.rs    48 cleaning + 9 image + 1 park fixed plan
  timing.rs          vertical-start/row/settle step sequences
  dma_poll.rs        bounded DMA idle/EOF polling with finite cap
  power.rs           expander snapshot/observation/latch policy
    pgood.rs, cold_start.rs, standby.rs, logic.rs, bias.rs,
    containment.rs, discharge.rs, recovery.rs
    lifecycle.rs     controller state, preparation, cleanup/recovery
    lifecycle/optical.rs  explicit refresh orchestration + diagnostics
  transport.rs       DetachedScan/ScanSlot, persistent session DMA state
    transport/pins.rs       board GPIO routing, CKV GPIO/I2S handover
    transport/registers.rs  I2S1 profile, stop/verify, IRAM clock helper
    explicit.rs             static DMA storage, descriptor chains, profiles
    stream.rs / optical.rs  paced slots, LUT4 fill, powered frame engine
```

## Explicit refresh path

`Controller::initialize` verifies retained power/standby and prepares the
detached transport. `Display::refresh` invokes the explicit lifecycle:
logic supply/clock gate activation -> expander checks -> explicit I2S
profile -> 12-lane route -> persistent DMA claim -> pre-roll idle word ->
checked bias ramp -> OE activation -> 58 frames -> ordered shutdown ->
`optical_end_session` -> Idle.

- **Persistent DMA storage:** HAL static cells initialize one arena and
  descriptor array once per boot. A global `CLAIMED` guard holds ownership;
  an active-session flag gates reuse only after verified stop/detach and
  shutdown. Any fault retains Faulted and storage; reset is required.
- **Frames:** Each frame has a full rail/expander/PMIC check after it; frame
  0 also has a fresh pre-check, and each post-check covers the next frame's
  pre-state because no expander/PMIC write intervenes. Uniform frames submit
  one 720-row finite chain. Image frames use two alternating 24-row slots
  with a shared timing filler (910 pairs/row-equivalent total cadence),
  1911 us blocks on 2120 us slots; progress is descriptor advance (including
  to 0), with 500 us stall bound; total EOF/TX idle/stop/final-EOF are
  required completion evidence. The first image phase pre-fills both slots
  before vertical start and skips block-0 refill; the IRAM-resident fill
  wrapper and word kernel keep post-draw PSRAM cache work outside the
  1911 us producer window while progress and early-EOF checks still run.
- **Vertical sequence:** GPIO CKV direct edges with shared-I2C SPV
  transitions (six-transaction scan-only read/write/readback; full config
  checks at frame boundaries), then checked switch of CKV from GPIO high to
  I2S DATA18 already high. Row stream uses 336 clocks (320 low SPH + 16
  padding) and fixed LE tail. No waveform or row-timing changes.
- **Shutdown/faults:** suppression first, DMA stop/detach, ordered
  request/discharge/500 ms settle/ENABLE clear/PMIC sleep/clock gate, final
  snapshots. Recovery is explicit and never rearms. Primary and cleanup
  errors are retained.
- **Diagnostics:** `refresh_profiled` records phases after verified shutdown;
  `explicit_logic_check` performs a routed 30-block LUT4 frame with bias/OE/
  GMODE/SPV inactive and ends Faulted.

## Safety and verification

All hardware state is fail-closed: unknown controls/configuration are not
written; bounded I2C/DMA waits and finite poll caps apply; unverified
shutdown is not off; reset is not proof of power-down. PGOOD and PMIC checks
are digital, not rail-voltage measurements. The ED052TC4 XSTL hold conflict
is documented in [panel timing](panel-timing.md). Host tests cover pure
encoding/packing, power sequences, failure injection, SPV order, pacing and
session reuse; device evidence is in [evidence/integration](evidence/integration/README.md)
and [HISTORY](../HISTORY.md).
