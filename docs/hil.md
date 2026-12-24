# Offline HIL foundation (issue #110)
This initial host-only slice does **not** open USB, flash, reset, energize or
execute commands. It supports listing/planning and fail-closed screening of
the existing timestamped diagnostic capture format. Use Python 3.11+ (stdlib).
No downstream dependencies or firmware changes.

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

## Remaining live HIL gates

1. Introduce a versioned firmware/build identity handshake, expected case
   and operation nonce, verify exact artifact/source/lock identity before
   sending commands; preserve human-readable diagnostic output.
2. Develop the exclusive serial transport with bounded monotonic deadline,
   explicit port and operator-confirmed isolation. Fake serial tests must
   cover stale/fragmented output, disconnect and timeout. Capture raw output;
   stop on uncertainty, never auto-retry or reset. Flash/build remains
   separately explicit; no powered command belongs in the runner.
3. Add fixture-aware safe panel-off tests (PGOOD, Embassy, multicore after
   relevant branches land), explicit skip statuses, source/ELF/tool versions
   and no hardware action in ordinary CI. Verify actual device acceptance
   only with operator-confirmed isolation when the board is back online.
   Neither replay nor compilation qualifies physical behavior.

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
