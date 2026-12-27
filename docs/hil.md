# Panel-off HIL (#110)

The offline replay CLI never accesses hardware. The separate Linux live
CLI is opt-in and awaits coordinated device qualification. Both use the
same evidence checks. Only the diagnostic demo with feature `hil` supports
nonce-bound sessions.

```sh
python3 tools/hil/hil.py list
python3 tools/hil/hil.py plan logic-normal
python3 tools/hil/hil.py replay logic-normal docs/evidence/async-display/device-logic-normal.log
python3 tools/hil/hil.py replay logic-invert docs/evidence/async-display/device-logic-invert.log
python3 -m unittest discover -s tools/hil -p 'test_*.py'
```

Replay expects one complete leading ROM-reset preamble, one diagnostics
banner, supervision selection, Idle initialization, 4 MiB Normal single-core
PSRAM and both probes, a timestamped or plain exact host command marker
(`>>> ARM LOGIC NORMAL` / `>>> ARM LOGIC INVERT`), the exact report fields and
terminal Faulted/reset-required marker. Trailing boot/reset even without a
second application banner, incomplete lines, bad timing, unknown armed
commands and missing reports fail. The capture records the expected terminal
Faulted after the logic diagnostic: **not** permission to reset or rearm.
This screen is not proof of actual electrical cleanup or device identity.

An optional provenance manifest hashes an existing ELF and lock and verifies
a clean checkout matches the supplied source SHA:
```sh
python3 tools/hil/hil.py manifest --source "$(git rev-parse HEAD)" --elf /path/to/demo.elf --lock Cargo.lock
```
Hashes attest the supplied files, not their linkage or the running image.
Do not treat matching a transcript as evidence of which ELF was flashed.

## Opt-in HIL/1 build and session contract (offline)

Use build.py below for a clean, locked build.

Record/inspect the exact ELF hash separately from the firmware's metadata.
The firmware embeds the provided source SHA, lock digest and build ID; it
cannot know its own final ELF digest. A matched nonce and build label on an
otherwise trusted firmware/USB path bind this session to the recorded build
metadata, **not** cryptographic attestation of the flashed image. Re-hash
the archived ELF and lock before accepting the manifest; do not reuse build
IDs or pass arbitrary metadata for an unrelated image. No attestation or
hardware-validation claim follows from these checks.

The `hil` feature includes diagnostics and changes only the demo's private
command handling. Missing/malformed build metadata disables HIL/1; existing
human commands are preserved. After successful startup/probes and the
existing command prompt, opt-in firmware announces `HIL/1 AVAILABLE`.
The session core requires a complete power-on boot, supported IRQ/POLLED
mode, Idle, expected PSRAM and watchdog evidence, and explicit operator
confirmation of isolation, fresh boot and exclusive serial access **before**
reading or sending anything. It uses a fresh 128-bit operation nonce:

- Host: `HIL IDENT logic-normal <nonce>` (or `logic-invert`, `pgood-fixture`).
- Firmware: `HIL/1 READY <case> <nonce> <source> <lock> <build> Idle`.
- Only after exact identity, case, nonce and state match, host sends
  `HIL RUN <case> <nonce>`. Firmware requires the same case/nonce as its
  single-use pending challenge within two seconds; any invalid/intervening
  command clears it. The host also bounds identity/operation transmission
  to two seconds, inside the overall session deadline.
- Firmware announces `HIL/1 BEGIN <case> <nonce>`, executes the existing
  logic or fixture check, prints its unchanged human report/terminal marker and
  `HIL/1 END <case> <nonce> OK` (or ERROR). The host checks both structured
  markers and the established report thresholds. Success is terminal Faulted
  with the existing logic-check cleanup contract, never permission to reset.
- Strict incremental framing, one 10 s monotonic budget including writes,
  and a bounded 250 ms quiet observation window screen immediate trailing
  reset/partial output. Any mismatch, partial write, disconnect, malformed
  evidence or timeout stops; the session never retries. Raw RX and attempted
  TX are retained separately even on errors. Later resets remain possible.

The `run_session` core takes an explicit transport with bounded read/write
operations, a manifest and independently rehashed files, two confirmation
flags, and separate raw binary RX/TX streams. Fake transport tests exercise
the real archived report fields under fragmented input, bad identity,
case/nonce mismatch, stale boot, resets, missing cleanup evidence, timeout,
disconnect and partial write. Host CI executes the suite, and ESP32 CI
compiles the opt-in configuration.

## Linux USB acceptance (pending hardware)

Python 3.11+ standard library, Linux ttyUSB, stable device path preferred.
Use the [development environment](development.md) and espflash 4.7.0.
No hardware action is part of CI. Run from a clean checkout with no profile
overrides and archive outside the checkout. The root lock may be untracked.
The builder creates it if missing, builds once in a unique target directory,
records the exact command, compiler, Cargo, source, lock, ELF and build ID.
Retain the entire archive including manifest for all subsequent invocations.

```bash
python3 tools/hil/live.py list
python3 tools/hil/live.py plan --filter logic --mode POLLED
python3 tools/hil/live.py run --dry-run --fixture-confirmed
python3 tools/hil/live.py flash --dry-run
python3 tools/hil/build.py ../hil-build
```

