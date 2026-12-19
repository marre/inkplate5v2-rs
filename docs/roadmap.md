# Roadmap

The working comparison baseline is [EPDPi fork PR #5](https://github.com/marre/epdpi/pull/5), merged at 22a495983d5052c9d03289d4d4eb15dc0f379b89. Its profiled 400 kHz revision reported approximately 2.92 s for full refresh and operator-confirmed native and inverse test charts. Those results are not validation of this project.

1. Establish license, source provenance, BSP architecture, resource map and API contract. Compile-check typed board-resource ownership, DMA memory and constructor recovery semantics before integrating hardware.
2. Implement immutable Frame and mutable borrowed Framebuffer and graphics adapter with host tests.
3. Use the imported MIT waveform and implement a pure encoder. Check all shade/phase combinations and byte layout against independent specifications and authorized test vectors.
4. Confirm ownership and Apache-2.0 authorization of separable original code, audit vendor-derived parts against compatible references and selectively extract board power/timing with mocked sequencing, deadlines, fault recovery and failure injection. Review hardware documentation before any powered operation.
5. Implement classic ESP32 I2S1 DMA transport with stock esp-hal and private direct I2S register handling, preserving HAL clock ownership. Upstream changes are explicitly outside the critical path; revisit after functional hardware validation. Validate packing, counts, timing and stop behavior using logic-only tests.
6. Compose full refresh and clear, test success/failure sequences on host; perform staged hardware validation with operator authorization.
7. Compare native/inverse grayscale chart, repeat refresh, digital shutdown, measured timings and available physical measurements. Record exact tested revision and limitations before release.

Test Wi-Fi/interrupt/watchdog coexistence and repeated boots/deep-sleep wake; investigate actual physical shutdown and temperature range separately. No partial updates, optimization or additional boards until the full-refresh baseline is stable. Publishing is disabled in Cargo until provenance and hardware validation gates pass.

## Explicit integration and experimental disposition

The [detached full cycle](evidence/explicit-cycle/README.md) selects
single-core APP-off Normal 40 MHz PSRAM, optional 80 MHz, positioned
LUT4, explicit 16-bit samples and at most 16 MHz CL. Use immutable
uniform chains and bounded alternating image slots. Keep the 8-bit
fallback unchanged. Defer dual-core, compact and kernel tuning until
an integrated bottleneck is demonstrated. Do not promote the new path
until [timing](panel-timing.md), full lifecycle, hardware and review
gates pass.

Evidence index for superseded proposals, no closure action taken.
Links pin the corresponding repository records. Retain linked commits,
test logs and PR discussions before pruning branches.

* Fallback-only experiments [#58](https://github.com/marre/inkplate5v2-rs/tree/9a66b3caf1dc01fbfa67c0f300c43a0902b807fa/docs),
  [#60](https://github.com/marre/inkplate5v2-rs/tree/03821b90b567bc206a9f0dbb2a9de411d808ccc0/docs)
  and [#61](https://github.com/marre/inkplate5v2-rs/tree/45b07881815bd247b130990e2c972ef93c62be91/docs)
  compare CPU guards, shared row deadline and compiler profiles.
  Defer these and [#56](https://github.com/marre/inkplate5v2-rs/blob/cba1cefd1daf1938d608419d6ab00f74ebcb958c/docs/scan-verification.md).
  Its shorter SPV path can defer configuration fault detection.
* [#62](https://github.com/marre/inkplate5v2-rs/tree/49b8d756a886a27a321fd3ae1e350a33071888ca/docs),
  [#63](https://github.com/marre/inkplate5v2-rs/blob/0676cf940a1a2dc0b882795736b4eb74d8ad34b1/docs/i2s-transport.md)
  and [#64](https://github.com/marre/inkplate5v2-rs/tree/1afdc7c75d46ff43ee81927157b676fa576ced83/docs)
  are candidates for retirement after archiving. Preserve strict
  automatic-stop comparisons and the 74.2% overshoot in the closest
  free-running variant. That native clock failure does not justify
  changing explicit sample TX_STOP_EN.
* [#67](https://github.com/marre/inkplate5v2-rs/blob/77652ecf78d7b5816f270e7db11586c9dc445da7/docs/dma-panel-timing.md),
  [#68](https://github.com/marre/inkplate5v2-rs/blob/ae6cd00475174efdcdeed9f9831eebe6d6db2eb6/docs/testing.md)
  and [#69](https://github.com/marre/inkplate5v2-rs/blob/b6341a5c634564649d956a4f4b695a8e03e594b6/docs/dma-panel-timing.md)
  are superseded as production candidates. Retain GPIO0 pull-up release
  evidence, staged native counts, reset requirement and 80.5 µs/row
  native comparison. Archive children before parents.
* Keep [#65](https://github.com/marre/inkplate5v2-rs/blob/f4a9347e82b0d4b42809ef6d52941a3caffcf100/docs/dma-panel-timing.md)
  and [#66](https://github.com/marre/inkplate5v2-rs/blob/637b19f46a1ec902e5d373679d81fa285cd07d89/docs/power-performance-audit.md)
  for independent power, GPIO34 and measurement-boundary review.
  Interrupt counts cannot replace active checks.

## Optical proof-of-concept status (2026-12-19)

The powered explicit integration and routed logic-only checks are
implemented under `explicit-optical-demo`; non-powered detached/routed
regressions passed on `4a75318` with archived ELF `b2caa394…` (Normal
40 MHz single-core LUT4). The chart now includes fine text and four-edge
features, and normal/inverted detached and routed-logic content controls
exist. The ED052TC4 XSTL hold discrepancy is documented as a
functional-equivalence contract pending operator disposition; strict
electrical compliance still needs scope/vendor evidence. No powered
visual test has been run or authorized; see
[evidence](evidence/explicit-optical-poc/README.md).


Powered normal explicit refresh was subsequently authorized on exact
reviewed ELF `b2caa394…` (`c69be52`) after fresh isolation and returned
Ok / verified digital shutdown / Idle in 2.7959 s (2.0084 s scan); visual
observation and the separately authorized inverted refresh remain
pending. See [evidence](evidence/explicit-optical-poc/README.md).


The separately authorized inverted refresh likewise returned Ok /
verified digital shutdown / Idle in 2.7959 s (2.0083 s scan); both
powered serial logs are recorded in
[evidence](evidence/explicit-optical-poc/README.md), while operator
visual assessment and physical measurements remain pending.
