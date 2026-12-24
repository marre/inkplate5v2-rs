# Crash diagnostics: offline first (#112)

## Decision

**Go for offline symbolization of explicitly selected PCs. No-go for an
in-panic stack walker or logger on the currently qualified firmware.** This
slice does not capture PCs on target, install a panic/exception handler, change
the BSP/ELF, or authorize a hardware experiment.

### Current ownership

- The ordinary [demo](../../../examples/demo.rs), [Embassy demo](../../../examples/embassy_demo.rs),
  and [async demo](../../../examples/embassy_async_demo.rs) own application panic
  handlers. The current policy is to spin without doing I2C, GPIO or panel
  operations; RTC WDT supplies independent reset supervision after setup.
  Early startup before the watchdog is configured is a distinct case.
- The HAL retains TIMG0/LACT and TIMG1 WDT + level-4 interruption for the
  dual-core cache-livelock workaround. Embassy owns its runtime resources.
  Replacing the default panic handler or suppressing watchdogs is not a
  diagnostics feature. Reset does not establish panel shutdown. See
  [architecture](../../architecture.md), [testing](../../testing.md) and
  [ESP32 guidelines](../../esp32-guidelines.md).
- #109/#111's optional defmt/esp-log path serves ordinary diagnostics.
  A panic can happen during logger/serial locking, cache or stack corruption.
  A formatting trait is not a panic-safe transport. Never acquire that logger
  or blocking UART on a compromised path.

### esp-backtrace evaluation

The [esp-hal-v1.3.0 source tag's esp-backtrace manifest](https://github.com/esp-rs/esp-hal/blob/esp-hal-v1.3.0/esp-backtrace/Cargo.toml)
lists version 0.21.0, Rust 1.100, MIT OR Apache-2.0, the classic ESP32 chip feature,
and output choices including log-04 and defmt. It is the candidate matching our
release line, **not a dependency proven by a target build**. No third-party
source is copied, no dependency added. Verify published version, resolved
feature graph and license/lock on an actual opt-in build before adopting.

The [standalone API and panic path](https://github.com/esp-rs/esp-hal/blob/esp-hal-v1.3.0/esp-backtrace/src/lib.rs)
have a bounded heapless frame list, a standalone capture method, and an
optional global handler. The handler prints through the selected frontend
and may run hooks or halt cores. Neither hooks nor a frame-count cap ensure
that compromised-stack reads, logging, instruction fetch, or core halting
are safe. A hook is not a replacement for our containment policy.

In the [Xtensa implementation](https://github.com/esp-rs/esp-hal/blob/esp-hal-v1.3.0/esp-backtrace/src/xtensa.rs)
the initial pointer is recovered using register-window spill/stack access, and
the walker performs reads below each frame pointer. The range check protects
the broad DRAM domain, not the actual current task stack, its alignment,
full read extent, or monotonic progress. This is not sufficient evidence for
bounded safe reads following stack corruption. The output count limits
addresses, not the hardware consequences of a bad read. Do not copy or
call this walker from the production panic path, and do not install the
global handler merely to gain the pre-backtrace hook.

### Offline utility

Keep the original UART capture, exact linked debug ELF, source SHA,
Cargo.lock/hash, build flags/tool versions and independently recorded ELF
SHA-256 together. Use trusted local input, no automatic extraction of
arbitrary hex from the log (addresses could be stack pointers or unrelated
registers). Given explicit instruction PCs with known semantics:

```sh
python3 docs/evidence/crash/symbolize.py \
  --elf /path/to/archived-demo.elf \
  --sha256 <recorded-64-hex-SHA256> \
  --addr2line xtensa-esp32-elf-addr2line \
  0x40080000 0x40081000
```

The example PCs are placeholders. The input expects normalized Xtensa
instruction PCs, not raw window-coded return addresses; the esp-backtrace
frame API already applies its own return-address adjustment. Do not adjust
again. If unsure, preserve the raw value with a label and identify semantics
before use. The utility checks format/count, executable header and exact
hash, invokes local addr2line with an argument list and per-frame timeout,
and keeps raw symbolization including inline frames/unknowns. Code-domain
checking does not prove that the PC is a valid instruction or a genuine
stack frame; ROM/stripped addresses can remain unknown. Use only a stable
archived file and trusted toolchain. This provides no crash-capture evidence,
physical safety evidence or guarantee of root cause.

Run the synthetic host contract tests (no connected device, no actual
Xtensa binary required):
```sh
python3 -m unittest discover -s docs/evidence/crash -p 'test_*.py'
```

### Subsequent gates

1. Preserve existing spin/watchdog and inert startup. Investigate minimal
   capture of architectural registers (e.g. known context in a HAL-owned
   exception path), exact ownership and layout, before any stack traversal.
   Unknown stack bounds or cache state must lead to no capture, not a
   speculative fallback. Evaluate internal-memory code/data placement,
   reentrancy, fixed output limits and no locks/UART waits; retain raw
   evidence only if reset retention/integrity can be established. Do not
   introduce a flash write, panic-time panel operation, or global handler.
2. Keep any later capture opt-in and application-owned. Verify exact
   ordinary and Embassy target links and feature graph, then qualified
   multicore separately. Audit linked handlers, stack/IRAM/SRAM sizes and
   RTC WDT ownership; avoid changes to #111's logging implementation.
3. Actual panic/exception and watchdog trials are separately authorized,
   isolated panel-off checks: malformed/unavailable stack and logger cases,
   bounded failure, exact-symbol output and inert reboot. Never induce
   a deliberate fault under panel bias. Reuse #110's fail-closed runner
   only after its own qualification. No hardware run is authorized by this
   document; do not close #112 on this offline prototype alone.