**Stop here without coordinated device access.** Review the exact build
and [testing gates](testing.md). Verify backup and recovery, board identity,
safe panel isolation, external power state and absence of other users,
monitors or auto-probers. First qualify USB open/close, DTR/RTS, disconnect
and manual reset behavior separately with the panel isolated. The kernel
can change lines on open. The runner requests no modem-line changes, disables
HUPCL, uses a Linux per-device abstract socket across run and flash, and
takes flock and TIOCEXCL for serial sessions. These cannot evict other
open handles. espflash owns its own connection. Never proceed on a shared
or unqualified port. Keep the USB bridge connected across manual boots.

### Separate factory write

Only for an already provisioned, plaintext 4 MiB classic ESP32. Verify
JEDEC capacity, board and current table independently, then supply a fresh
3072-byte read at 0x8000 from that same unit as `table.bin`. The tool
checks the reviewed CSV and exact binary hashes. It cannot bind an old
dump to a device. Reject stale captures or unknown layouts. Never install
a new table through HIL. See [settings](../apps/config-storage/README.md).
Manually enter ROM download mode under separate authorization. Replace
the placeholder with the verified stable USB link. Each output must be new.

```bash
port=/dev/serial/by-id/REPLACE
art=(--manifest ../hil-build/manifest.json --elf ../hil-build/demo.elf --lock ../hil-build/Cargo.lock)
python3 tools/hil/live.py flash "${art[@]}" --port "$port" --isolated-exclusive \
  --table table.bin --authorize-factory-write --out ../write
```

This saves an unmerged image, checks the 0x3ee000 limit, then makes one
espflash write-bin invocation at 0x10000 with before/after reset disabled.
No monitor or follow-on session. Inspect espflash.log, command and hash.
Independently verify image readback, settings and table preservation before
acceptance. A write command exit alone does not establish running identity.

### Session matrix

Only after a separate inspection and authorization for each stage, run
these invocations individually. Never pipe confirmations or chain them.

```bash
python3 tools/hil/live.py run "${art[@]}" --port "$port" --isolated-exclusive --out ../irq
python3 tools/hil/live.py run "${art[@]}" --port "$port" --isolated-exclusive --mode POLLED --filter logic --out ../polled
python3 tools/hil/live.py run "${art[@]}" --port "$port" --isolated-exclusive --filter pgood --fixture-confirmed --out ../fixture
```

- Each selected case requires its own inspected safe setup. Type BOOT,
  wait for capture readiness, then manually initiate one fresh POWERON_RESET
  boot immediately. The 10 s budget includes boot. Unsolicited pending data
  stops the run. IRQ uses the boot default. POLLED sends INIT POLLED only
  during mode selection. Both verify reported mode before challenge.
- Every case checks watchdog, Idle and both PSRAM probes. Logic NORMAL and
  INVERT reuse the exact masks, 30 blocks and timing limits (0 < refill < 1911 µs, margin > 0, late ≤ 20 µs, handoff ≤ 250 µs). PGOOD is
  skipped unless the operator confirms the [P1.7 setup](pgood-supervision.md).
  IRQ only. Require both status/input/ack sequences, retained sticky events,
  high/sticky disarm, transport abort, observation, restoration and cleanup.
  No claim of asynchronous mid-DMA stimulus. Embassy and multicore binaries
  lack this challenge protocol and are excluded from live execution.
- Archive results.json, each raw .rx and attempted .tx, ELF, lock and manual
  setup notes. Verify each nonce, terminal Faulted and quiet window. Skipped
  and planned entries are unexecuted. Check failure paths first with the
  fake transport and pseudo-terminal suite. On any failure or unexpected
  output keep isolation, stop and inspect logs and physical state. Never
  automatically reconnect, reset, retry or recover. Neither a watchdog nor
  a successful digital report proves analog discharge or optical quality.

## #86 primary application regression plan (not execution authorization)
- Using one pinned, separately reviewed ELF, record source/lock/ELF hashes,
  toolchain, board/resource settings and initial inert/Idle boot.
- First qualify panel-off boot and diagnostics using this runner once live
  identity and transport gates above pass. Add a disconnected/fixture-safe
  application lifecycle mock for wake -> Wi-Fi fetch success/failure -> radio
  quiesced -> rendering -> verified shutdown -> sleep eligibility. A failed
  fetch/quiesce or uncertain shutdown inhibits refresh/sleep respectively;
  no implicit retries.
- Separately authorized per-stage device work: use the existing blocking
  and Embassy single-core baselines; fetch while display inactive, quiesce
  Wi-Fi and relevant tasks, draw, refresh, verify digital shutdown/Idle,
  release owned resources and enter deep sleep. Record timings, producer
  margin, watchdog reasons, frames, stack/PSRAM ownership and wake/reset
  identity; repeat normal/invert and representative real images across
  repeated boot/wake cycles. Stop at unexpected reset, timing, faults,
  optical anomalies or uncertain shutdown. Record missing physical
  measurement capabilities explicitly.
- Concurrent radio during scan is optional; defer until #103/#90 and
  coexistence gates support it. Deep sleep is a distinct qualification,
  never evidence of rail discharge. No powered tests automated here.
