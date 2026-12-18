# Detached grayscale cycle qualification

2026-12-18, source [e8d62e3561e6b26faa249978e68582fde6370b98](https://github.com/marre/inkplate5v2-rs/commit/e8d62e3561e6b26faa249978e68582fde6370b98).
Original build and host record. See failed device attempt below. No
standing authorization. Reproduce in a clean checkout of that source with the
[archived resolution](Cargo.lock) copied to the repository root.
Its SHA-256 is `9acbab9af504ac65c40d8fc0faed70e124daeb8f7cf5e818a87f7a198b147c40`,
different from the #73 evidence. HAL remains 7d89def, PAC 24c4ff8.
Do not attribute cross-build timing changes to the scheduler alone.

```sh
cargo +stable fmt --check
cargo +stable clippy --all-targets -- -D warnings
cargo +stable test
cargo +stable test --lib --tests --features transport-profile,lean-transport
. ~/export-esp.sh
cargo +esp check --lib --features esp32 --target xtensa-esp32-none-elf -Zbuild-std=core
cargo +esp build --release --example demo --features explicit-input-controls,explicit-normal-control --target xtensa-esp32-none-elf -Zbuild-std=core
sha256sum target/xtensa-esp32-none-elf/release/examples/demo Cargo.lock
size -A target/xtensa-esp32-none-elf/release/examples/demo
```

Local stable 1.100.1 (20ddd0171), esp 1.100.0-nightly (860c29730).
Format, Clippy, 179 default tests, 184 profiled tests, ESP32 library
check and release link passed. Existing manifest unused dependency and
profile dead-code warnings remain. 40 MHz ELF SHA-256
`58f0ce6035e19df815f8ee84d81bedbbb5fe1cb8c40939190f9cb9ce47ef3637`.
The linked demo includes experiments outside this command. Static .data
1960 B, .bss 141040 B, .rwtext 8648 B. CPU0 stack reservation 53584 B
(0x3ffd2eb0 to 0x3ffe0000), **high-water unknown**. DMA uses two
36864-byte slots and 3560 bytes shared filler in the existing 98304-byte
arena plus 720 twelve-byte descriptors. One 2048-byte positioned LUT.
No new full-frame DMA copy. Demo freezes a copy in PSRAM as before.

## Procedure and stop conditions

Follow [staged testing](../../testing.md) and obtain separate operator
authorization even for detached device work. Confirm board, jumpers,
recovery backup, watchdog and exact ELF. On fresh boot require APP=false,
Normal F80mS40m, both probe generations and initialized Idle. Send
`DETACHED CYCLE` once. All isolated benchmark fields are unused. Require
Ok, cycle.frames=58, blocks=319 (49 + 9 × 30), strictly positive minimum
margin, no timing/control/descriptor failure, final Faulted by design.
Record the complete serial transcript, date/operator, chip revision,
reset cause, clocks, firmware and lock hashes, tool versions, minimum
margin, maximum fill, handoff and lateness, both duration ranges and total.
A second invocation without reset must be rejected. Never automatically
retry on a fault. Keep all resources until verified containment.

The detached command samples inactive controls around each frame and
session. It never routes pads or requests power. Vertical waits and
settle execute, SPV and CKV start edges are virtual. Sleeping PG is
unqualified. Digital snapshots cannot exclude transients between reads.
The native-chart host oracle checks every pair, including odd-pixel
features. Per frame expect 241920 CL rises, 230400 with SPH low, 720 SPH
pulses, 720 row CKV pulses and 720 LE rises. Across all row streams
expect 14031360 CL, 13363200 gated, 41760 each SPH/CKV/LE. CL rises
with D0 through D7 high respectively should total
5753300, 5681476, 5654745, 5661765, 5753470, 5681510, 5654625, 5661741.
The histogram counts each nonzero image drive at lane
2 × (x mod 4) + drive − 1, plus cleaning and park. A real vertical
start adds four CKV pulses per frame (41992 total CKV), one SPV low per
frame, with the last CKV rise shared with row zero.

## Remaining stages, not commands in this ELF

* Repeat clean detached boots before any routing. Require controlled
  cold and warm runs with inverse and changing PSRAM patterns, separately
  built and hashed. Instrument stack watermark with interrupts and worst
  cleanup paths. Measure at and across 2^32 µs uptime and through a
  multi-hour soak. Sustained same-boot sessions need a reviewed owner
  retaining all storage across verified stops. Never clear CLAIMED.
* First establish pad idle through reset, FIFO prime and stop with the
  [uniform procedure](../../uniform-logic-qualification.md). A new routed
  build must verify awake logic, gate, PGOOD pull, PG=0, ENABLE=0x20,
  and inactive OE, PWRUP and VCOM before/after each frame. Keep GMODE
  and SPV inactive for row-only tests. Separate vertical authorization
  and supervisor required before SPV transitions. Verify ordered recovery,
  physical GPIO0 release and final digital shutdown. Stop on any mismatch.
* Start with asymmetric 1/2 rows, then 24/48/720. Repeat identical inputs
  rotating PCNT lanes, retaining CL and SPH references. Count CKV and
  LE independently. Compare each block, full frame and session. A 24-row
  block has 8064 clocks, below signed saturation. For long uniform chains
  use #71's exact accumulator with its gap rejection. Snapshot before
  start, between blocks and after stop. Reject extra edges or ambiguous
  wraps. Sample GPIO levels and register progress during filler, inspect
  final EOF address, error bits, TX idle and stopped state. Separate
  GPIO0 pull-up release from scan counts. SPV is on the expander, so
  verify latch and input around transitions. No direct PCNT route.
* On host and detached fixtures inject late refill, premature idle,
  missing EOF, descriptor failure, stopped clock, stuck TX, control loss,
  I2C failure and cleanup failure. Confirm first error plus cleanup,
  no next launch and no return of pending storage. Never fabricate bad DMA
  addresses or inject faults on powered glass. Host budget and poll tests
  cover individual predicates, not live integrated fault injection.

PCNT cannot prove pulse widths, data order from equal totals, pad skew,
setup/hold, FIFO drain timing, analog rails or exposure. No scope or
analyzer is available. The [timing gates](../../panel-timing.md) remain.

## First detached device attempt, failed

2026-12-18 20:43 UTC. Operator confirmed Inkplate 5 Gen 2, jumpers,
backup and ROM recovery and authorized only the above 40 MHz detached
test. Exact PCB/panel revision not independently recorded. Codex used
espflash 4.7.0 after SHA-256 verification of the archived source build
above. ESP32 v3.1, 40 MHz crystal, 4 MB flash. [Serial record](e8d62e3-normal40.log)
omits MAC and flash progress and normalizes line endings.

```sh
espflash flash --port /dev/ttyUSB0 --baud 115200 --monitor --log-format serial /tmp/inkplate-e8d62e3/demo
```

Initialization and both Normal 40 MHz APP-off probes passed. One
DETACHED CYCLE advanced past all 48 cleaning chains and failed on frame
48, block 0 at the first overlapped refill check. UnexpectedEnd at
1826 µs from link start, 85 µs before nominal block duration. This
includes startup and observation overhead. No per-frame durations
survived the failure. No image frame or park completed.

The guard rejects either total EOF or TX_IDLE. The original build did
not separately log the triggering bits. **After stop request**, raw
0x82a, state 1, total EOF false and TX_IDLE true are insufficient to
reconstruct the earlier state. Both stop attempts reported DmaUnconfirmed,
dma_pending=true. Standby postflight passed, suppression succeeded and
the final expander snapshot showed inactive controls. Awake discharge
sampling rejected UntrustedControl, so no verified rail shutdown claim.
Left Faulted with storage retained. No retry, routing, bias or OE.

Next detached diagnostic retains the original guard and captures raw
status, TX state, CONF, current and EOF descriptor address after launch
and at a refill failure before issuing stop. Register reads are sequential.
A stale EOF address alone proves nothing. Compare TX_START, DMA progress
and elapsed time against the last descriptor. Do not ignore early idle
or infer successful output from moving descriptors. See pinned HAL
[parallel TX reset/start](https://github.com/esp-rs/esp-hal/blob/7d89defe15b838fd0171f168c84c5d684748b65a/esp-hal/src/i2s/parallel.rs#L668-L716).
Require operator isolation and a fresh authorized preflight before
another attempt. No hardware evidence for the diagnostic change yet.

Interpret raw bit 16 (total EOF), bit 14 (descriptor error), STATE
bit 0 (TX_IDLE), and OUTLINK_DSCR (current descriptor) per classic
[ESP32 TRM chapter 22](https://documentation.espressif.com/esp32_technical_reference_manual_en.pdf#page=442)
pp. 434, 442 and 449 and esp32 PAC 24c4ff8. These are the same
read-only observations used by the uniform probe. No FIFO data reads,
interrupt acknowledgements or new writes are needed for capture.

## Diagnostic attempt after operator isolation, failed

2026-12-18 20:48 UTC. Operator confirmed all supplies isolated and USB
reconnected, and authorized one fresh detached diagnostic only. Same
confirmed board setup, espflash and toolchains. Source
`4993fa65507c99fa126b5d0098c8ca042caa0bf7`, archived lockfile, release
command above with --locked, 40 MHz ELF SHA-256
`556104249fb67af4f13b2cf8aa2e92778d3e16aedd8102c694e9164969907918`.
[Serial record](4993fa6-normal40.log) normalized as above.

```sh
espflash flash --port /dev/serial/by-id/usb-1a86_USB_Serial-if00-port0 --baud 115200 --monitor --log-format serial /tmp/inkplate-4993fa6/demo
```

Boot, Idle and two PSRAM probes passed. DETACHED CYCLE reached frame
48, block 0. Link to TX start 9 µs. Refill 1747 µs. Check at 1796 µs
from link, 115 µs before nominal block duration. Both stop attempts again
reported DmaUnconfirmed. Standby postflight passed, suppression succeeded,
discharge returned UntrustedControl. Left Faulted, no retry, no routing,
bias or OE. Do not reuse storage. Require operator isolation before any
new attempt.

| Observation | At launch | After refill, before stop |
| --- | --- | --- |
| INT_RAW | 0x2a | 0x82a |
| TX_IDLE | 0 | 1 |
| CONF | 0xc310 | 0xc310 |
| Current descriptor | 0x3ffb8a00 (2) | 0x3ffb8c1c (47) |
| EOF address | 0x3ffbab9c (719) | 0x3ffbab9c (719) |

ELF symbol DESCRIPTORS at 0x3ffb89e8, stride 12. The EOF address still
matched the preceding uniform chain. Current descriptor 47 is the last
filler, not evidence that it drained. TX went idle without observed
total EOF while TX_START remained set. This rules out the elapsed-time
guard as the trigger. Sequential snapshots cannot distinguish transient
starvation, transmitter behavior in LCD mode or a stalled final transfer.
The earlier #73 benchmark counted only simultaneous EOF **and** idle,
so its zero idle-after-refill count cannot exclude this failure.
Do not promote the chain or weaken the guard. Before routing, isolate
whether idle also occurs with identical descriptor traffic and the
producer inactive. Observe current descriptor and status through a
detached prefilled block. Require separate authorization and stop at
the first unexpected state.

## Detached first-block control protocol

This control is a separate stage after supply isolation, explicit operator
authorization, local build review and the same fresh boot checks. Use only
`DETACHED PREFILL` once. Never send an ARM command. Expect the same 48
cleaning frames and the same 48 descriptors for the first 24 image rows
as DETACHED CYCLE. Omit only the overlapping next-slot producer and
replace it with bounded status sampling through at least 1826 µs from
link start. Polling alters bus traffic and observation frequency, so a
difference is evidence for further investigation, not proof of causality.
Keep all early-idle, EOF, deadline, descriptor, stop and standby checks.

An accepted control must report Ok, frames=48, blocks=49,
prefill_complete_us=Some(1910..=2161), no refills, Faulted lockout.
The zero image range and margin denote no complete image and no producer
measurement. Never interpret this result as a completed refresh. A fault
terminates the attempt immediately. Save the complete transcript and
build identity. Do not retry or apply power. If the same idle failure
occurs, overlapping PSRAM work is not necessary to reproduce it. If it
passes, investigate concurrent traffic and sampling sensitivity without
changing the success predicate.

## Prefilled first-block control, failed

2026-12-18 20:54 UTC. After the preceding failure the operator confirmed
all supplies disconnected and USB reconnected for one detached control.
Same Inkplate 5 Gen 2 setup and toolchains as above. Source
`9005fadcc426ec20f0ae7a676c74af0309bc7b9b`, archived lockfile, release
command above with --locked, 40 MHz ELF SHA-256
`6d096a5c4bf16cb7b311e58550195354e3dd7dfb003e2a0027eb18a2bc4416be`.
[Serial record](9005fad-normal40.log) normalized as above.

```sh
espflash flash --port /dev/serial/by-id/usb-1a86_USB_Serial-if00-port0 --baud 115200 --monitor --log-format serial target/xtensa-esp32-none-elf/release/examples/demo
```

Initialization and both APP-off Normal PSRAM probes passed. One
DETACHED PREFILL reached frame 48 block 0 after the 48 uniform cleaning
chains. TX start was observed 15 µs from link start. No refill ran.
UnexpectedEnd at 59 µs from link start, about 44 µs after the TX stamp.
This timestamps detection, not a physical edge or the first idle instant.

| Observation | At launch | At rejection before stop |
| --- | --- | --- |
| INT_RAW | 0x2a | 0x82a |
| TX_IDLE | 0 | 1 |
| CONF | 0xc310 | 0xc310 |
| Current descriptor | 0x3ffb8a00 (2) | 0x3ffb8a0c (3) |
| EOF address | 0x3ffbab9c (719) | 0x3ffbab9c (719) |

ELF descriptor base 0x3ffb89e8, stride 12. Expected EOF address
0x3ffb8c1c (47). OUT_DONE was set, total EOF and descriptor error
were clear. TX_START stayed set. Descriptor fetch can lead output.
The stale EOF address still matched the last cleaning descriptor.
No evidence of completion or exact FIFO position. Both stops returned
DmaUnconfirmed with storage retained. Standby postflight and suppression
passed. Discharge returned UntrustedControl. Left Faulted. No second
command, pad routing, bias or OE. Isolate all supplies before another
attempt.

Concurrent encoding is unnecessary to reproduce the symptom. These
samples do not distinguish a transient idle from a persistent stall.
The preceding uniform chains only checked final completion. They did
not sample for early idle under this same guard. Test that assumption
before blaming shared filler or changing clock rate, encoding or FIFO
settings. The prefill check must continue rejecting early idle.

## Matched early-idle observation, pending hardware

After operator isolation, fresh authorization and preflight, use one
`DETACHED PREFILL` on this revision. It now also samples frame 0, the
first uniform 0xaa cleaning chain, with the same bounded 1826 µs window
and the same 1911 µs observation deadline. This diagnostic deadline
only limits observation. Final uniform completion still requires the
full 17280 µs nominal duration within the existing tolerance. No
producer runs during either observation. Fail on the first premature
idle, total EOF, descriptor error or expired observation, with no
further launch. Never reuse storage following a failed stop.

If frame 0 fails, neither a changing image nor a filler descriptor is
needed for early idle. If it passes, continue the existing prefill
procedure within that command. Compare frame 48 against the failed
9005fad log. The first uniform chain begins from boot rather than after
48 restarts, so a difference alone would not isolate payload effects.
No new power, routing or clock settings. No hardware authorization is
implied by this procedure.

## Matched uniform observation, failed

2026-12-18 20:58 UTC. Operator confirmed complete supply isolation,
USB reconnection and one detached PREFILL with the first-chain check.
Same Inkplate 5 Gen 2 setup and tools. Source
`0cd88abda42bebb43a5ec273dc536d4400c58d6e`, archived lockfile, release
command above with --locked, 40 MHz ELF SHA-256
`a6f49ae31fa1a3c1996f00e4d96ed11b2442a615df210cca68c6797cded317fe`.
[Serial record](0cd88ab-normal40.log) normalized as above. Same espflash
command as the 9005fad control.

Initialization and both APP-off Normal PSRAM probes passed. One
DETACHED PREFILL stopped at frame 0, block 0, without a refill.
TX start observed at 39 µs. At the launch snapshot and the rejecting
sample (108 µs from link), CONF=0xc310, INT_RAW=0x82a, STATE=1 and
EOF address zero. OUTLINK_DSCR changed from 0x3ffb8a0c (3) to
0x3ffb8a30 (6), with expected final descriptor 0x3ffbab9c (719).
The two snapshots alone cannot establish continuous idle. Both stops
returned DmaUnconfirmed, standby postflight and suppression passed,
and discharge returned UntrustedControl. Left Faulted without retry,
routing, bias or OE. Isolate all supplies before any further attempt.

This failure predates every image, shared filler and repeated chain
start. It rules out those prerequisites for observing idle before EOF.
The first uniform chain was deliberately interrupted. No actual output
or correct delivery is established. Earlier exact PCNT totals on other
builds did not include simultaneous in-flight TX status. Keep the
detached checks until the discrepancy is explained.

## Next evidence gate

The existing uniform logic probe now records STATE, INT_RAW and current
descriptor after each of its first 16 periodic PCNT samples. These
sequential status reads use the same registers as the final snapshot.
The final sample reuses the final status record. Compare STATE bit 0
with total EOF bit 16. Look for an idle observation with EOF clear,
then CL, gated CL and LE increasing **between two later samples**.
This would demonstrate subsequent activity, not uninterrupted delivery.
Check all final exact counts, maximum sampling gap, fresh final EOF
descriptor, stop, handover, GPIO0 release and digital shutdown as before.
Missing intermediate samples are inconclusive. The 16-sample limit,
polling load and PCNT alias limitations remain.

This is a distinct [routed logic-only stage](../../uniform-logic-qualification.md).
It requires separate operator approval, fresh supply isolation and
staged preflight. It enables the logic supply and gate with bias and
OE inactive. Never use the detached authorization for it. No change
to the existing uniform acceptance or detached fault predicates.
No hardware result for this instrumentation yet.
