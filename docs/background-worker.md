# Experimental background display worker (#90)

Status: offline candidate, not qualified. Depends on #103 and PR #107.
Do not enable any powered operation until the selected mapping, startup,
HAL workaround and workload have passed #103 and the operator explicitly
authorizes a new exact-build validation. No default changes.

## Execution choice

Start with two bare-metal core-local loops, no RTOS or second executor in the initial control.
PRO retains the initialized board/controller, GPIO34 affinity, synchronous
scan, SystemClock (LACT) and independent RTC WDT. APP owns the blocking UART,
two Gray4 frames and the existing DisplayClient. Only the blocking UART
moves from boot PRO to APP; no display resources move. The owner polls the
existing DisplayWorker::run future with a no-op waker, using blocking DelayNs
for the resumable waits. This is intentionally a dedicated-core control,
not an Embassy integration or a change to the worker or scan engine.
APP can render while PRO scans and while it waits. PRO may block for the
whole operation; application progress is measured on APP. There is one
thread-mode DisplayShared caller per core, no IRQ or preemptive same-core
callers, no flash/sleep/radio, and no competing timers. The shared lock
is short-held, not proof of bounded acquisition if a peer stalls. Waker
callbacks are outside it; phase publication uses a separate atomic and does
not wait on a peer-held lock during scan entry. ScanComplete uses a
nonblocking lock attempt and is deferred to terminal publication when
contended, so the owner can continue cleanup. The candidate constructs `DisplayShared::new_polling()` and uses only
polling. This prevents accidental registration or invocation of foreign
executor wakers; async waiters return an explicit error. Terminal-lock
progress after peer failure remains a qualification limit. Real RTOS/Embassy
placement must be separately audited, including scheduler preemption, IPC,
timer ownership, shared clock locking and ISR timing; do not infer support
from this example.

APP is started before Psram::new and waits in IRAM with internal atomics.
Both mappings use automatic full 4 MiB detection, 40 MHz requested PSRAM,
240 MHz CPU; reject other capacity or unaligned/overlapping ranges. The
first frame is at offset zero and the second at either 460800 (same half)
or 2097152 (opposite halves). Each is exactly 460800 bytes. PRO writes
address-dependent patterns in both frames, APP verifies then writes a
second generation and relinquishes ownership, PRO independently verifies
and releases the frames permanently. Release/acquire orders the ownership
handshakes; does not establish hardware cache coherence in Normal mode.
No allocation or full-frame copy. No DMA in PSRAM.

The queue-only build never polls the actual DisplayWorker future: it
tests early APP startup and two zero-copy ownership round trips via the
real DisplayClient: APP queues a patterned frame, PRO cancels it, verifies
its pointer and bytes, writes a new generation and resubmits; APP cancels
and verifies the returned pointer and bytes. Both terminal outcomes are
Cancelled, never Ready. This tests the real command/completion storage and
cache visibility across cores without running the actual worker or scan. Actual powered candidate
uses the same worker implementation and explicit arm commands only. Each
successful operation exchanges the physical frame roles; render mode
writes the other frame in four-row chunks using the native chart. Status
sampling at roughly 1 kHz (or slower when work takes longer) reports
observed scan ticks, rows, maximum local CCOUNT gap between consecutive
scan samples and maximum gap over the complete observed operation; not
a hard latency guarantee or exhaustive phase trace. CCOUNT wraps after
about 17.9 seconds at 240 MHz; these measurements are for bounded normal
operations and do not establish longer stall duration.
Returned frame pointer and native chart bytes are verified. No auto retry,
fault stops new requests, no APP watchdog feeding, no automatic reset or
containment claim. Preserve existing PGOOD checks, waveform, 1911 us
producer window, 2120 us slots, 16 MHz CL and 500 ms dwell.

## APP-only Embassy candidate (panel-off only)

