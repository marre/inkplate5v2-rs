# Evidence index

- [Issue #138 compact native16/native8](compact-native16/README.md) —
  baseline/source audit of the existing design and pinned ESP32 I2S/i80
  backend, plus the experimental producer-only compact encoder benchmark
  (no production change, no powered/routed claim; all metrics/limits in
  the linked milestone files).
- [Issue #87 simple IRQ scan path](simple-irq-scan/README.md) —
  operator-accepted `590b88d` and final consolidated `3e5b475` ELFs;
  panel-off P1.7 fixture/logic-only checks, same-ELF POLLED vs normal-IRQ
  powered A/B (2.514 → 2.297 s full; 1.728 → 1.498 s scan; 2,642 → 1,087 I2C;
  zero events, verified shutdown/Idle), no-heartbeat decision, identities,
  logs and remaining limits.
- [Issue #87 safe fixture and controlled polling/IRQ A/B](pgood-fixture-ab/README.md) —
  exact `8f74f1a` diagnostics ELF, full flash backup, two fresh-boot P1.7/
  GPIO34 panel-off fixture runs, same-ELF POLLED vs IRQ powered A/B profiles
  and transaction breakdown, and the documented remaining fixture limits.
- [Issue #138 compact native16 and reduced filler](compact-native16/README.md) — baseline/source audit, producer-only encoders (negative result), detached native16 transport (negative/marginal-stop), routed logic-only PCNT qualification, 8/13.33/16 MHz clock sweep, [PSRAM attribution](compact-native16/psram-attribution/README.md) (source-fetch bound, staging loss, no narrow optimization), reduced-filler controls (72 µs candidate), hybrid design/SRAM accounting; exact `7dace11` ELF and raw logs.
- [Issue #87 PGOOD IRQ-shadow device verification](pgood-irq/README.md) —
  exact `b4c27ce` diagnostics/ordinary ELFs, fresh-boot logic-only checks,
  three same-boot diagnostics refreshes with `SupervisionReport` metrics,
  ordinary demo normal/invert, measured overhead versus `a7e70e3` and scope
  limitations.
- [Final consolidated integration](integration/README.md) — exact `df29cc5`
  logic-only and same-boot powered refreshes, ordinary demo, build hashes.
- [Explicit optical PoC](explicit-optical-poc/README.md) and
  [result summary](explicit-optical-poc/RESULT.md) — first visible image,
  optimization, repeatability and intermediate failures.
- [Detached explicit cycle](explicit-cycle/README.md) — TX_IDLE/EOF
  investigation, failed attempts, progress contract and stack findings.
- [PR70](pr70/README.md), [PR71](pr71/README.md),
  [normal LUT4 baseline](normal-lut4-baseline/README.md) and
  [image cadence](image-cadence/README.md) — archived experiment evidence.

Historical logs are retained as recorded (normalized serial output where
noted). Digital serial evidence is not analog rail or timing measurement.
