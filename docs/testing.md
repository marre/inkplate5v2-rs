# Testing and hardware validation

[AGENTS.md](../AGENTS.md) governs safety and merge requirements. See [development](development.md) for setup and CI commands, [API](api.md), [panel timing](panel-timing.md) and [I2S transport](i2s-transport.md) for the contracts under test.

## Verification levels

| Level | Evidence | Does not establish |
| --- | --- | --- |
| Host tests | Image layout, waveform encoding, frame plans, pure timing calculations, state transitions and injected errors | Real GPIO timing, DMA, rail voltage or optical output |
| ESP32 library check | Target-specific types, feature gating and HAL compatibility | Firmware linking, booting or electrical correctness |
| Linked demo and boot, no panel power | Actual build/boot and explicitly observed safe initialization | Successful scan or optical result |
| Logic-only instrumented checks | Measured clocks, data ordering, latch and routing where observed | Bias rail safety or optical quality |
| Authorized powered test | Observed operation on a specific device and revision | All devices, environments or temperatures |

## Automated testing

Run the exact CI checks documented in [development.md](development.md). Keep host tests deterministic; use controlled time and narrow mock interfaces for hardware interactions. Test success, boundary values, repeated use, and failure before and after each relevant state transition. For I2C, include failures where a write may already have reached the device. For DMA, cover bounded wait, descriptor errors, stop failure, and ownership retention. For cleanup, verify attempts continue where required, original and secondary errors remain visible, and uncertain state does not authorize another scan. Check unrelated expander bits are preserved.

Use independent expected values, protocol traces or documented reference vectors with compatible provenance; don't derive every expected result from the production algorithm. Cover image size, edge clipping, nibble ordering, every shade and phase, physical packing/padding and frame ordering. Add regression tests for concrete bugs before or with the fix. Never weaken a test to hide a failure. Host mocks are intentionally limited models, not electrical simulations.

## Device validation gates

Current development is staged; this document does not authorize energizing hardware. Do not flash unreviewed firmware, bypass power checks or perform VCOM calibration/EEPROM writes. Establish exact board revision and jumper configuration, recovery capability (known-good full-flash backup and ROM recovery), a reviewed build and a safe test procedure before device work.

Advance only with explicit operator authorization for the relevant stage, successful earlier gates and documented acceptance criteria:

1. Build and link the intended diagnostic firmware; check serial recovery and boot behavior with panel drive and bias disabled.
2. Verify retained-state containment, digital standby, detached pads and bounded I2C/transport operations using the reviewed logic-only path. Check measured timing and physical pad behavior against the documented sequence where instruments are available. Digital PGOOD is not a rail measurement.
3. Use a separately reviewed staged bias/power procedure, only when authorized. Verify required logic and bias checks, rail conditions with appropriate measurement where available, and shutdown. If necessary evidence is unavailable, stop and document the gap.
4. Only after the preceding gates, authorize a full refresh. Verify native and inverse test charts, black/white and eight physical gray shades, edge/row alignment, repeated updates and shutdown. Compare against the observed EPDPi baseline, not its implementation. Check timing, interrupt/Wi-Fi coexistence, and reboot/deep-sleep recovery as separate tests.
5. Stop on unexpected signals, timing, optical artifacts, faults or uncertain power. Use the reviewed recovery procedure; never automatically retry an uncertain powered operation. Do not claim that a reset or successful host test made the hardware safe.

## Permanent demo target

Maintain a reproducible demo/test firmware once the reviewed board API and hardware path exist. The demo is an application of the BSP, not a second driver; it should use public APIs, provide clear serial diagnostics and require explicit arming before powered tests. Keep normal boot non-energizing and preserve application ownership of unused resources. Provide native 1280 × 720 patterns with labeled gray steps, alignment marks, thin lines, black/white areas, inversion and repeated refresh. Record build/flash commands and expected output in this document when the target is implemented. The implemented demo, build instructions and explicit serial commands are documented in [demo.md](demo.md).

## Classic ESP32 evidence

Follow [ESP32 engineering guidelines](esp32-guidelines.md) for silicon revision, register ordering, DMA memory, cache and multicore constraints. Resolve safety-relevant MMIO uncertainties before powered validation; record actual chip and clock evidence and application coexistence limits. Do not exercise unsupported concurrent flash/cache-off or sleep operations during powered scans.

## Evidence record

For each hardware test record date/operator, exact commit and build configuration, toolchain/dependency versions, board/panel revision and jumper state, test stage/authorization, test pattern, observed digital states, measurements with units and measurement method, errors and cleanup result, and photo/trace references where available. Explicitly label missing measurements and untested behavior. Report actual refresh and scan timings separately where instrumented. Keep evidence tied to the tested revision; the separate EPDPi results are comparison data only.

## First strict logic-only hardware result

Operator report, 2026-12-14, [PR #40](https://github.com/marre/inkplate5v2-rs/pull/40#issuecomment-7716452230), inferred build revision 4b78753460306d99dc14e94445411d8b4fcd5f51 (serial log has no embedded build hash), merged as 07052f4bcd4980422d5c61953e347e3ea97a8e04 after green CI #120 and independent Codex review. The strict check completed 32/32 rows with CL=336, SPH-low=320, LE=1 and D0/D1-high counts matching the four patterns on every row; 756716 us elapsed; Idle, bias never requested, verified digital shutdown. The characterization in the same PR identified one nominal source-period guard as the matching setting. Exact running ELF hash, full toolchain/dependency resolution, board/jumper confirmation and physical timing/rail measurements remain to be recorded. No powered test has been performed. The next stage is the separately authorized bias-only diagnostic; see demo.md. No timing or transport modifications are implied by this evidence.
