# Offline HIL development (issue #110)
The host tool still does **not** open USB, flash, reset, energize or execute
commands on a real device. It supports listing/planning, fail-closed replay of
existing diagnostic captures, and a bounded session core exercised with a fake
serial transport. Use Python 3.11+ (stdlib). Normal BSP/demo features are
unchanged; the versioned session is opt-in in the diagnostics demo only.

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

Compile the new example configuration independently; do not flash as part of
these instructions. Use the reviewed clean source tree and record the
toolchain version. Build ID is unique for each build invocation, not the
operation nonce. Archive the resulting ELF, Cargo.lock, build command and
manifest outside the checkout:

```sh
test -z "$(git status --porcelain)" || exit 1
source_sha=$(git rev-parse HEAD)
lock_sha=$(sha256sum Cargo.lock | cut -d ' ' -f1)
build_id=$(python3 -c 'import secrets; print(secrets.token_hex(16))')
rustc +esp -Vv
cargo +esp -V
INKPLATE_HIL_SOURCE="$source_sha" INKPLATE_HIL_LOCK="$lock_sha" \
  INKPLATE_HIL_BUILD="$build_id" cargo +esp build --locked --release \
  --example demo --features hil --target xtensa-esp32-none-elf -Zbuild-std=core
python3 tools/hil/hil.py manifest --source "$source_sha" --lock Cargo.lock \
  --elf target/xtensa-esp32-none-elf/release/examples/demo --build-id "$build_id"
```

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

- Host: `HIL IDENT logic-normal <nonce>` (or `logic-invert`).
- Firmware: `HIL/1 READY <case> <nonce> <source> <lock> <build> Idle`.
- Only after exact identity, case, nonce and state match, host sends
  `HIL RUN <case> <nonce>`. Firmware requires the same case/nonce as its
  single-use pending challenge within two seconds; any invalid/intervening
  command clears it. The host also bounds identity/operation transmission
  to two seconds, inside the overall session deadline.
- Firmware announces `HIL/1 BEGIN <case> <nonce>`, executes the existing
  logic-only check, prints its unchanged human report/terminal marker and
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
compiles the opt-in configuration; **no live serial adapter/CLI is exposed**.
Do not attempt to open a USB port using this code before the next gate.

## Remaining live HIL gates

1. Implement/qualify the exclusive serial-port adapter, explicit port and
   operator-confirmed physical isolation, with bounded I/O and evidence
   capture. ESP32 USB-UART DTR/RTS/open/close can affect reset/boot straps:
   no automatic reset, flush/retry or re-open; qualify control-line behavior
   and obtain a fresh operator-authorized boot after capture is attached.
   Flash/build remains separately explicit; no powered command belongs in
   the runner.
2. Expose a live CLI only through that adapter with explicit operator
   confirmation. Exercise actual firmware/serial integration when the
   device returns; neither host session tests nor target compilation is
   device acceptance.
3. Add fixture-aware safe panel-off tests (PGOOD, Embassy, multicore after
   relevant branches land), explicit skip statuses, source/ELF/tool versions
   and no hardware action in ordinary CI. Verify actual device acceptance
   only with operator-confirmed isolation when the board is back online.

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
