# Evidence index

- [Issue #87 safe fixture and controlled polling/IRQ A/B](pgood-fixture-ab/README.md) —
  exact `8f74f1a` diagnostics ELF, full flash backup, two fresh-boot P1.7/
  GPIO34 panel-off fixture runs, same-ELF POLLED vs IRQ powered A/B profiles
  and transaction breakdown, and the documented remaining fixture limits.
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
