# Engineering history

This is a curated record of how `inkplate5v2-rs` reached the current
single-board driver: what was tried, what was measured, what was rejected
and what remains open. It is not a changelog or a log dump. Current
behaviour and use are in the [README](README.md), [API](docs/api.md) and
[demo](docs/demo.md); detailed evidence is linked from each milestone and
from [docs/archive.md](docs/archive.md).

## Current endpoint

The consolidated baseline `e0bc78f` (PR #99, 2026-12-20)
promotes the validated explicit 16-bit I2S1 DMA engine to the only supported
full-grayscale refresh path. The ordinary API is
`Inkplate5V2::initialize()` -> `Framebuffer` -> `Display::refresh(Frame)`,
with checked power-up/shutdown, repeatable Idle-to-Idle refreshes, explicit
recovery and no diagnostic feature required. Native 8-bit, encoded,
uniform-logic, detached-cycle and benchmark experiment surfaces were removed
from the production crate and CI; their evidence and provenance remain in
this repository and the superseded PR branches.

Issue #89 completed the migration of the optional Xtensa dependency to esp-hal
1.3.0, which links the WDT-3.15 cache-livelock workaround, and moves the
demo's reset supervision from TIMG1 to the RTC WDT. Host, target and ELF
checks pass; on exact ELF `2dd21be1` the panel-off fixture, logic-only
single-core checks (IRQ and POLLED selection), powered POLLED/IRQ A/B and
ordinary normal/invert/repeat all pass, and the operator visually confirmed
the powered normal/inverted output. The separate multicore stress remains
pending in #103. The a7e70e3/3e5b475 results below remain the previous optically
accepted record.

Current endpoint: #88 delivered through #102, #104 and #105, merged at
`b0e7d27` with green final and post-merge CI and clean Codex review. The
operator reported on 2026-12-21 that the device still looks good. Final
async evidence (`53484bc`) records 654 ms of resumable waits, 2.297 s full
refresh and 250 us minimum producer margin; scan still blocks ~1.52 s.
Powered regression of the final blocking ELF remains unrecorded (#86).
See [async evidence](docs/evidence/async-display/README.md).

Historical integration verification on the exact source/ELF: two routed logic-only commands
(fresh boots, Ok/Faulted, all pad masks, 30 blocks, max refill 1,609 us,
251/252 us margin), then three powered refreshes (normal, inverted, normal)
on one boot without reset, all `Ok` / verified digital shutdown / Idle in
2.513 s (scan 1.728 s, max refill 1,597 us, min margin 248 us), plus two
ordinary-demo refreshes in 2.509 s. See
[final integration evidence](docs/evidence/integration/README.md).
The two post-validation Codex findings (initialization owner preservation;
image completion-wait progress monitoring) remain included. Their first
exact source `cea7751` exposed a layout-sensitive `ProducerLate` failure in
the first image block; `a7e70e3` keeps the paced fill wrapper in IRAM and
prefills the first image phase's second DMA slot, moving post-draw cache
work out of the producer budget without weakening checks.

## Timeline

| Date | Milestone | Key outcome / decision |
| --- | --- | --- |
| 2026-12-14 | Foundation and staged hardware gates | Apache-2.0 BSP architecture, typed peripheral ownership, framebuffer/embedded-graphics, MIT waveform import with notice, native 8-bit DMA bring-up and strict logic/bias/refresh gates ([docs/roadmap.md](docs/roadmap.md), [provenance](docs/provenance.md)). |
| 2026-12-15–16 | Native transport and encoder investigations | Native 8-bit refresh improved 4.72 s → 3.54 s via paired expander reads, repeat-stop, unrolled encoding and lean/IRAM transport. Grouped I2C reads were rejected after a device timeout. CPU encoder wins were kept experimental and are now retired ([performance](docs/performance.md), PRs #44–#55). |
| 2026-12-17–18 | Explicit 16-bit waveform/finite-chain architecture | One 16-bit parallel word stream replaced native BCK; evenodd APP startup failure was fixed; APP-off Normal single-core 40 MHz PSRAM and LUT4 positioned encoding were selected; uniform 720-row chains and paced 24-row two-slot image blocks were qualified; `TX_STOP_EN` was cleared (`CONF1=0x89`) after the auto-stop variant froze after row 0 ([engine](docs/explicit-frame-engine.md), [uniform qualification](docs/uniform-logic-qualification.md), PRs #65–#74). |
| 2026-12-18 | TX_IDLE/EOF investigation and detached qualification | `TX_IDLE` proved to be a live status bit under `TX_STOP_EN=0`, not an early-end indicator. The instantaneous idle guard became a progress watchdog on descriptor advance (including transition to 0) and sticky total EOF; the documented 20/10 µs launch envelope and slot schedule were made host-tested; 58-frame detached cycle passed on `b4d437a`; stack reports were trimmed ([detached evidence](docs/evidence/explicit-cycle/README.md), PRs #79–#82). |
| 2026-12-19 | Powered explicit optical PoC (PR #83) | Added checked CKV GPIO/I2S handover, pre-roll idle words, power/bias/rail supervision, ordered shutdown and a routed pad self-check. Normal and inverted powered refreshes returned Ok/verified shutdown/Idle at 2.7959 s (2.0084 s scan); operator judged both physical images acceptable ("I think it looks ok"). The ED052TC4 XSTL 240-period hold bound conflict was documented as a functional-equivalence limitation, not a waiver ([result](docs/evidence/explicit-optical-poc/RESULT.md), [timing](docs/panel-timing.md)). |
| 2026-12-19 | Rail/SPV optimization (1128ac1) | Removed duplicate back-to-back frame-boundary rail checks (keeping one fresh full check per boundary), used the documented six-transaction scan-only SPV transition with full configuration checks retained at frame boundaries, and reused the fresh inactive discharge sample before the 500 ms dwell. Full refresh 2.7959 s → 2.5198 s; scan 2.0084 s → 1.7344 s; rows unchanged. The SPV check-frequency tradeoff is flagged for independent review. |
| 2026-12-19 | Repeatable same-boot refreshes (66e058b) | Made HAL static-cell DMA storage persistent and session-gated after verified stop/detach/shutdown; explicit-build `now_us` moved to IRAM after a detached-cycle layout/cache failure; an intermediate released-claim build that panicked in `static_cell` on session 2 was discarded. Two powered refreshes in one boot passed at 2.5199/2.5198 s ([repeat evidence](docs/evidence/explicit-optical-poc/README.md)). |
| 2026-12-19 | Consolidation for merge (df29cc5) | Single explicit production path; retired native/encoded/uniform/detached/benchmark code and feature flags; simplified `BoardResources` (no caller DMA buffer), ordinary demo and CI; retained diagnostics behind `diagnostics`; final logic checks and three same-boot powered refreshes passed at 2.507 s ([integration evidence](docs/evidence/integration/README.md)). |
| 2026-12-20 | Review fixes and producer hardening (a7e70e3) | Included Codex findings from `cea7751` (initialize owner preservation; image completion-wait progress monitoring). Its exact-ELF logic check then exposed deterministic `CycleRefill` `ProducerLate` at frame 0 block 0 (`refill_us=1860`, `link_us=1948` versus `df29cc5` 1780/1781): the flash-resident fill wrapper was evicted by PSRAM cache traffic in the shared external-memory cache, and block 0 inherited dirty cache lines from the caller's framebuffer writes. Kept the fill wrapper in IRAM alongside the word kernel, prefilled the second DMA slot during first image phase preparation and skipped its block-0 refill while retaining progress/early-EOF checks. Exact `a7e70e3` ELFs passed logic checks (max refill 1,609 us, margin 251/252 us) and three same-boot powered refreshes at 2.5131 s (scan 1.7278 s, max refill 1,597 us, min margin 248 us), plus ordinary 2.5093 s ([integration evidence](docs/evidence/integration/README.md)). |
| 2026-12-20 | Issue #87 expander owner and PGOOD IRQ shadow | Carried #65/#66 documents and raw digital evidence onto main under [docs/archive](docs/archive/README.md). Added one controller-owned `Expander<I>` (desired/confirmed/observed tracking, fresh masked read-modify-write/readback, uncertainty invalidation), optional `IO_MUX`/`GPIO34` IRQ-shadow tokens selected before bias, arm-after-bias-before-OE/disarm-before-shutdown lifecycle, bounded IRAM sticky ISR with no I2C, centralized monitored input/status/line checks preserving read-to-clear evidence, and transport checkpoints without reducing any existing check. Host fault injection covers every transaction boundary, POR, stale latch/config, direction/input mismatch, PGOOD drop, ACK race and concurrent output changes; baseline six-transaction SPV is retained after host comparison with two cached candidates ([PGOOD supervision](docs/pgood-supervision.md), [testing](docs/testing.md)). Device verification on exact `b4c27ce` passed fresh-boot logic normal/invert, three same-boot diagnostics powered refreshes (`mode_irq: true`, zero events, verified shutdown) and ordinary normal/invert; observed full-refresh overhead versus `a7e70e3` was +122.5 ms diagnostics / +131.6 ms ordinary. Controlled pulse/fault-fixture and latency validation remain open ([device evidence](docs/evidence/pgood-irq/README.md)). |
| 2026-12-20 | #87 safe P1.7 fixture and controlled A/B (`8f74f1a`) | Follow-up experiment branch based on PR #95 added a diagnostics-only panel-off P1.7/GPB_7 fixture using only weak-pull/mask bits to exercise the real GPIO34 ISR/sticky path, status-before-input ACK, short-event retention, arm/disarm masking capture, restoration and production transport-abort callback; two fresh-boot runs passed (ISR CCOUNT 40,032/34,054 cycles, software select-to-ACK 980/871 us). Added boot-before-init `INIT POLLED`/`INIT IRQ` demo selection and per-phase `TransactionProfile`/arm/disarm timers. The Codex fixture cleanup-error finding was fixed by retaining `Transport { primary, cleanup }` with a combined-failure regression test; exact rebuilt ELF evidence was rerun. Same-ELF three-refresh A/B passed: POLLED 2,517,757 us / scan 1,735,509, IRQ 2,657,600 / 1,865,895 (+139.8 ms, +881 I2C tx; max refill 1,588 us, min margin 255 vs 253 us, handoff 190–191 us unchanged); ~96% overhead from extra I2C status/input reads. No check reduction or cached SPV promoted; simplified hybrid policy and non-PGOOD gaps proposed for review ([evidence](docs/evidence/pgood-fixture-ab/README.md), [PGOOD supervision](docs/pgood-supervision.md)). |
| 2026-12-20 | Simple IRQ scan opt-in experiment (`590b88d`) | Maintainer decision after `8f74f1a` selected the simpler verified-startup → cached one-write SPV/IRQ checkpoints → final-audit/shutdown policy instead of the earlier every-frame hybrid. Added diagnostics-only `initialize_simple_irq`/`INIT SIMPLE` before-bias selection while retaining polled and shadow controls; healthy scan phase shape is 116 SPV writes, zero frame audits and one final 24-transaction audit in host tests, with SPV line-event/write-error invalidation, event/primary retention, bounded abort/cleanup and final-audit late-fault tests (152 library + 8 integration, 160 per feature run). Documented credible-fault consequences including expander-POR/IRQ-loss gap, proposed smallest 3-transaction frame heartbeat and TPS/PGOOD limits. Exact `590b88d` device evidence (`8fb2a97c…` ELF, lock `dfc1ea57…`, backup `113fd479…`) passed panel-off P1.7 fixture/logic-only and same-ELF POLLED vs SIMPLE powered A/B: 2,514,340 → 2,296,480 us full (-217,860), 1,728,457 → 1,497,639 scan (-230,818, -13.35%), 2,642 → 1,087 I2C transactions, max refill 1,590 us, min margin 253 us, max late 1 us, max handoff 184 us, zero events/input checks, verified shutdown/Idle. The operator visually confirmed this exact tested source looks good on device; the maintainer accepted the deferred expander-POR/non-PGOOD coverage trade-off and explicitly declined any in-scan heartbeat/further routine reads ([evidence](docs/evidence/simple-irq-scan/README.md), [PGOOD supervision](docs/pgood-supervision.md), [performance](docs/performance.md)). |
| 2026-12-20 | Final consolidated normal IRQ policy and ELF verification (`3e5b475`) | Consolidated #95/#98/#99 into PR #99 against `main`: normal `Inkplate5V2::initialize()` selects the simple IRQ path when optional IRQ tokens are supplied and retains validated polling when omitted; archived shadow/fixture/A-B comparisons move to diagnostics (`initialize_shadow_irq`/`INIT SHADOW`), eliminating duplicate normal policy/API. Added default-selection/polled-retention regression test (153 library + 8 integration, 161 per feature run). Final source/ELF differed from optically accepted `590b88d`: `0904f22e…` ELF, backup `a42561de…`, app 213,072 B; separately authorized fresh-boot staged fixture (ISR CCOUNT 37,486/32,176 cycles, select-to-ACK 949/883 us), logic normal/invert (max refill 1,637 us, min margin 238/239 us) and normal-API POLLED vs IRQ A/B (POLLED repeat 2,514,479 / 1,728,421 scan / 2,642 I2C vs IRQ 2,297,286 / 1,498,281 / 1,087; -217,193 full, -230,140 scan; max refill 1,591 us, min margin 255 us, max handoff 188 us; zero events, verified shutdown/Idle) passed. No new visual observation for `3e5b475`; no powered fault/analog/safety claim. No heartbeat accepted; documented residual gap preserved ([evidence](docs/evidence/simple-irq-scan/README.md), [architecture](docs/architecture.md)). |
| 2026-12-20 | esp-hal 1.3.0 migration and watchdog ownership (#89 stage 1) | Moved the optional Xtensa dependencies to exact crates.io esp-hal 1.3.0 / esp-bootloader-esp-idf 0.7.0 (PAC 0.43.0, esp-sync 0.4.0) and enabled `esp-hal/rt` so the WDT-3.15 cache-livelock workaround handler is linked. Moved the demo's 30 s reset supervision from TIMG1 to the independent RTC WDT because the HAL now owns TIMG1 stage 0 and level-4 CPU interrupt 24 while PSRAM is mapped and the APP core runs. Host checks pass (153 library + 8 integration, 161 per feature run) and all ESP32 builds pass. Also found and fixed the 1.3.0 `PsramVaddrMode` default change: `LowHigh` exposed only the 2 MiB PRO window, so the demo now selects `Normal` explicitly and reports the validated 4 MiB. Diagnostics app 213,072 → 209,216 B; `.rwtext` 0x27a0 → 0x2b18; ELF audit places the upstream handler/state in `.rwtext` and our `now_us`/fill/GPIO ISR in IRAM. On exact ELF `2dd21be1…`, the panel-off P1.7/GPIO34 fixture, logic NORMAL/INVERT under IRQ, and logic NORMAL under POLLED passed with terminal Faulted and verified cleanup. Separately authorized powered runs also passed: diagnostics POLLED 2,501,977-2,509,053 us (scan 1,722,107-1,722,223, max refill 1,590-1,591 us, min margin 250-251 us), IRQ 2,284,538-2,291,737 us (scan 1,491,776-1,491,810, max refill 1,591 us, min margin 248-249 us, zero events), and ordinary normal/invert/repeat 2,286,422 / 2,286,480 / 2,293,597 us — all nine Ok with verified shutdown/Idle, and the operator visually confirmed the powered normal/inverted output. Detached multicore stress remains pending ([migration evidence](docs/evidence/esp-hal-1.3-migration/README.md), [architecture](docs/architecture.md)). |
| 2026-12-21 | Panel-off RTC watchdog expiration test (#100 follow-up) | Completed the #100 reset-supervision expiration check without panel power. A temporary probe (archived as [evidence](docs/evidence/rwdt-expiration/README.md); ELF `cf00d2a6…`, unchanged lock `c9d299b2…`) configured only UART and the same 30 s `Stage0` `ResetSystem` RTC watchdog, touched no BSP/I2C/scan/PSRAM resource, fed for 35 s without reset, then stalled and reset 30.066 s after feeding stopped with ROM reason `rst:0x10 (RTCWDT_RTC_RESET)`; it rebooted normally and again fed 35 s without reset. Under-bias reset and panel containment after reset remain unverified and unauthorized. |
| 2026-12-21 | Issue #88 step 1: Embassy compatibility example | Added the opt-in `embassy` feature pinning esp-rtos 0.5.0 (`esp32`, `embassy`), embassy-executor 0.10.0 and embassy-time 0.5.2 (`tick-hz-1_000_000`) on esp-hal 1.3.0, plus `examples/embassy_demo.rs` and CI builds. Chose TIMG1 timer0 for the esp-rtos scheduler/time-driver alarm (not TIMG0, whose `TimerGroup::new` peripheral reset would clear the HAL LACT `Instant`), kept the RTC WDT reset supervisor and optional PGOOD IRQ tokens, avoided embassy-executor arch/InterruptExecutor because esp-hal/esp-rtos reserve FROM_CPU_INTR0/1 for IPC, and kept single-core ProCpu/PSRAM Normal with APP core never started. The example boots inert, drives the unchanged synchronous scan/power APIs, and spawns an independent 100 ms heartbeat task measuring scheduling lateness. Host checks pass (153 library + 8 integration, 161 per feature run), all target builds pass, and the source/feature/ELF audit shows the esp-rtos timer handler, pender and BSP IRAM paths in `.rwtext`. On exact ELFs `e6991523…` (diagnostics, app 215,872 B) and `b6ebb9a8…` (ordinary, app 176,240 B), panel-off boot/logic NORMAL/INVERT/P1.7 fixture passed (logic max refill 1,628–1,629 us, min margin 209–210 us, late 1 us; the ~43 us margin reduction is attributed to the 100 ms TIMG1 heartbeat tick preempting one producer block; no fault/event) and powered runs passed: diagnostics NORMAL/INVERT/NORMAL repeat 2,284,262/2,284,355/2,284,374 us (scan 1,491,520–1,491,540, max refill 1,588 us, min margin 251 us, late 1 us, handoff 183 us, I2C 1,071, zero events, checkpoints 9, shutdown 395) and ordinary 2,279,758/2,286,993/2,279,840 us; all Ok with verified shutdown/Idle. The heartbeat reports 100,025–100,026 us idle intervals (max late 32 us) and a 2.30–2.31 s blocking gap after refresh, explicitly confirming no scan concurrency from an async wrapper alone; no new visual/optical/analog or multicore claim ([Embassy docs](docs/embassy.md), [evidence](docs/evidence/embassy-compat/README.md)). |
| 2026-12-21 | Issue #88 step 3: cancellation-safe async display API | Added the runtime-independent allocation-free worker/client API (`DisplayWorker`/`DisplayClient`/`DisplayShared`, `src/async_display/`) over the shared `RefreshMachine` and resumable lifecycle. The worker owns the controller and one transferred `Framebuffer<'static>` from acceptance through Ready/fault cleanup; a single bounded operation slot gives explicit Busy/frame return and prevents overlap; a four-entry event ring drops oldest events without blocking safety progress. Waiting is distinct from execution: dropped waiter/client/consumer never cancels cleanup; cancel is accepted only while queued and rejected with the active phase otherwise; `ScanComplete` is distinct from `Ready`; `Fault` carries `containment_verified` and latches sticky fault; `submit_recover` never rearms. The worker yields only at resumable ramp/shutdown waits (scan and startup short waits stay synchronous) and exposes `RefreshSummary` metrics. Blocking `refresh_explicit_observed` now drives the same `RefreshMachine`/`CleanupPrelude` path with scan engine unchanged. Host tests with a fake clock/wait driver cover refresh/wait equivalence, Busy/backpressure, event overflow, queued cancel, active abort rejection at waits, waiter drop across phases, late discharge fail-closed, fault cleanup/unverified containment without consumer, sticky recovery and late service (171 library + 8 integration, 179 per feature run). Codex review raised three P1 findings on the first head (bounded 2,048-byte `FailureReport` retention for terminal failures/recovery instead of a boolean; latest recovery attempt replaces `containment_verified` while keeping the sticky fault latch; `WorkerRejected` returns the original board/owner on rejected worker construction) and one P2 finding on the second head (overlapping completion waiters overwriting wakers). All are fixed, with bounded four-slot tokenized completion/event waiter registries, wake-all registration, drop cleanup and explicit `TooManyWaiters` saturation; host coverage is 172 library + 8 integration (180 per feature run). On exact ELFs `71f87e53…` (blocking diagnostics, app 223,264 B) and `c2072ef6…` (async demo, app 298,912 B), panel-off logic NORMAL/INVERT/P1.7 fixture passed at #100 margins (logic 1,589 max refill / 252 min margin / 189 handoff, 680,393/680,391 us; fixture 618,235 us, cleanup verified) and async inert boot passed (heartbeat 100,025–100,026 us, max late 32 us, no wait requests). Powered async NORMAL/INVERT/NORMAL repeat on one boot all returned Ready/verified shutdown/Idle at 2,296,793/2,296,718/2,296,733 us (scan 1,493,264–1,493,274 us, max refill 1,592 us, min margin 250 us, max late 0 us, handoff 171 us, 1,071 transactions, shutdown 395); per-refresh CPU wait was 654 ms (550 ms explicit settle+guard) with per-phase wait lateness 29–110 us and heartbeat +7 ticks, while scan blocking remained ~1.52 s (max late 1,517,066 us). Retained error formatting grew async flash ~64 KiB and shifted layout (+~5.7 ms scan vs blocking Embassy-runtime baseline, positive 250 us margin, max refill 1,592 us, no guard/dwell/waveform/check change). No new optical/analog/multicore/under-bias claim; scan concurrency remains #90 ([async docs](docs/async-display.md), [evidence](docs/evidence/async-display/README.md)). |
| 2026-12-21 | Issue #88 step 2: shared resumable power lifecycle | Extracted allocation-free `Step`/`WaitRequest`/`WaitPhase` wait protocol (`src/power/resume.rs`) and shared state machines for containment request, discharge polling, 500 ms logic settling, full recovery composition and bias ramp. Existing blocking functions are now `DelayNs` driver loops over the same machines; public API, scan engine, waveform/timing guards, 500 ms dwell, 50 ms guard, supervision policy and error/cleanup ordering are unchanged. Shutdown wait phases are 1/1 ms containment gaps, 5 ms polls with absolute 2500 ms deadline and 500-iteration cap, 500 ms settle and 50 ms sleep guard; bias ramp uses 1 ms polls/settle/verify with its absolute 500 ms deadline after evaluation. Late wakes past deadlines fail closed without sampling/transitioning; late wakes within budget still reverify; stalled clocks remain bounded; clock regression/u64 rollover returns `ClockRegressed` with cleanup. Host tests cover blocking-vs-event equivalence across shutdown/ramp failure outcomes, exact wait sequences, late service, stalled clocks, regression/rollover and cleanup (164 library + 8 integration, 172 per feature run); all 153 prior library tests pass unchanged. On exact ELFs `cdfb4c9b…` (diagnostics, app 220,512 B) and `c5b4f55a…` (ordinary, app 181,248 B), panel-off boot/logic NORMAL/INVERT/P1.7 fixture passed (logic 680,145–680,149 us, max refill 1,632 us, min margin 207 us, late 1 us; fixture 618,079 us, select-to-ACK 895/821 us, cleanup verified) and powered diagnostics NORMAL/INVERT/NORMAL repeat passed at 2,282,036/2,282,058/2,289,236 us (scan 1,489,097–1,489,120, max refill 1,588 us, min margin 254 us, late 1 us, handoff 181 us, I2C 1,071/1,071/1,087, zero events, checkpoints 9, shutdown 395/395/411) and ordinary 2,282,471/2,282,538/2,282,534 us; all Ok with verified shutdown/Idle and unchanged dwells/transaction shapes. Heartbeat blocking gap 2,301.9–2,309.1 ms; scan remains synchronous. No new visual/optical/analog, multicore or under-bias fault claim ([lifecycle docs](docs/resumable-lifecycle.md), [evidence](docs/evidence/resumable-lifecycle/README.md)). |
| 2026-12-27 | Issue #138 compact native16/native8 feasibility: source audit and producer benchmark (experimental) | Pinned `main` `fb564eb`, archived the lockfile and audited the classic ESP32 I2S/i80 backend from pinned esp-hal 1.3.0/PAC and ESP-IDF v5.4.2/v4.4.8 (clock ownership, 16-bit DATA8..23 + BCK routing, reset/FIFO/DMA/link/descriptor/callback semantics, no restricted code import). Added opt-in `compact-native16` feature and `compact_probe`: host-verified 336-byte native8 and 672-byte native16/SPH row encoders using forward aligned u32 loads, fixed tails, implemented in IRAM, with exhaustive quad/phase/chart/independent-decoder tests. Device panel-off CPU benchmark (exact ELF `ea7b0f94…`, two identical fresh boots) measured Explicit 14,877 cycles mean / 61.99 µs row, Native8 15,096 / 62.90 µs, Native16 14,793 / 61.64 µs over changing 40 MHz Normal PSRAM chart rows; PSRAM reads dominate, so compact output halves payload but changes producer time by <1.6%. No DMA/transport, routing, clock-sweep, reduced-filler or hybrid claim yet ([issue #138 evidence](docs/evidence/compact-native16/producer/README.md)). |

## Why the explicit 16-bit architecture won

The original native 8-bit path used one DMA row at a time with per-row
start/stop/latch sequencing. Explicit 16-bit LCD samples let one finite
descriptor chain carry all 720 rows of a uniform frame, while the image
path uses two alternating 24-row slots with a shared immutable timing filler
(1911 µs blocks on a 2120 µs launch schedule). Hardware CL stays at 16 MHz:
336 clocks per row, 320 active-low SPH/XSTL clocks and 16 padding clocks.
The validated waveform, 48 cleaning frames + 9 image phases + 1 park frame,
row ordering, vertical CKV/SPV sequence and 230 µs frame settle were kept.
The paced producer's fill wrapper and LUT word kernel are IRAM-resident; the
first image phase pre-fills both 24-row slots before vertical start and
skips block-0 refill, keeping post-draw cache work outside the 1911 µs
producer window while progress and early-EOF checks remain active.

```mermaid
flowchart LR
    A[EPDPi historical baseline] --> B[Apache-2.0 BSP foundation]
    B --> C[Native 8-bit transport #44-#55]
    C --> D[Explicit 16-bit finite-chain experiments #65-#74]
    D --> E[TX_IDLE/EOF progress contract #79-#82]
    E --> F[Powered optical PoC + CKV handover #83]
    F --> G[Rail/SPV optimization + persistent sessions]
    G --> H[Consolidated explicit-only driver df29cc5]
    H --> I[Review fixes + IRAM fill/prefill a7e70e3]
```

Key negative results retained:

- Cached SPV candidates (3-transaction write-only and 5-transaction guarded)
  were compared at every host transaction boundary and not adopted: the
  write-only form can overwrite concurrent output changes or report success
  over POR/stale configuration, and the guarded form misses a PGOOD drop on
  its final write/output-read boundaries; baseline six-transaction and full
  frame audits remain.
- Grouped/alternating I2C transaction experiment timed out on device and
  was never merged; paired independent reads remain.
- Native 16-bit BCK experiments validated counts but finite per-row resets
  and synchronization were expensive; the explicit parallel stream was
  chosen instead.
- `TX_STOP_EN=1` froze multi-row output after row 0 despite DMA completion;
  `TX_STOP_EN=0` is required with explicit checkes on total EOF, TX idle,
  descriptor error, stopped readback and final EOF address.
- Early `TX_IDLE` sampling was a false failure; the progress watchdog
  replaced it without loosening producer, completion, handoff, chain or
  session deadlines.
- Six-transaction SPV transitions intentionally reduce per-transition
  configuration-read coverage; full frame-boundary checks remain and the
  detection-latency tradeoff is an explicit review item.
- A released-claim repeatability attempt and a layout-sensitive IRAM
  change each produced deterministic/real failures (detached block 20
  handoff; second-session `static_cell` panic). Both were diagnosed and
  fixed without changing timing bounds.
- A flash-layout change in `cea7751` pushed the first image block-0 refill
  over the 1911 µs producer budget (`ProducerLate`); the fix moved the fill
  wrapper to IRAM and pre-loaded the first image phase's second slot instead
  of loosening any timing check.

## Performance progression

Times are operator/CPU-observed on one Inkplate 5 Gen 2 unless marked
historical. BSP/EPDPi full-refresh times include power-up, scan and
shutdown; the Soldered reference is scan-only and uses different checks and
boundaries. Digital checks are not analog rail or pulse measurements.

| Implementation | Full refresh (ms) | Scan (ms) | Notes |
| --- | ---: | ---: | --- |
| EPDPi fork historical | 2923.7 | 2070.4 | Separate driver; comparison baseline only |
| BSP #44 native baseline | 4721.0 | 3922.8 | Native 8-bit ordinary Gray4 |
| BSP #45 paired I2C | 4480.7 | 3702.1 | Mean of four refreshes |
| BSP #49 unrolled encoder | 4230.8 | 3448.8 | Best ordinary Gray4 in that sequence |
| BSP #52 IRAM guard | 3652.2 | 2871.7 | Encoded experiment |
| BSP #53 lean transport | 3541.7 | 2761.2 | Encoded experiment; visually accepted |
| Explicit PoC c69be52 | 2795.9 | 2008.4 | First visible grayscale explicit image |
| Explicit optimized 1128ac1 | 2519.8 | 1734.4 | Shared rails + six-tx SPV + shutdown sample reuse |
| Explicit repeatable 66e058b | 2519.9 | 1734.5 | Persistent DMA reuse; IRAM timer helper |
| Consolidated df29cc5 (diagnostics ELF) | 2507.1 | 1721.9 | Three same-boot refreshes; logic checks passed |
| Consolidated df29cc5 (ordinary ELF) | 2508.2 | not profiled | Two same-boot refreshes |
| Hardened consolidated a7e70e3 (diagnostics ELF) | 2513.1 | 1727.8 | Three same-boot refreshes; logic checks; min margin 248 us |
| Hardened consolidated a7e70e3 (ordinary ELF) | 2509.3 | not profiled | Two same-boot refreshes |
| Soldered Arduino reference | not measured | ~1430–1440 | Scan only; different pulse/check model |

Final profile groups (normal, us) on `a7e70e3`: power-up 85,462; scan
1,727,816; shutdown 699,698. Uniform 49 frames: setup 97,949 (SPV 80,742),
rows 852,257, settle 12,043, rail_after 120,587 (plus frame-0 rail_before
2,407). Image 9 frames: setup 41,739 (SPV 16,002), rows 572,448, settle
2,614, rail_after 24,885. Explicit cycle: max refill 1,597 us, min margin
248 us, max late 1 us, max handoff 180 us. Rows are at vendor cadence; the
remaining gap to the vendor scan-only reference is retained safety checks
and setup. The final full refresh is ~14.0% faster than the historical
EPDPi full refresh and scan ~16.5% faster; unlike the vendor reference it
includes digital per-frame power verification, cleanup and shutdown.

Static/ELF size on hardware-validated `a7e70e3` diagnostics build: `.text`
98,053 B, `.rwtext` 9,340 B, `.rodata` 7,100 B, `.data` 1,732 B, `.bss`
89,940 B, `.stack` region 104,936 B, app/part 163,664 / 4,128,768 B;
ordinary demo app/part 150,736 B (`.text` 85,121 B). Prior `cea7751`
`.text` was 98,025 B and `df29cc5` 98,785 B.

## Provenance and safety boundaries

All original code is Apache-2.0. The waveform table comes from the
compatible MIT Soldered MicroPython distribution with its notice retained;
EPDPi (GPL) and Soldered Arduino (LGPL) implementations were used as
hardware/measurement references only, never copied or ported. See
[provenance](docs/provenance.md) and [licenses](LICENSES). Safety behaviour
retains fail-closed digital state checks, bounded waits, ordered shutdown,
the 500 ms dwell, fault latching and no automatic retry; see
[architecture](docs/architecture.md) and [testing](docs/testing.md).

## Open limitations and follow-up work

- Physical XSTL hold upper bound (`240·tcy − tstls`, about 14.95 µs)
  conflicts with the 320-clock (~20 µs) low window used by the accepted
  prior and vendor waveforms; strict datasheet compliance needs scope
  measurement or vendor clarification ([panel timing](docs/panel-timing.md)).
- No oscilloscope/logic analyzer or analog rail measurements were available;
  PMIC/PGOOD checks are digital evidence only. Final operator visual
  confirmation of the consolidated outputs is pending.
- Temperature range, long-term endurance, watchdog/reset-under-bias,
  Wi-Fi/interrupt coexistence and deep-sleep behavior are unverified.
  The #87 expander-owner/PGOOD IRQ shadow passed normal-path logic-only and
  powered device runs on exact `b4c27ce`, but controlled INT/PGOOD pulse
  capture, ISR-to-flag/containment latency, ACK-race/POR/fault containment
  on a safe fixture and separate polled-vs-IRQ overhead A/B remain open;
  no check reduction is authorized. Further timing/measurement follow-ups
  remain separate from the merge scope.
- Diagnostics remain opt-in (`diagnostics` feature); the production path
  exposes only refresh, status and explicit recovery.

### 2026-12-27 — Configuration package separation

Moved the existing storage library and its schema, host tests, revision guard and unchanged partition CSV to `crates/config-storage`; moved the two panel-off test binaries to `apps/config-demo` as consumers of the library. Kept the BSP dependency graph and root lockfile independent. The schema guard compares the old schema path when reviewing the move. No on-flash format, layout, HAL pin or hardware behavior change is intended; old evidence remains tied to its exact historical source/ELF. New build and hardware qualification must be reported separately.

### 2026-12-27 — Issue #138 compact native16 transport and reduced filler (experimental)

Completed the feasibility/measurement ticket on branch `experiment/138-compact-native16` (draft PR; no merge/production change). Added opt-in `compact-native16` diagnostics surfaces behind an experimental feature/example: host-verified 336/672 B native8/native16 row encoders with forward aligned u32 kernels, detached finite-row native16 transport with two internal-DMA slots and checked reset/stop/start/ownership, routed logic-only PCNT qualification, host failure injection for transitions/late-producer/PGOOD/cleanup, a parameterized explicit reduced-filler control, and a focused same-build PSRAM attribution benchmark. Final exact-HEAD device results (source `7dace11`, ELF `fc52f35d…546c5`): producer-only compacts give no material CPU saving (PSRAM-bound); detached native16 sustained 6,480 changing rows measured ~109.7 µs/row mean/712.5 ms so native16 is negative/marginal-stop and unchanged by 8/13.33/16 MHz clock sweep; PSRAM attribution (rotated orders, retained cold-after-draw) shows changing-PSRAM explicit encode 62.02 µs/row vs read-only checksum 50.69 µs, cached/SRAM encode ~20.0 µs/row, staging +15.0% net loss, no narrow safe encoder optimization; routed logic passed exact CL/SPH/LE and D0/D1 row counts normal/invert/repeated boots with the CL PCNT counter kept running across selector handover (Codex P1 fixed and revalidated), but diagnostic instrumentation is 3.42× rows time; reduced explicit filler at 72 µs passed 9 phases / 270 blocks in 521.6 ms vs 571.0 ms baseline with 152 µs minimum margin, all guards/pads/cleanup preserved and exact repeats. Hybrid design documents HAL clock blocker and actual SRAM (`.bss` 121,184 B; no 72 KiB reclaim claim). No panel bias/OE/GMODE/SPV, optical, analog, powered mode-switch or production claim. [Evidence](docs/evidence/compact-native16/README.md), [PSRAM attribution](docs/evidence/compact-native16/psram-attribution/README.md).

### 2026-12-27 — Issue #138 follow-up: 80 MHz Normal PSRAM diagnostic A/B (experimental)

Continued the draft #138 experiment with a separately authorized single-core
80 MHz Normal PSRAM A/B on the attached board; no production clock/profile,
waveform, guard, power path or public API changed. Source commit `7a65419`,
matched exact ELFs 40 MHz `2abd9c09…defbbb` (`compact-native16`) and 80 MHz
`1ae58209…d4ebaf` (`compact-native16,compact-psram80`, using HAL
`PsramCacheF80mS80m` only in `compact_probe`). Preflight verified ESP32 rev
v3.1, 4 MB flash, 4,194,304 B mapped PSRAM capacity, repeated 3× cold-boot
readbacks and full 4 MiB 0x55/0xaa integrity probes; Normal mode and
AutoDetect size were retained, no raw clock/size writes; issue #91 retains
production-profile ownership. Matched 40→80 results: producer explicit
61.99→42.24 µs/row, native16 61.63→41.93, native8 62.94→43.19 (ranking
unchanged, source-bound); PSRAM checksum 50.73→30.98, copy 51.52→31.77,
warm/SRAM ~20.0 unchanged, staged 71.53→51.75 (still loss vs direct 42.20),
tile encode 20.32 + 334.8→206.9 ms staging, cold-after-draw retained (43.49
vs 42.20 mean, p99 62.09 µs); native16 detached prefilled floor 54.62
unchanged, overlapped-changing 109.83→90.07 µs/row (>70 threshold; no-go
unchanged, 8/13.33 clock rerun unnecessary). Explicit reduced-filler 80 MHz
passed 79.625→50 µs targets normal/invert and fresh-boot repeats with
unchanged slots/gap/guards: baseline 570,672 µs / 807 µs margin, 60 µs
443,512 µs / 337 µs, 52 µs 391,673 µs / 147 µs, 50 µs 378,699 µs / 98 µs;
refill p50/p95/p99/max 1018/1020–21/1021/1023–24 µs, max late 0, handoff
188–190 µs, pads/cleanup pass, terminal Faulted. Conservative useful
candidate if #91 qualifies profile: 60 µs (127 ms nine-phase scan saving;
derived full-refresh ~2.50→2.38 s). 80 MHz stable enough for separate #91
qualification, not a production claim; restored verified 40 MHz default ELF.
Earlier 40 MHz negative evidence remains valid. [80 MHz evidence](docs/evidence/compact-native16/psram80/README.md), [performance table](docs/performance.md).
### 2026-12-27 — Issue #138 promotion: typed 80 MHz default / 40 MHz explicit PSRAM profiles (draft PR #140)

Opened a clean production implementation from current main `ee503d4` in
draft PR #140, preserving the full experiment on tag
`archive/issue138-compact-native16` (`fa80bf1`) and PR #139. Source
`7a30495`. Added typed `PsramProfile` (`Normal80MHz` default / `Normal40MHz`
explicit rollback) using HAL `PsramConfig` (`F80mS80m`/`F80mS40m`, Normal,
AutoDetect), read-only readback verification returning private
`VerifiedPsramProfile`, `Inkplate5V2::new_with_profile`, and legacy `new`
retaining the 40 MHz 79.625 us cadence. Selected measured conservative image
schedules (80: 60 us, 1440 us block, 1649 us slot; 40: 79.625 us, 1911/2120
us; unchanged 209 us gap, 16 MHz CL, two DMA slots, waveform, guards, power
and containment). Added diagnostics-only counted logic checks with
application-owned PCNT counters and refill distributions, and full-mapped
4 MiB masks plus four address-sensitive boot rounds in blocking/Embassy
examples. CI builds both profiles.
Exact candidate ELFs (fresh builds, lock `53f8fff2…86e66`): blocking
diagnostics 80 `a8305f59…55d06` / 40 `cf219faf…6cdd0`; ordinary and Embassy
variants recorded in the evidence identity. Panel-off device results:
3 cold boots/profile integrity/readback pass; 40/80 counted normal/invert
logic pass with exact totals `CL=241920 SPH-low=230400 LE=720 D0=17280
D1=0 mismatches=0`, 80 margin 333–334 us / max refill 1023 us / refill
p50 1021 p95/p99 1023, 40 margin 324–325 us / max refill 1497 us / p50
1494 p95/p99 1497; ordinary and Embassy boot integration pass; device
restored to the 40 MHz rollback ELF. After separate operator authorization,
powered normal/invert refreshes on exact 40/80 ELFs passed for blocking
diagnostics (40 total 2,289,635–2,289,640 us / 80 2,157,064–2,157,095 us;
image rows 571,807 → 444,666 us; margin 323–325 → 333 us; events 0),
ordinary (2,296,835–2,296,840 → 2,164,530–2,164,541 us), Embassy compatibility
(2,286,013–2,293,189 → 2,161,017–2,161,022 us) and async Embassy worker
(2,295,903–2,295,916 → 2,163,239–2,163,242 us), all verified
shutdown/Idle/Ready; the operator monitored the screen and confirmed all
normal/inverted grayscale images correct. No scope/LA, analog rail or energy
measurement is claimed. #91 qualified subset updated; unrelated profile/I2C
work stays open. Inkpanel (#130) stays explicitly on the legacy 40 MHz path
pending network-teardown/profile qualification; no settings/Web Serial
change.
[Evidence](docs/evidence/psram80-profile/README.md), [performance](docs/performance.md).