The pinned [esp-rtos 0.5.0 source](https://github.com/esp-rs/esp-hal/blob/esp-hal-v1.3.0/esp-rtos/src/lib.rs)
provides `start_on_second_core_only`: APP owns the scheduler and its
thread-mode Embassy executor, while PRO stays bare-metal. It explicitly
forbids calling RTOS APIs from PRO (including waking an APP task), because
the scheduler lock masks interrupts and spins. It also excludes esp-radio
Wi-Fi/BLE and automatic light sleep. Do not start a second scheduler or
register APP executor wakers in DisplayShared; `new_polling()` enforces
the latter. APP polls the existing command/completion slots using a
local Embassy timer and a separate heartbeat task; PRO never enters
esp-rtos after startup. No powered variant of this scheduler experiment
is permitted (combining the two features is a compile-time error).

Startup: TIMG1 timer0 is assigned to APP's scheduler; HAL owns TIMG1 WDT
and level-4 interrupt 24. The scheduler starts APP before PSRAM detection,
then its sole main thread raises the **local** run level to 3 using HAL
`RunLevel::change`, enters the existing IRAM handshake, and restores the
previous level after REGION is published. This masks APP scheduler/normal
interrupts while PRO changes PSRAM mapping without holding a global lock;
level 4 remains available for the HAL workaround. Only after mapping and
two-way memory verification does APP start its Embassy executor.
The boot path and IRAM wait placement require exact-ELF inspection and
hardware confirmation; do not assume all ROM/HAL startup interactions
are qualified. No cache disabling, flash, radio, or sleep is supported.
TIMG1 timer0 and WDT coexistence and actual workaround activation must be
checked with #103 before this variant is even considered for a routed
logic-only scan. The powered candidate remains bare-metal.

A specific new risk is visible in the pinned
[HAL time source](https://github.com/esp-rs/esp-hal/blob/esp-hal-v1.3.0/esp-hal/src/time.rs#L773-L800):
`Instant::now` reads TIMG0 LACT using a shared RawMutex around its latch.
Embassy's timer driver uses this same clock on APP. Even with no
cross-core wakers, PRO's deadline/Delay reads may wait on an APP-held
clock lock; if APP stalls while owning that lock, progress is not bounded.
The panel-off builds therefore run a common one-second contention probe
after the two frame handoffs. PRO brackets each HAL clock read using
local CCOUNT, paced at up to 100 kHz; report sample count, worst cycles
and monotonicity. APP reports poll progress and worst consecutive-sample
gap, and the Embassy variant also requires an independent heartbeat task
to advance. Divide cycles by 240 for microseconds. The bare-metal control
does not use LACT on APP. This is a microbenchmark, not a measured
producer bound, actual scan or replacement for #103. Require a later
logic-only scan under qualified scheduler/timer load and a separate
decision before adding powered Embassy support. No preemptive same-core
shared-state callers or interrupt-executor clients are supported.

## Builds and staged evidence

Panel-off build, after #103 startup/mapping gate and explicit permission
to flash the experimental image:

```sh
cargo +esp build --release --example background_demo --features background-experimental --target xtensa-esp32-none-elf -Zbuild-std=core
```

Record exact source/lock/ELF hashes and serial logs. Select one per boot:
INIT EVENODD SAME, INIT EVENODD SPLIT, INIT LOWHIGH SAME, INIT LOWHIGH SPLIT.
Require preflight Idle, memory handoff pass, PANEL-OFF cross-core
queue/cancel pass and PANEL-OFF clock probe pass. Reset between selections.

The separately compiled APP-only scheduler control is also panel-off:

```sh
cargo +esp build --release --example background_demo --features background-embassy-experimental --target xtensa-esp32-none-elf -Zbuild-std=core
```

Record the same mapping/placement and clock measurements as the
bare-metal control, plus independent Embassy heartbeat progress.
Do not flash until #103 startup/mapping gate and startup/ELF audit have
been assessed; do not arm panel power with this feature. This does not substitute for #103 memory, IRQ,
deadline, fixture and logic-only evidence; it does not arm bias.

The separately gated powered-capable ELF is compiled by CI solely to
check types/linking. **Do not flash or arm it until #103 has passed the
applicable panel-off checks and the operator separately authorizes
the exact build and test plan.**

```sh
cargo +esp build --release --example background_demo --features background-powered-experimental --target xtensa-esp32-none-elf -Zbuild-std=core
```

After applicable qualification, compare same-build mapping/placement
and IDLE versus RENDER; explicitly authorize each normal/invert/repeat
command and verify both physical address roles, frame bytes, all existing
phase/timing/transaction and supervision requirements, verified Idle and
operator visual acceptance. Compare against #103 and #88 controls; record
worst refill, minimum margin, handoff, late, scan latency and application
progress. Test stack high water and exact ELF memory placement including
APP stack, shared lock, atomics and HAL handler. No powered fault injection.
If any mode misses guard/margin or cannot establish ownership, reject it.
No promotion to public typed profile until #91; #86 extends to real
application/Wi-Fi and long endurance. No scope/analog/physical claims.

## Offline acceptance tooling

CI now runs synthetic positive/negative evidence tests and screens
critical symbol placement for each ELF (internal startup wait, HAL
level-4 handler and state, APP stack, shared storage and handshake
atomics; APP executor and pender for the scheduler variant). This is
not a reachable-call or stack-high-water proof. Archives record the
actual checked-out source commit/tree/parents and requested PR head
separately: GitHub's PR workflow normally builds the synthetic merge
commit, not the literal PR head. Preserve these files, lock and SHA256
with the capture. A run associated with a head is not by itself proof
of the flashed binary's identity.

Use one complete fresh boot log per mapping/placement/variant. From the
repository root, for example:

```sh
python3 docs/evidence/background/check_background.py bare.log --variant bare --mapping LowHigh --placement split
python3 docs/evidence/background/check_background.py embassy.log --variant embassy --mapping LowHigh --placement split
```

Record all eight panel-off combinations (two variants, two mappings,
two placements), compare matched clock-read maxima and APP progress,
and retain #103's separate runtime audit and qualification evidence.
No clock-gap threshold is inferred from synthetic tests. After explicit
powered authorization only, capture three commands (normal, invert,
normal repeat) using one workload (IDLE or RENDER) in one fresh boot:

```sh
python3 docs/evidence/background/check_background.py powered-render.log --variant powered --mapping LowHigh --placement split --load render
```

The parser requires ordered operation identities, alternating addresses,
unchanged frame bytes, Idle/Ready, progress, complete summaries and
event order. It screens the existing 58-frame/319-block shape,
positive margin, refill below 1911 us, late <=20 us and handoff <=250 us,
and zero in-row/settle transactions; these are screening criteria, not
permission to relax the transport's original guards. Logs with resets,
failures, dropped events, missing or inconsistent results are rejected.
Do not infer physical safety or optical quality from the parser. Attach
operator acceptance and same-build comparison, including the #88
single-core baseline and applicable #103 control. The powered candidate
has no Embassy support.
