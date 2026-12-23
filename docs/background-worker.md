# Experimental background display worker (#90)

Status: offline candidate, not qualified. Depends on #103 and PR #107.
Do not enable any powered operation until the selected mapping, startup,
HAL workaround and workload have passed #103 and the operator explicitly
authorizes a new exact-build validation. No default changes.

## Execution choice

Start with two bare-metal core-local loops, no RTOS or second executor.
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

## Builds and staged evidence

Panel-off build, after #103 startup/mapping gate and explicit permission
to flash the experimental image:

```sh
cargo +esp build --release --example background_demo --features background-experimental --target xtensa-esp32-none-elf -Zbuild-std=core
```

Record exact source/lock/ELF hashes and serial logs. Select one per boot:
INIT EVENODD SAME, INIT EVENODD SPLIT, INIT LOWHIGH SAME, INIT LOWHIGH SPLIT.
Require preflight Idle, memory handoff pass and PANEL-OFF cross-core queue/cancel pass.
Reset between selections. This does not substitute for #103 memory, IRQ,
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
