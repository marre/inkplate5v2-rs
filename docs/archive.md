# Archived experiment records

These documents describe hardware experiments and investigations that
informed the current driver. Their implementation surfaces were retired in
the consolidated integration tree; branches and PRs retain the code and
logs.

- [Explicit-clock frame engine](explicit-frame-engine.md)
- [Explicit uniform logic-only qualification](uniform-logic-qualification.md)
- [Scan verification investigation](scan-verification.md)
- [I2S transport notes](i2s-transport.md)
- [Detached cycle evidence](evidence/explicit-cycle/README.md)
- [Explicit optical PoC evidence and result](evidence/explicit-optical-poc/README.md)
- [Final integration evidence](evidence/integration/README.md)
- [Historical testing record](testing-history.md)
- [Historical demo experiments](demo-history.md)
- [PR #65/#66 power and timing archive](archive/README.md), including the
  [power performance audit](archive/power-performance-audit.md), the original
  [interrupt supervision proposal](archive/pgood-supervision-pr66.md),
  [DMA-clocked panel timing](archive/dma-panel-timing.md) and the
  [GPIO34/PGOOD shadow evidence](archive/pr65-pgood-shadow-evidence.md)

The canonical current contracts are the [API](api.md),
[architecture](architecture.md), [PGOOD supervision](pgood-supervision.md), [panel timing](panel-timing.md),
[demo](demo.md), [testing](testing.md) and [performance](performance.md).
