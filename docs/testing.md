# Testing and hardware validation

## Verification levels

| Level | Evidence | Proves |
| --- | --- | --- |
| Host tests | `cargo test` and diagnostics-feature run | Pure image/waveform/cadence, DMA poll/watchdog, power-state and failure-path logic |
| Target compilation | ESP32 library and release demo builds | Feature/ABI/register code compiles and links |
| Routed logic-only | Diagnostics `ARM LOGIC NORMAL/INVERT` | Pad levels, CKV handover, LUT4 row stream counts/margins with bias/OE/SPV inactive |
| Powered refresh | Ordinary or diagnostics `ARM REFRESH ...` | Digital power-up, scan, verified shutdown and optical output |
| Physical measurements | Scope/logic analyzer/rail meter (not available) | Actual pulse timing, setup/hold and analog rails |

Host and digital checks do not establish physical timing, rail voltage or
optical quality. Hardware runs require separate operator authorization after
the earlier stage and a fresh isolation/boot; stop on any fault, unexpected
margin/timing or visual anomaly. IRQ-shadow host fault injection and target
compilation do not validate GPIO34/JP6 pull-up continuity, interrupt latency,
DMA coexistence or fault containment on hardware; see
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
```

Host coverage includes exhaustive waveform/encoder mapping, independent
packer/lane histogram on the native chart, framebuffer layout and drawing,
53-frame plan, pacing/launch-window/progress-watchdog contracts, DMA poll
bounds, power inspection/ramp/standby/discharge/recovery failure injection,
explicit refresh/session/end-session failure paths, SPV transaction order and
configuration-failure injection, chart coverage/inversion, and the expander
owner/supervision matrix: desired/confirmed/observed invalidation, masked
updates preserving unrelated bits, transaction-boundary I2C/event/POR
injection, status/input ACK races, arm-before-OE/disarm-before-shutdown
lifecycle and repeated sessions, and baseline versus cached SPV candidates
(concurrent overwrite and boundary coverage comparison). Current host count:
143 library + 8 integration tests (151 per feature run).

## Device procedure (exact ELF)

1. Record source commit, clean archive of the release ELF/Cargo.lock and tool
   versions; confirm flash backup and ROM recovery. Diagnose `arm`/panel power
   isolation and stop conditions before flashing.
2. Flash the diagnostics build for logic checks. Boot must print
   `Initialize: Ok(()); state=Idle`, 4 MiB PSRAM Normal 40 MHz single-core,
   and both 460,800-byte PSRAM probes with `APP=false`. No command at boot.
3. From Idle, send `STATUS`, then exactly one `ARM LOGIC NORMAL` on a fresh
   boot. Require `Logic check: Ok(...)`, masks `idle=0x02`, `begin=0x02`,
   `vertical=0x0a`, `handover=0x0a`, `rows=0x02`, `second_begin=0x02`,
   30 blocks, positive refill/late/margin/handoff values, terminal
   `state=Faulted`, and no bias/OE/SPV request. Reset for a separate fresh
   boot and run `ARM LOGIC INVERT` with the same checks. A logic failure is
   terminal; stop and inspect.
4. For powered validation, boot fresh and confirm `STATUS: Idle`. On the
   diagnostics ELF, send `ARM PROFILED NORMAL`, then `ARM PROFILED INVERT`,
   then `ARM PROFILED NORMAL` again on the same boot with `STATUS` Idle
   between commands. On the ordinary ELF, send `ARM REFRESH NORMAL` then
   `ARM REFRESH INVERT`. Require `Refresh: Ok`, `Digital shutdown verified`,
   `Refresh complete; board Idle`, no reset/fault, and unchanged benign
   scheduling margins. Check the visible chart and inverse; record timings,
   frame groups, margins and shutdown.
5. On any failure/uncertain shutdown, stop, retain the primary/cleanup log,
   attempt `RECOVER` only if safe, and do not retry the powered command
   without a fresh reset/boot and authorization.

## Current evidence

Exact consolidated source `a7e70e3`, diagnostics ELF `c8abecdb…`, ordinary
ELF `65903e4e…`: fresh-boot normal/invert logic checks passed (Ok/Faulted,
all masks, 30 blocks, max refill 1,609 us, min margin 251/252 us, max late
1 us, max handoff 176 us, 677.5 ms); three powered refreshes on one boot
without reset returned Ok/verified shutdown/Idle in 2,513,064 / 2,513,044 /
2,513,046 us (scan 1,727.8 ms, shutdown 699.7 ms, max refill 1,597 us, min
margin 248 us, max late 1 us, max handoff 180 us). Ordinary demo
normal/invert returned 2,509,276 / 2,509,221 us. Operator visual confirmation
of these final outputs is pending. Logs and build identities:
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
[device evidence](evidence/pgood-irq/README.md). Controlled GPIO34/PMIC INT
pulse capture, ISR-to-flag/flag-to-stop latency, ACK-race/POR/fault
containment on hardware and interrupt/DMA coexistence still require a
detached logic-only/safe fixture and separate authorization/evidence; no
powered-panel fault injection or check-frequency reduction is authorized.
Failure evidence carries line CCOUNT timestamps (`first_edge_cycles`,
`observed_cycles`); convert with the recorded CPU clock. Record exact
source/ELF/lock hashes and stop on any event/uncertainty.

## Limitations and gates

No oscilloscope or logic analyzer is available; digital PGOOD/PMIC and
expander checks are not analog rail or pulse-width measurements. The ED052TC4
XSTL hold upper bound remains unresolved ([panel timing](panel-timing.md)).
The 30 s watchdog is not fed inside refresh, but timeout/reset behavior under
bias is unverified. Temperature range, endurance, repeated boots,
Wi-Fi/interrupt coexistence and deep-sleep behavior remain open. Do not claim
release or electrical qualification from these checks.
