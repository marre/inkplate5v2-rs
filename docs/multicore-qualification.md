# Multicore qualification — issue #103 (experimental, panel-off)

Status: **not qualified**. This branch adds an isolated diagnostic example,
not an application worker, default mode, or new production BSP API. Production refresh paths, normal demo, waveform, guards and dependencies are unchanged.
The diagnostic-only logic test has a checkpoint hook for the deadline fixture.
No device results are claimed. No powered scan is available in this example.

## Static source audit

Pinned esp-hal 1.3.0 (see [migration evidence](../evidence/esp-hal-1.3-migration/README.md)).
Inspect the release source, not a current master revision:

- [PSRAM modes and mapping](https://github.com/esp-rs/esp-hal/blob/esp-hal-v1.3.0/esp-hal/src/psram/esp32.rs):
  Normal uses private, noncoherent caches and is documented for one
  PSRAM-accessing CPU only. LowHigh assigns the low/high 2 MiB to different
  caches; Evenodd assigns alternating 32-byte lines to the two caches.
  Both latter modes use both caches. Evenodd is the initial candidate based
  on #70, starting APP before PSRAM auto-detection. The same probe also
  supports an explicit LowHigh candidate. Do not force 4 MiB if auto-detection
  fails. Both modes are unqualified; 80 MHz is excluded.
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
  to production interrupt masking, clocks or timer allocation. The diagnostic
  uses [HAL software interrupt 2](https://github.com/esp-rs/esp-hal/blob/esp-hal-v1.3.0/esp-hal/src/interrupt/software.rs)
  only in the IRQ workload, bound on APP. The handler acknowledges only that
  owned source, using the same peripheral register as SoftwareInterrupt::reset.

| Resource | Probe ownership |
| --- | --- |
| PRO | Exclusive board, expander, GPIO34, I2S1/DMA, UART, command control |
| APP | Internal stack, disjoint upper PSRAM half during stress; no board handles |
| FROM_CPU_INTR2 | Exclusive APP software interrupt in IRQ workload; HAL IPC sources 0/1 untouched |
| TIMG0 | HAL LACT monotonic |
| TIMG1 WDT + CPU int 24 | HAL workaround; never instantiated by application |
| RTC WDT | 30 s outer reset supervisor; feed at idle/command boundary or completed panel-off soak window only |
| DMA buffers/descriptors | Existing BSP internal-memory allocation unchanged |
| Flash/cache-off/OTA, sleep, radio, other interrupts | Excluded, not qualified |

## Implementation and evidence

The probe initializes the board with existing containment checks and waits
for a single explicit command. No bias, OE, GMODE or SPV request is added.
SINGLE uses Normal with APP stopped. All other workloads default to
Evenodd, with optional LOWHIGH as a command suffix (no dual-core Normal).
All configurations require ESP32 v3.1 (read eFuse after board containment),
4 MiB auto-detected capacity, aligned base
and complete address-sensitive initialization/readback. PRO publishes the
upper 2 MiB pointer via release/acquire; APP returns exclusive ownership
via DONE after its last pass. PRO verifies APP's final contents after
acquire. A separate 64 KiB cache-line-aligned region at the end of the
lower half is initialized before publication and never written again.
Both cores repeatedly verify its immutable contents; the PRO mutable
region is the remaining 1,984 KiB. No overlapping mutable references or
allocation; both native render buffers are inside their respective mutable
regions.

| Workload | APP activity after initial integrity handoff |
| --- | --- |
| SINGLE | Not running |
| IDLE | Relinquish upper half, then spin |
| STRESS | Repeated 2 MiB read/verify/write passes and shared-region reads |
| RENDER | STRESS plus native demo chart draw, byte readback and restoration in its private framebuffer |
| BOUNDED | Render-only one-row draw/readback/restore chunks with a 100 ms internal-RAM pause and distributed shared verification; no 2 MiB stress sweep |
| CPU | Internal-RAM deterministic compute batches, no further PSRAM work |
| IRQ | Approximately 1 kHz acknowledged APP software interrupts; no further PSRAM work |

Rendering readback verifies data transport/storage using the same shade
generator, not independent optical correctness. CPU mode measures a
synthetic compute workload, not an actual application. IRQ mode measures
software interrupt raise-to-ack cycles (with a 1 ms local deadline),
not radio or hardware interrupt saturation. APP progress units differ
by workload; compare per workload only. RENDER counts each completed
10-row draw/readback/restore chunk (72 per pass), so short operations
and soak windows observe real sub-pass progress; completed pass, shared
check and render totals must still match. For logic operations, capture
progress immediately before/after the actual operation, excluding chart
drawing and serial output. The logic report includes refill time, minimum
producer margin, maximum launch lateness and handoff. Require 30 blocks,
positive finite margin, <=20 us launch lateness and <=250 us handoff,
without changing any production guard.

Each pass verifies every prior word before replacing it with a new
address/epoch-dependent pattern. A completed pass is not proof of
sustained forward progress at every instant. Local 32-bit cycle deltas
wrap after about 17.9 seconds at 240 MHz; use pass/window duration and
watchdog evidence as separate checks for very long stalls. Report per-core 4 KiB
read/write chunk count, maximum local CPU cycles and histogram (<=100,
250, 500, 1000, 2000 us, then >2000 us at fixed 240 MHz).
PRO also samples gaps in an internal-RAM loop for one second, including
counts >20 and >250 us. The same-build SINGLE control estimates the
background overhead; the gap is not a direct handler-duration or
livelock-recovery measurement. Do not compare chunk or gap measurements
directly to the scan producer window as if they were refill measurements.
The independent RTC WDT is the outer bound on startup/sweep hangs,
not proof of physical shutdown. APP completion/initial handoff have
10 s software timeouts; no feed during ordinary active work. SOAK runs
60 windows of at least five seconds each (at least five minutes);
PRO repeatedly verifies/writes its region and verifies the shared region.
Feed the RTC WDT only after a complete window with PRO progress,
no observed error and APP progress for active workloads. The window
can overrun by one pass, so a stopped core or excessively long pass
prevents further feeds. This is window-level supervision, not a
continuous hard progress guarantee or a reset-under-bias test.
A failure is terminal, with no automatic retry. A reset returns to the
unarmed command prompt.

Runtime read-only audit checks APP running, selected cache mapping bits, TIMG1
WDT enable, stage 0 interrupt with subsequent stages off, level mode,
WDT interrupt enable, both mappings to CPU int 24 and both INTENABLE
masks. Read back the prescaler and stage-0 hold (1 and 1,600,000 ticks
at the 80 MHz APB clock, i.e. 20 ms). GPIO mapping and the disarmed
pin enable are logged separately. Before the workload, APP polls its
TIMG1 mapping for one second from internal RAM. In view of
[CPU-3.16](https://docs.espressif.com/projects/esp-chip-errata/en/latest/esp32/03-errata-description/esp32/cpu-limited-access-to-address-spaces.html),
reads are spaced by at least 2 us with MEMW before the volatile access;
PRO waits for READY and does not continuously access DPORT in this phase.
Sampling can still perturb timing and is not part of the production scan.
A completed 16 -> 24
transition is positive evidence of the HAL's temporary unmapping and
restoration in its handler rendezvous, because no diagnostic code writes
that mapping. A zero count is inconclusive, not proof of no interrupt.
The probe does not count all handler executions or guarantee actual
cache-livelock recovery. Compare gap distributions, inspect linked ELF,
and retain uncertainty.

The separate DEADLINE operation is an explicit panel-off logic-only
fault injection. It delays 2,500 us at the second transport checkpoint
(first image-block post-launch, before producer checking). Require the
actual unchanged production producer guard to return
CycleRefill/ProducerLate for frame 0, block 0. Because the delay follows
the block launch, the production ownership contract retains pending DMA
ownership: cleanup must suppress outputs, restore supervision and verify
digital power shutdown, and must report either a verified transport stop
or the exact `DmaUnconfirmed` pending-stop failure rather than claiming
the DMA stopped. Any other error or success fails the fixture. The
original error and cleanup report are preserved in the serial output;
state must be Faulted. This does not
simulate an electrical rail fault, and the P1.7 fixture still tests a
retained event, not proven asynchronous mid-DMA stimulus. No powered
test or extra scan checks are introduced.

The separate PRODUCER operation is a diagnostics-only, panel-off producer
timing benchmark. It runs six alternating detailed/raw pairs of 30 image
blocks after initialization. Blocks are filled, prepared and handed to the
transport sequentially rather than on the absolute slot cadence; the
production producer-deadline guard and slot waits are not applied, so this
operation is not a scan or qualification pass. Each block still uses the
finite explicit chain, DMA completion/EOF checks, verified stop before slot
reuse and normal checked cleanup; no bias, OE, GMODE or SPV is enabled and no
vertical frame sequence is run. It intentionally ends Faulted.
Detailed mode splits one fill into a cold PSRAM source copy, an immediate
warm-copy cache control, internal LUT encoding, internal DMA-buffer writes and
descriptor preparation + checked handoff. The residual `stall` field is time
not accounted by those measured phases; cache-miss/PSRAM wait is estimated
inside `psram_read` as `psram_read - psram_warm`, not as an additive phase.
The raw control runs the production fused fill with the same loop and timing
points. Measure detailed versus raw overhead under each workload/mapping;
phase splitting changes cache/scheduling under contention, so the delta is
not a fixed additive constant. Use the raw control for production-like totals
and slow-block sequences, and retain detailed phase values as diagnostic
attribution, not as production refill time.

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

CI archives the exact diagnostic ELF, lock, source SHA, feature tree,
toolchain, SHA-256 identities, sections and symbols as a workflow artifact.
The static placement script gates the level-4 handler, internal diagnostic
loops, HAL handler data, APP stack and synchronization atomics. It is not
a whole call-graph audit. Inspect the existing DMA allocations and reachable
calls in the archived ELF before flashing. Record ELF map/symbol addresses for `__naked_level_4_interrupt`, handler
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
| Workload controls | ARM RENDER MEMORY / ARM CPU MEMORY / ARM IRQ MEMORY |
| Long-duration qualification | ARM STRESS SOAK / ARM RENDER SOAK / ARM CPU SOAK / ARM IRQ SOAK; SINGLE and IDLE SOAK controls |
| Logic-only controls | ARM SINGLE NORMAL / ARM SINGLE INVERT |
| Idle peer logic | ARM IDLE NORMAL / ARM IDLE INVERT |
| Contended logic | ARM STRESS NORMAL / ARM STRESS INVERT |
| Safe fixture (IRQ only; stock unattached P1.7 required) | ARM SINGLE FIXTURE / ARM STRESS FIXTURE |
| Intentional producer-deadline rejection | ARM SINGLE DEADLINE / ARM STRESS DEADLINE |
| Producer phase timing (diagnostics only; never a deadline pass) | ARM SINGLE PRODUCER / ARM IDLE PRODUCER / ARM CPU PRODUCER / ARM STRESS PRODUCER / ARM RENDER PRODUCER; add EVENODD/LOWHIGH for multicore modes |
| Sustained paced transport diagnostic (bounded 60 s per boot; aborts on first failure) | ARM RENDER PACED / ARM RENDER PACED_INVERT / ARM BOUNDED PACED / ARM BOUNDED PACED_INVERT; add EVENODD/LOWHIGH. RENDER is unrestricted; BOUNDED is the separate render-only workload. |

Run each memory configuration at least three fresh boots before proceeding.
Repeat multicore commands with the LOWHIGH suffix only after the Evenodd
baseline; a failed size probe rejects that candidate without forcing size.
Repeat logic and deadline operations for RENDER, CPU and IRQ workloads;
repeat IRQ fixture with each workload when the electrical fixture is safe.
Repeat logic checks with INIT POLLED during the two-second boot selection
window as a pre-initialization polling control (fixture rejected in polled).
Logic-only/fixture calls intentionally end Faulted; require full existing
report, verified cleanup and reset. Reject missing/incorrect counts, lost
ownership, unexpected reset, corrupt memory or any operation failure.
For each active workload require evidence APP progresses during the tested operation,
not merely before/after boot. Compare normal/invert reports against existing
phase/count contracts. Do not infer genuine asynchronous mid-DMA stimulus
from the retained fixture event. No scope/logic analyzer available;
physical timing, rails and optical safety remain unverified.

## Offline evidence analysis

Save one complete fresh boot per log, including the final result and all
SOAK windows. Use the standard-library-only checker:

```sh
python3 docs/evidence/multicore/check_probe.py path/to/single-normal.log path/to/stress-normal.log
python3 -m unittest discover -s docs/evidence/multicore -p 'test_*.py'
```

It rejects missing/multiple boots, missing completion, failed/incomplete
tests, wrong mapping/capacity/handler configuration, histogram or workload
count inconsistencies, missing active peer progress, incomplete soak windows,
bad logic pads/block counts, timing guard violations and missing verified
fault cleanup. It summarizes per-core chunk histograms/maxima, sampled
progress gaps and IRQ/render timing, compares matching same-build logic-only
producer margins and warns about inconclusive handler observations or
missing controls. Synthetic tests only exercise the checker; no synthetic
record counts as hardware evidence. The checker cannot establish that a log
was captured on the named ELF: preserve source/lock/ELF identities, raw
serial files and operator notes separately.

Paced transport logs use the standard checker only for completed runs; an
aborted paced run is expected to report a guard failure and is retained as
negative evidence with its phase samples and clean cleanup. Bounded phase
samples report per-phase refill/minimum-margin/launch/handoff maxima and are
checked against the report totals and production limits. The standard checker
does not count aborted paced runs as passes.

Producer logs use a separate analyzer (the standard checker does not accept
the PRODUCER operation), which computes detailed mean/maximum/percentiles,
the raw control, detailed-vs-raw instrumentation delta, and consecutive
slow-block sequences at the production 1,911 us producer budget. All synthetic
tests only exercise the scripts; no synthetic record counts as hardware
evidence. The checkers cannot establish that a log was captured on the named
ELF: preserve source/lock/ELF identities, raw serial files and operator notes
separately.

```sh
python3 docs/evidence/multicore/analyze_producer.py path/to/*producer*.log
```

## Remaining work / decision

- Execute the staged device matrix and collect soak, shared visibility,
  progress, handler map-episode and gap evidence. No results yet.
- The PRODUCER benchmark provides initial producer phase and cache/PSRAM stall
  attribution, but its sequential diagnostic path is not a worst-case scan
  bound and the phase split perturbs cache scheduling. The probe's observed
  gaps are not a worst-case bound; a nonintrusive further service observation
  remains needed if map sampling is inconclusive.
- Collect logic-only deadline/margin/handoff/IRQ and intentional deadline
  abort evidence under each candidate workload. Compare against 1911 us
  producer window / 2120 us slots and 248–249 us single-core powered minimum
  margin, noting the logic check is one image phase, not a 58-frame scan.
  No intentional DMA descriptor corruption or powered fault injection.
  Do not relax guards or change production behavior to pass.
- Qualification for Wi-Fi and real application coexistence remains #86.
- Only after detached/logic gates, and separate explicit operator
  authorization, consider powered normal/invert/repeat, exact artifacts,
  timing and visual evidence. This diagnostic intentionally cannot do that.
  Preserve 500 ms dwell and all existing fault/cleanup contracts.
- Final supported workload/resource matrix and go/no-go for #90 remains open.
  Until evidence supports a go decision, single-core is the only supported
  mode. No hardware evidence from host tests or CI.

## LowHigh follow-up (#124)

Panel-off evidence on exact main `75daa76` is recorded in
[evidence/multicore/lowhigh-124](evidence/multicore/lowhigh-124/README.md).
The supervised 60 x >=5 s LowHigh RENDER soak completed all windows with
positive completed render progress and verified shared/final memory. Post-soak
LowHigh RENDER paced logic-only NORMAL and INVERT both passed 4/4 fresh boots
(max refill 1,620-1,624 us, min margin 248-250 us, max handoff 192-194 us);
SINGLE/IDLE/CPU/IRQ controls passed. RENDER Evenodd (NORMAL/INVERT) and both
STRESS mappings remained negative controls at block 1; the occasional Handoff
error is a pre-start bounded slot-wait overshoot, distinct from ProducerLate.
No powered multicore test, sustained paced-load soak, contention envelope or
throttled RENDER workload is claimed yet; #103/#108 gates and supported-mode
status are unchanged.

### Paced transport diagnostic increment (#124)

Exact short-test evidence for the diagnostics-only paced transport and bounded
render workload is recorded in
[evidence/multicore/paced-transport](evidence/multicore/paced-transport/README.md).
`ARM RENDER PACED` and `ARM BOUNDED PACED` repeat the exact production
image-phase paced sequence for at most 60 s per boot, verify pads/logic each
phase, check APP progress and shared integrity before feeding the RTC WDT at
5 s windows, and abort on the first failure without retry. Bounded single-phase
NORMAL/INVERT controls passed (`operation_ok=true`, max refill 1627-1628 us,
min margin 213 us, max handoff 184-186 us). Unrestricted RENDER paced failed at
block 1 and four bounded NORMAL/INVERT paced boots failed pre-start Handoff
after 20-188 completed phases (lateness 11-20 us; completed-phase max refill
1628-1629 us, min margin 205-207 us). The mandatory 50 Hz level-4 WDT handler
is the identified blocker; an exploratory IRAM wait helper and the 100 ms
bounded pause did not remove the overshoot. No five-minute sustained paced
qualification was achieved, no guards were widened, and `#124`/`#103` remain
open. `#108` remains blocked on the separate LowHigh qualification and powered
authorization. The launch-guard origin, handler timing relationship and
feasible-solution comparison are documented in
[launch-handoff-analysis.md](launch-handoff-analysis.md); no transport or
guard change follows from that analysis without an explicit design decision.
