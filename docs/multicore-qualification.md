# Multicore qualification — issue #103 (experimental, panel-off)

Status: **not qualified**. This branch adds an isolated diagnostic example,
not an application worker, default mode, or new public BSP API. Production
code, normal demo, waveform, guards and dependencies are unchanged.
No device results are claimed. No powered scan is available in this example.

## Static source audit

Pinned esp-hal 1.3.0 (see [migration evidence](../evidence/esp-hal-1.3-migration/README.md)).
Inspect the release source, not a current master revision:

- [PSRAM modes and mapping](https://github.com/esp-rs/esp-hal/blob/esp-hal-v1.3.0/esp-hal/src/psram/esp32.rs):
  Normal uses private, noncoherent caches and is documented for one
  PSRAM-accessing CPU only. LowHigh assigns the low/high 2 MiB to different
  caches; Evenodd assigns alternating 32-byte lines to the two caches.
  Both latter modes use both caches. Evenodd is the initial candidate based
  on #70, starting APP before PSRAM auto-detection. Do not force 4 MiB if
  auto-detection fails. LowHigh and 80 MHz remain unqualified.
- [PSRAM initialization](https://github.com/esp-rs/esp-hal/blob/esp-hal-v1.3.0/esp-hal/src/psram/mod.rs)
  and [APP startup](https://github.com/esp-rs/esp-hal/blob/esp-hal-v1.3.0/esp-hal/src/system/multi_core/start.rs):
  either initialization order can call the workaround's start check; the
  chosen order keeps APP waiting in internal code before PSRAM mapping.
  The HAL's startup and mapping internals are not modified.
- [WDT-3.15 handler](https://github.com/esp-rs/esp-hal/blob/esp-hal-v1.3.0/esp-hal/src/soc/esp32/cache_livelock.rs):
  starts only on supported silicon with PSRAM mapped and APP running.
  The level-4 handler uses internal .rwtext, STATE and SAVED, no stack or
  windowed calls; it uses 9 us cache-access waits and up to 50 us join waits
  at several points. 20 ms is the configured watchdog period, not a guaranteed
  worst recovery time. Verify final linked handler/data/stack addresses.
- [GPIO low-level v1](https://github.com/esp-rs/esp-hal/blob/esp-hal-v1.3.0/esp-hal/src/gpio/low_level/v1.rs):
  the dispatcher maps GPIO to **both CPUs**, but pin listening on classic
  ESP32 selects the calling CPU (PRO enable bit 2; APP bit 0). In this
  example all BSP, GPIO34 listen/clear, expander, I2C, DMA and UART calls
  are on PRO; APP never receives a board or GPIO token. A shared dispatcher
  mapping is not proof of actual delivery affinity. Verify runtime pin
  configuration and fixture response; no application GPIO interrupts.
- [Xtensa vectoring](https://github.com/esp-rs/esp-hal/blob/esp-hal-v1.3.0/esp-hal/src/interrupt/xtensa.rs)
  enables CPU interrupt 24 on both cores when configured. The existing
  level-3 critical-section boundary leaves level 4 unmasked. No changes
  to interrupt masking, clocks, timer allocation or watchdog feeding.

| Resource | Probe ownership |
| --- | --- |
| PRO | Exclusive board, expander, GPIO34, I2S1/DMA, UART, command control |
| APP | Internal stack, disjoint upper PSRAM half during stress; no board handles |
| TIMG0 | HAL LACT monotonic |
| TIMG1 WDT + CPU int 24 | HAL workaround; never instantiated by application |
| RTC WDT | 30 s outer reset supervisor; feed at idle/command boundary only |
| DMA buffers/descriptors | Existing BSP internal-memory allocation unchanged |
| Flash/cache-off/OTA, sleep, radio, other interrupts | Excluded, not qualified |

## Implementation and evidence

The probe initializes the board with existing containment checks and waits
for a single explicit command. No bias, OE, GMODE or SPV request is added.
SINGLE = Normal with APP stopped; IDLE = Evenodd, APP verifies and returns
ownership of upper half before spinning; STRESS = Evenodd, APP repeats
read/verify/write passes while PRO performs eight passes and, optionally,
one existing terminal logic-only/fixture operation. All modes require
4 MiB auto-detected capacity, aligned base and complete address-sensitive
initialization/readback. PRO publishes the upper 2 MiB pointer via a
release/acquire handoff; APP returns exclusive ownership via DONE after
its last pass. PRO verifies APP's final contents after acquire. No overlapping
mutable references or allocation; the framebuffer is in PRO's half.

Each pass verifies every prior word before replacing it with a new
address/epoch-dependent pattern. A completed pass is not proof of
sustained forward progress at every instant. Report per-core 4 KiB
read/write chunk count, maximum local CPU cycles and histogram (<=100,
250, 500, 1000, 2000 us, then >2000 us at fixed 240 MHz).
PRO also samples gaps in an internal-RAM loop for one second, including
counts >20 and >250 us. The same-build SINGLE control estimates the
background overhead; the gap is not a direct handler-duration or
livelock-recovery measurement. Do not compare chunk or gap measurements
directly to the scan producer window as if they were refill measurements.
The independent RTC WDT is the outer bound on startup/sweep hangs,
not proof of physical shutdown. APP completion/initial handoff have
10 s software timeouts; no feed during active work. A failure is terminal,
with no automatic retry. A reset returns to the unarmed command prompt.

Runtime read-only audit checks APP running, Evenodd split bits, TIMG1
WDT enable, stage 0 interrupt with subsequent stages off, level mode,
WDT interrupt enable, both mappings to CPU int 24 and both INTENABLE
masks. GPIO mapping and pin enable are logged separately. This establishes
runtime configuration, not actual interrupt execution; use gap logs and
the linked ELF audit, and record remaining uncertainty explicitly.

## Build and staged procedure

From the exact PR head with the pinned toolchain and dependencies:

```sh
cargo +stable fmt --check
cargo +stable test --test multicore_probe
cargo +esp build --release --example multicore_probe --features diagnostics --target xtensa-esp32-none-elf -Zbuild-std=core
git rev-parse HEAD
sha256sum Cargo.lock target/xtensa-esp32-none-elf/release/examples/multicore_probe
cargo +esp tree -e features --features diagnostics --target xtensa-esp32-none-elf
```

Record ELF map/symbol addresses for `__naked_level_4_interrupt`, handler
STATE/SAVED, APP_STACK, atomic handoff, gap_probe, await_region, existing
DMA arena/descriptors. Check section placement and actual reachable code
in the wait/gap loops, not just symbol names. Retain the exact source SHA,
lock, ELF hash, flash command and raw serial output.

After operator confirms safe board state and recovery capability, flash
the exact ELF, monitor UART 115200. No automatic test at boot. First
require Initialize Ok and Idle; reset between every command. With the
panel physically detached when possible, start with:
 
| Stage | Command (one per boot) |
| --- | --- |
| Control | ARM SINGLE MEMORY |
| Idle peer | ARM IDLE MEMORY |
| Shared-cache stress | ARM STRESS MEMORY |
| Logic-only controls | ARM SINGLE NORMAL / ARM SINGLE INVERT |
| Idle peer logic | ARM IDLE NORMAL / ARM IDLE INVERT |
| Contended logic | ARM STRESS NORMAL / ARM STRESS INVERT |
| Safe fixture (IRQ only; stock unattached P1.7 required) | ARM SINGLE FIXTURE / ARM STRESS FIXTURE |

Run each memory configuration at least three fresh boots before proceeding.
Repeat logic checks with INIT POLLED during the two-second boot selection
window as a pre-initialization polling control (fixture rejected in polled).
Logic-only/fixture calls intentionally end Faulted; require full existing
report, verified cleanup and reset. Reject missing/incorrect counts, lost
ownership, unexpected reset, corrupt memory or any operation failure.
For STRESS require evidence APP progresses during the tested operation,
not merely before/after boot. Compare normal/invert reports against existing
phase/count contracts. Do not infer genuine asynchronous mid-DMA stimulus
from the retained fixture event. No scope/logic analyzer available;
physical timing, rails and optical safety remain unverified.

## Remaining work / decision

- Repeat long-duration stress (bounded windows with independent progress
  supervision), CPU/interrupt workload profiles, and an isolated shared
  immutable buffer/ownership transfer stress beyond this two-half test.
- Obtain real handler-service/latency evidence or explicitly bound the
  inference; quantify cache stalls and per-core progress under stress.
- Add detached scan-specific deadline/margin/handoff/IRQ latency and
  bounded fault/rejection evidence; the existing routed logic report and
  memory chunk timings are not sufficient. Compare against 1911 us producer
  window / 2120 us slots and 248–249 us single-core powered minimum margin.
  Do not relax guards or change production behavior to pass.
- Qualification for Wi-Fi and real application coexistence remains #86.
- Only after detached/logic gates, and separate explicit operator
  authorization, consider powered normal/invert/repeat, exact artifacts,
  timing and visual evidence. This diagnostic intentionally cannot do that.
  Preserve 500 ms dwell and all existing fault/cleanup contracts.
- Final supported workload/resource matrix and go/no-go for #90 remains open.
  Until evidence supports a go decision, single-core is the only supported
  mode. No hardware evidence from host tests or CI.
