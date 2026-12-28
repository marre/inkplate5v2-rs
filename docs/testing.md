# Testing and hardware validation

**Flash layout gate.** Before any flash command, verify the live table and
capacity against the [4 MiB settings layout](../apps/config-demo/README.md#partition-table-and-flashing).
Stop on mismatch or unknown layout. For routine replacements always pass
`--partition-table crates/config-storage/partitions-4m.csv` from the repo root
and verify the image fits the reduced factory slot. Historical commands
without this flag can destroy settings.

## Verification levels

| Level | Evidence | Proves |
| --- | --- | --- |
| Host tests | `cargo test` and diagnostics-feature run | Pure image/waveform/cadence, DMA poll/watchdog, power-state and failure-path logic |
| Target compilation | ESP32 library and release demo builds | Feature/ABI/register code compiles and links |
| Routed logic-only | Diagnostics `ARM LOGIC NORMAL/INVERT` | Pad levels, CKV handover, LUT4 row stream counts/margins with bias/OE/SPV inactive |
| Panel-off P1.7/GPIO34 fixture | Diagnostics `ARM PGOOD FIXTURE` (IRQ selected) | Production GPIO34 ISR/sticky path, status-before-input ACK, short-event retention, arm/disarm capture, restoration and logic-only transport-abort callback |
| Powered refresh | Ordinary or diagnostics `ARM REFRESH ...` | Digital power-up, scan, verified shutdown and optical output |
| Physical measurements | Scope/logic analyzer/rail meter (not available) | Actual pulse timing, setup/hold and analog rails |

Host and digital checks do not establish physical timing, rail voltage or
optical quality. Hardware runs require separate operator authorization after
the earlier stage and a fresh isolation/boot; stop on any fault, unexpected
margin/timing or visual anomaly. The P1.7/GPIO34 fixture establishes digital
delivery on the recorded unit but does not provide an asynchronous mid-DMA
stimulus, physical edge latency, analog rails or a hardware interlock; see
[PGOOD supervision](pgood-supervision.md) for the staged gates.

## Automated checks

CI is authoritative (`.github/workflows/ci.yml`):

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo clippy --lib --tests --features diagnostics -- -D warnings
cargo test
cargo test --lib --tests --features diagnostics
cargo check --lib --features esp32 --target xtensa-esp32-none-elf -Zbuild-std=core
cargo build --release --example demo --features demo --target xtensa-esp32-none-elf -Zbuild-std=core
cargo build --release --example demo --features diagnostics --target xtensa-esp32-none-elf -Zbuild-std=core
INKPLATE_PSRAM_40MHZ=1 CARGO_TARGET_DIR=target/psram40 cargo build --release --example demo --features diagnostics --target xtensa-esp32-none-elf -Zbuild-std=core
cargo build --release --example embassy_demo --features embassy --target xtensa-esp32-none-elf -Zbuild-std=core
cargo build --release --example embassy_demo --features embassy,diagnostics --target xtensa-esp32-none-elf -Zbuild-std=core
cargo build --release --example embassy_async_demo --features embassy --target xtensa-esp32-none-elf -Zbuild-std=core
```

Host coverage includes exhaustive waveform/encoder mapping, independent
packer/lane histogram on the native chart, framebuffer layout and drawing,
53-frame plan, per-profile image schedule selection (80 MHz 1440/1649 us and
40 MHz 1911/2120 us, both leaving the 209 us gap), startup PSRAM readback
decoding/fail-closed mismatch tests, pacing/launch-window/progress-watchdog
contracts, DMA poll bounds, power inspection/ramp/standby/discharge/recovery failure injection,
explicit refresh/session/end-session failure paths, SPV transaction order and
configuration-failure injection, chart coverage/inversion, and the expander
owner/supervision matrix: desired/confirmed/observed invalidation, masked
updates preserving unrelated bits, transaction-boundary I2C/event/POR
injection, status/input ACK races, arm-before-OE/disarm-before-shutdown
lifecycle and repeated sessions, and baseline versus cached SPV candidates
(concurrent overwrite and boundary coverage comparison). It also covers the
panel-off P1.7 fixture's transaction-boundary failure injection and
restoration, plus the diagnostics controller fixture's ISR/ACK/transport
abort/report path. The supported simple IRQ policy adds host tests for
the exact healthy 116-SPV-write/24-final-audit phase shape and repeatability,
SPV line-event abort and plan invalidation, SPV write-error retention,
bounded transport abort and final-audit late-fault cleanup, plus regression
coverage that the default board selection uses simple IRQ with tokens and
retains polling without them. The issue #88 step-1 tree had 153 library + 8 integration tests (161 per
feature run); the step-2 resumable lifecycle adds 11, and step-3 async
worker/client tests add 8, for 172 library + 8 integration (180 per feature
run). See [resumable lifecycle](resumable-lifecycle.md) and
[async display](async-display.md).

## esp-hal 1.3.0 migration gate (issue #89 stage 1)

The dependency is now esp-hal 1.3.0 / esp-bootloader-esp-idf 0.7.0 with the
WDT-3.15 workaround linked (`esp-hal/rt`); see
[migration evidence](evidence/esp-hal-1.3-migration/README.md). Stage 1 is
single-core only. It requires:

1. Exact dependency/feature/lock audit and ELF symbols for
   `__naked_level_4_interrupt`, `sym_livelock_state/saved` and the default
   level-4 handler in `.rwtext`, with our `now_us`/fill/GPIO ISR still in IRAM.
2. Green `cargo fmt`/Clippy/tests and all three ESP32 builds, with app/IRAM
   size and layout deltas recorded against `#99`.
3. The staged single-core device checks in the procedure below (fixture,
   logic NORMAL/INVERT, same-ELF POLLED vs IRQ) and then separately authorized
   powered normal/invert/repeat plus optical confirmation on the exact final
   ELF.

Local host/target/ELF checks pass. On the exact diagnostics ELF
`2dd21be1…` (app 209,216 B), fresh boot reported 4 MiB PSRAM Normal, both
probes passed and `Initialize: Ok`; the panel-off P1.7/GPIO34 fixture, routed
logic NORMAL/INVERT under IRQ selection, and a logic NORMAL run under POLLED
selection all passed with terminal Faulted and verified cleanup
([migration evidence](evidence/esp-hal-1.3-migration/README.md)). The
separately authorized powered runs also passed: diagnostics POLLED
2,501,977-2,509,053 us (scan 1,722,107-1,722,223, max refill 1,590-1,591 us,
min margin 250-251 us) and IRQ 2,284,538-2,291,737 us (scan
1,491,776-1,491,810, max refill 1,591 us, min margin 248-249 us, zero events),
plus ordinary normal/invert/repeat at 2,286,422 / 2,286,480 / 2,293,597 us;
all nine refreshes returned Ok with verified shutdown and Idle. The operator
visually confirmed the normal/inverted output (visual acceptance only, not an
optical or analog measurement). The workaround is linked but dormant
without an APP core; runtime multicore activation, stress and latency
measurement are the separate stage-2 qualification and are not claimed.

## Embassy compatibility example (issue #88 step 1)

The opt-in `embassy` feature pins esp-rtos 0.5.0 (`esp32`, `embassy`),
embassy-executor 0.10.0 and embassy-time 0.5.2 (`tick-hz-1_000_000`) with
esp-hal 1.3.0; see [Embassy compatibility](embassy.md) and the
[evidence record](evidence/embassy-compat/README.md). CI additionally builds
`embassy_demo` for `embassy` and `embassy,diagnostics`. The example uses
only the single-core thread-mode executor, TIMG1 timer0 for the esp-rtos
alarm, leaves TIMG0 LACT for the HAL `Instant`, keeps the RTC WDT as reset
supervisor and drives the unchanged synchronous BSP APIs with an
independent 100 ms heartbeat/latency task. On exact diagnostics ELF
`e6991523…` (app 215,872 B) and ordinary ELF `b6ebb9a8…` (app 176,240 B),
fresh-boot panel-off checks passed: inert boot/Idle + 4 MiB PSRAM Normal +
heartbeat (`100,025–100,026 us` interval, `max_late 32 us`), logic
NORMAL/INVERT (masks `2/2/10/10/2/2`, 30 blocks, max refill
1,628–1,629 us, min margin 209–210 us, late 1 us, handoff 182–184 us,
680,134–680,136 us, terminal Faulted) and the P1.7/GPIO34 fixture
(618,073 us, select-to-ACK 892/823 us, transport abort/cleanup verified).
The logic margin reduction versus #100 is attributed to the periodic
TIMG1 heartbeat tick preempting one producer block; guards and sequence
are unchanged. Separately authorized powered runs passed with verified
shutdown/Idle: diagnostics NORMAL/INVERT/NORMAL repeat at
2,284,262/2,284,355/2,284,374 us (scan 1,491,520–1,491,540, max refill
1,588 us, min margin 251 us, max late 1 us, handoff 183 us, I2C 1,071,
zero events/checkpoints 9, shutdown 395) and ordinary
2,279,758/2,286,993/2,279,840 us. Heartbeat `last_interval_us` after each
refresh was 2,299.7–2,306.9 ms (diagnostics 2,304.2–2,304.3 ms),
demonstrating the ~2.28 s synchronous refresh blocking interval and that
an `async fn` alone adds no scan concurrency; no CPU time is made available
during scan in this step. No new visual/optical/analog claim and no
multicore qualification are made.

## Resumable power lifecycle (issue #88 step 2)

The shutdown/containment and bias-ramp paths are now shared allocation-free
state machines returning qualified wait requests (`resume.rs`); the existing
blocking functions drive the same machines with `DelayNs`. Wait phases and
late-service semantics are documented in [resumable lifecycle](resumable-lifecycle.md).
Host tests cover blocking-vs-event equivalence across shutdown and ramp
outcomes, exact wait sequences (shutdown 1+1+5+500+50 ms; ramp settle/verify
1 ms), late deadline rejection, post-wait reverification, stalled-clock
bounds, clock regression/rollover and cleanup retention (164 library + 8
integration, 172 per feature run). Scan engine, public blocking API,
waveform/timing guards, 500 ms dwell and supervision policy are unchanged.
Device verification on exact ELFs `cdfb4c9b…` (diagnostics, app 220,512 B)
and `c5b4f55a…` (ordinary, app 181,248 B) passed panel-off boot/logic
NORMAL/INVERT/P1.7 fixture (logic 680,145–680,149 us, max refill 1,632 us,
min margin 207 us, late 1 us; fixture 618,079 us, select-to-ACK 895/821 us,
cleanup verified) and powered diagnostics NORMAL/INVERT/NORMAL repeat
(2,282,036/2,282,058/2,289,236 us; scan 1,489,097–1,489,120, max refill
1,588 us, min margin 254 us, late 1 us, handoff 181 us, I2C
1,071/1,071/1,087, shutdown 395/395/411, zero events) plus ordinary
2,282,471/2,282,538/2,282,534 us, all Ok/verified shutdown/Idle with
unchanged 500 ms dwell/sleep guard and transaction shapes; see
[resumable lifecycle evidence](evidence/resumable-lifecycle/README.md).
The cancellation-safe async API/Embassy adapter was delivered in #105; see below.

## Device procedure (exact ELF)

1. Record source commit, clean archive of the release ELF/Cargo.lock and tool
   versions; confirm flash backup and ROM recovery. Diagnose `arm`/panel power
   isolation and stop conditions before flashing.
2. Flash the diagnostics build for logic checks with
   `--partition-table crates/config-storage/partitions-4m.csv`, after
   verifying the live layout/fit and backup. Default example builds request
   `Normal80MHz` (`PsramCacheF80mS80m`); build with
   `INKPLATE_PSRAM_40MHZ=1 CARGO_TARGET_DIR=target/psram40` for the explicit
   40 MHz rollback ELF (`Normal40MHz`, `PsramCacheF80mS40m`). At the boot
   prompt select `INIT IRQ` (normal simple IRQ path), `INIT POLLED` (retained
   polling), or `INIT SHADOW` (archived shadow comparison); if nothing is
   received within 2,000 ms it defaults to normal IRQ. Selection happens
   before initialization/refresh and cannot be changed live. Boot must print
   the selected `PSRAM profile` and HAL request, `PSRAM capacity: 4194304
   bytes`, `PSRAM profile verified: ... readback compatible; APP=false`,
   `PSRAM full-capacity probe passed: 4194304 bytes, masks 0x55/0xaa + 4
   address-sensitive rounds, APP=false`, and `Initialize: Ok(()); state=Idle`.
3. From Idle, send `STATUS`, then exactly one `ARM LOGIC NORMAL` on a fresh
   boot. Require `Logic check: Ok(...)`, masks `idle=0x02`, `begin=0x02`,
   `vertical=0x0a`, `handover=0x0a`, `rows=0x02`, `second_begin=0x02`,
   30 blocks, positive refill/late/margin/handoff values consistent with the
   selected cadence (80 MHz default ~1,023 us max refill / ~329-334 us
   margin; 40 MHz explicit ~1,497 us / ~324 us), terminal `state=Faulted`,
   and no bias/OE/SPV request. The diagnostics `ARM LOGIC` command uses
   `explicit_logic_check_counted`, so require `Pad counts:` with
   `blocks=30`, `rows=720`, exact `cl=241920`, `sph_low=230400`, `le=720`,
   D0/D1 totals matching `expected_*`, `mismatches=0`, discarded no-fill
   sample (`refill_samples=28`, 80 MHz p50/p95/p99 ~1021/1023/1023 us,
   40 MHz ~1494/1497/1497 us), and terminal Faulted. Reset for a separate
   fresh boot and run `ARM LOGIC INVERT` with the same checks. Repeat the
   boot/logic check for the explicit 40 MHz rollback ELF and confirm the
   slower cadence is selected; a 40 MHz caller must never observe the 60 us
   schedule. A logic failure is terminal; stop and inspect.
3a. Panel-off P1.7 fixture: fresh boot, select `INIT IRQ`, `STATUS` Idle,
   then `ARM PGOOD FIXTURE`. Require `Ok(PgoodFixtureReport ...)` with
   status before input `[0, 128]`, expected input bit, status after `[0, 0]`,
   sticky retention, high/sticky evidence through mask restore/disarm,
   restoration and `transport_aborted`/`transport_event_observed`/
   `cleanup_verified` true, terminal `state=Faulted`. This never requests
   panel bias/OE/GMODE/SPV; stop on any failure. Reset before any powered run.
4. For powered validation, obtain separate operator authorization; this
   document and the profile-verification work do not authorize panel power.
   Boot fresh, select the mode before initialize (`INIT POLLED` for retained
   polling or `INIT IRQ` for the normal simple path; diagnostics `INIT
   SHADOW` is comparison-only), and confirm `STATUS: Idle`. On the
   diagnostics ELF, send `ARM PROFILED NORMAL`, then `ARM PROFILED INVERT`,
   then `ARM PROFILED NORMAL` again on the same boot with `STATUS` Idle
   between commands; repeat with the other mode on a separate fresh boot for
   a controlled A/B. On the ordinary ELF, send `ARM REFRESH NORMAL` then
   `ARM REFRESH INVERT`. Require `Refresh: Ok`, `Digital shutdown verified`,
   `Refresh complete; board Idle`, no reset/fault, and unchanged benign
   scheduling margins. Check the visible chart and inverse; record timings,
   frame groups, margins, transactions and shutdown. The 80 MHz default
   changes CKV-low dwell and requires separate normal/invert and
   representative grayscale optical qualification (and #91 operating-profile
   qualification) before promotion; a failed or pending optical gate leaves
   the profile draft/40 MHz rollback.
5. On any failure/uncertain shutdown, stop, retain the primary/cleanup log,
   attempt `RECOVER` only if safe, and do not retry the powered command
   without a fresh reset/boot and authorization.

## Current evidence

Typed startup-profile implementation (PR #140, source `7a30495`): exact
blocking diagnostics ELFs 80 MHz `a8305f59…55d06` / 40 MHz
`cf219faf…6cdd0`, lock `53f8fff2…86e66`; 3 cold boots per profile passed
profile readback verification, 4,194,304 B full-mapped masks 0x55/0xaa plus
4 address-sensitive rounds; repeated normal/invert counted logic passed
exact `CL=241920, SPH-low=230400, LE=720, D0-high=17280, D1-high=0,
mismatches=0` with 80 margin 333–334 us / max refill 1023 us and 40 margin
324–325 us / max refill 1497 us; ordinary/Embassy boot integration passed.
Separately authorized powered normal/invert refreshes passed on exact
blocking/ordinary/Embassy/async ELFs for both profiles with verified
shutdown/Idle and zero events; operator monitoring confirmed normal and
inverted grayscale output correct. Blocking 80 MHz reduced image rows
571,807 → 444,666 us and total refresh ~2,289,6xx → ~2,157,0xx us; margin
323–325 → 333 us. No analog/scope or energy measurement claimed; #91
unrelated profile/I2C work remains open. Device was restored to the 40 MHz
rollback ELF. See [profile evidence](evidence/psram80-profile/README.md).

Exact consolidated source `a7e70e3`, diagnostics ELF `c8abecdb…`, ordinary
ELF `65903e4e…`: fresh-boot normal/invert logic checks passed (Ok/Faulted,
all masks, 30 blocks, max refill 1,609 us, min margin 251/252 us, max late
1 us, max handoff 176 us, 677.5 ms); three powered refreshes on one boot
without reset returned Ok/verified shutdown/Idle in 2,513,064 / 2,513,044 /
2,513,046 us (scan 1,727.8 ms, shutdown 699.7 ms, max refill 1,597 us, min
margin 248 us, max late 1 us, max handoff 180 us). Ordinary demo
normal/invert returned 2,509,276 / 2,509,221 us. Operator visual confirmation
of the later simple-IRQ normal path was accepted on exact `590b88d` (see
below); the earlier `a7e70e3` outputs were not separately visually confirmed.
Logs and build identities:
[integration evidence](evidence/integration/README.md). Post-validation
review-fix source `cea7751` (initialization owner preservation and
completion-wait progress monitoring) passed formatted/Clippy host checks
(121 tests per feature run) and both ESP32 release builds, but its exact-ELF
logic check exposed a deterministic frame-0 block-0 `ProducerLate` failure
(`refill_us=1860`); `a7e70e3` adds the IRAM fill wrapper and first image
phase slot prefill/skip and supersedes it with the validated results above.

Historical validation records for native, explicit experiments and the first
powered optical PoC are preserved in [testing-history.md](testing-history.md),
[explicit optical result](evidence/explicit-optical-poc/RESULT.md) and
[detached cycle evidence](evidence/explicit-cycle/README.md).

Issue #87's expander owner and IRQ shadow have host fault-injection, target
compilation and normal-path device evidence on exact `b4c27ce`: fresh-boot
logic-only checks (`Ok`/Faulted, masks `0x02/0x02/0x0a/0x0a/0x02/0x02`,
30 blocks), three same-boot diagnostics powered refreshes with
`SupervisionReport { mode_irq: true, arm_successes: 1, disarms: 1,
checkpoints: 125, input_checks: 232, line_checks: 48354, events: 0 }` and
verified shutdown, plus ordinary normal/invert; see
[device evidence](evidence/pgood-irq/README.md).

The focused follow-up experiment branch `8f74f1a` (exact diagnostics ELF
`7c621c09…`, app 212,992 B, lock `dfc1ea57…`, flash backup `3362e683…`)
added and passed the P1.7/GPIO34 panel-off fixture on two fresh boots
(status-before-input `[0,0x80]`/input/status-after `[0,0]`, sticky retention,
masking-active capture, transport abort and verified restoration; ISR CCOUNT
intervals 40,032/34,054 cycles, software select-to-ACK 980/871 us) and a
controlled same-ELF POLLED vs IRQ A/B: POLLED repeat 2,517,757 us / scan
1,735,509; IRQ repeat 2,657,600 / 1,865,895 (+139,843 us total; +881 I2C
transactions; max refill/max late/max handoff unchanged 1,588/1/191 us, min
margin 255 vs 253 us). Exact results and logs:
[fixture/A-B evidence](evidence/pgood-fixture-ab/README.md). The proposed
simplified hybrid policy and non-PGOOD detection-gap analysis are in
[PGOOD supervision](pgood-supervision.md), not implemented or promoted.
Asynchronous mid-DMA stimulus/latency under DMA/cache interrupts still
requires an external safe fixture; analog/optical/timing qualification and
#85 remain separate. No powered-panel fault injection or check-frequency
reduction is authorized. Failure evidence carries line CCOUNT timestamps
(`first_edge_cycles`, `observed_cycles`); convert with the recorded CPU
clock. Record exact source/ELF/lock hashes and stop on any
event/uncertainty.

### Supported simple IRQ path evidence (consolidated)

The consolidated normal API selects the simple IRQ scan path when
`BoardResources.pgood_interrupt` tokens are supplied (`initialize`) and
retains the validated polled path when omitted (`initialize` without tokens);
the diagnostics `initialize_shadow_irq`/`INIT SHADOW` comparison is archived.
Host/target checks pass (153 library + 8 integration, 161 per feature run;
exact healthy phase shape `setup/spv=116`, `rail_before=0`, `rows=0`,
`settle=0`, final-audit `rail_after=24`, repeatability, SPV event/write-error
plan invalidation, bounded abort/cleanup, final-audit late fault, and default
IRQ-vs-polled selection regression).

Optical-accepted tested source `590b88d` (evidence `708cd34`, ELF
`8fb2a97c…`, lock `dfc1ea57…`, backup `113fd479…`): panel-off fixture
(ISR CCOUNT 37,998/32,716 cycles, select-to-ACK 959/863 us), logic-only
normal/invert (max refill 1,635/1,636 us, min margin 241 us), and same-ELF
POLLED vs SIMPLE A/B: POLLED repeat 2,514,340 full / 1,728,457 scan / 2,642
I2C; SIMPLE repeat 2,296,480 / 1,497,639 / 1,087 (-217,860 full, -230,818
scan; max refill 1,590, min margin 253, max late 1, max handoff 184; events/
input-checks 0, verified shutdown/Idle). Operator confirmed this tested source
optically looks good; normal-path optical acceptance only.

Final consolidated source `3e5b475` (normal API-selection/layout changes, ELF
`0904f22e…`, backup `a42561de…`, app 213,072 B) was separately authorized,
staged and powered-verified: `INIT IRQ` normal API selected `simple_scan:
true`; fixture CCOUNT 37,486/32,176 cycles, select-to-ACK 949/883 us;
logic-only normal/invert masks `2/2/10/10/2/2`, max refill 1,637 us, min
margin 238/239 us; same-ELF A/B repeat POLLED 2,514,479 / 1,728,421 / 2,642
I2C vs normal IRQ 2,297,286 / 1,498,281 / 1,087 (-217,193 full, -230,140
scan; max refill 1,591, min margin 255, max late 1, max handoff 188; zero
events, verified shutdown/Idle). No new visual observation for this ELF.
Accepted trade-off: no in-scan heartbeat/further routine reads; deferred
expander-POR/IRQ-loss and non-PGOOD PMIC faults to final audit. Remaining
physical/async/analog gates (#85) are unchanged
([simple-IRQ evidence](evidence/simple-irq-scan/README.md),
[PGOOD supervision](pgood-supervision.md)).

## Limitations and gates

No oscilloscope or logic analyzer is available; digital PGOOD/PMIC,
expander and PCNT-style logic checks are not analog rail or pulse-width
measurements. The ED052TC4 XSTL hold upper bound remains unresolved
([panel timing](panel-timing.md)). The 80 MHz default profile changes
CKV-low dwell and has no powered/optical qualification yet; issue #91 owns
production profile qualification. Board/module scope is the specified
WROVER-E (4 MiB mapped Normal window); physical PSRAM ID, voltage/temperature
limits, long-duration stability and energy per refresh (no suitable
instrumentation) remain unqualified. The application owns PSRAM startup;
the BSP verifies readback and never writes shared clocks.
The 30 s RTC watchdog is not fed inside refresh. Panel-off expiration was
verified in [RTC watchdog evidence](evidence/rwdt-expiration/README.md):
feeding for 35 s did not reset, and 30.066 s after feeding stopped the ROM
reported `rst:0x10 (RTCWDT_RTC_RESET)` and rebooted normally. Timeout/reset
behavior under panel bias remains unverified, and an RTC `ResetSystem` does
not prove panel power-down.
Temperature range, endurance, repeated boots, Wi-Fi/interrupt coexistence and
deep-sleep behavior remain open. Do not claim release or electrical
qualification from these checks.

## Cancellation-safe async display (issue #88 step 3)

The runtime-independent worker/client API shares the resumable refresh,
ramp and shutdown machines; see [async display](async-display.md). Host
tests with a fake clock/wait driver cover successful refresh and wait
sequence, `Busy` backpressure with returned frames, event-ring overflow
without blocking cleanup, cancel only while queued plus explicit rejection
in active phases, waiter drop before and at each shutdown wait, late
discharge wake failing closed without `Ready`, fault cleanup and unverified
containment with no consumer, sticky fault and recovery, and late
completion service. The scan engine remains synchronous; initialization and
the short logic-enable delays remain synchronous `DelayNs` waits, while
ramp and shutdown waits yield to the supplied async timer (654 ms requested
on the recorded path, including 550 ms explicit discharge settle + sleep
guard). The blocking API and all prior tests remain unchanged. Exact ELFs from
source `53484bc` (both review passes fixed): blocking diagnostics ELF
`71f87e53…` panel-off logic NORMAL/INVERT/P1.7 fixture passed at #100 margins
(1,589 us max refill / 252 us min margin / 189 us handoff; fixture 618,235
us) and async ELF `c2072ef6…` inert boot + powered NORMAL/INVERT/NORMAL repeat
all returned Ready/verified shutdown/Idle at 2,296,793/2,296,718/2,296,733 us
(scan 1,493,264-1,493,274 us, max refill 1,592 us, min margin 250 us, max
late 0 us, handoff 171 us, 1,071 I2C transactions, shutdown 395, 654 ms CPU
wait available, heartbeat +7 ticks while scan blocked ~1.52 s). Terminal
failures/recovery retain bounded 2,048-byte FailureReports; latest recovery
replaces containment evidence while fault stays latched; rejected worker
construction returns the original board; bounded four-slot waiter registries
prevent overlapping waiters losing wakes and return TooManyWaiters on
saturation. The async ELF grew ~64 KiB flash from retained error formatting
and shifted scan/layout (+~5.7 ms scan, positive 250 us margin, no guard
change); see [async display evidence](evidence/async-display/README.md).

Operator acceptance (2026-12-21): the device still looks good. Final-head
`1299dff` and post-merge `b0e7d27` CI passed, with clean final Codex review.
This observation is qualitative, without a new ELF hash or separate optical
measurement. The final refactored blocking ELF has panel-off evidence only;
its powered regression remains a #86 follow-up. See the final async evidence.

## USB panel-off regression

Use the [HIL/1 procedure](hil.md) for offline builds, planning, isolation
and separate manual acceptance. No shared access or automatic reset.
A screen pass still requires inspection before any subsequent boot.
