# Archived PR #65/#66 power and timing records

These documents were carried onto `main` from the superseded PRs #65
(`experiment/dma-panel-timing`, head `f4a9347e`) and #66
(`docs/power-performance-audit`, head `637b19f4`) before those historical
PRs were closed. The retired experiment implementation is not merged; the
production path is the consolidated explicit driver. Original paths and
relative links are retained where useful.

- [Power lifecycle and performance audit](power-performance-audit.md) — PR #66
  research audit: Soldered comparison, ED052TC4/TPS65186/PCAL6416A electrical
  constraints, reference failures and work plan.
- [Interrupt-driven power supervision (original design)](pgood-supervision-pr66.md)
  — PR #66 design proposal for session-level PMIC audits, expander register
  ownership, IRQ/status race handling and validation gates.
- [DMA-clocked panel timing](dma-panel-timing.md) — PR #65 experiment record,
  including the detached device results.
- [GPIO34 check and PGOOD shadow evidence](pr65-pgood-shadow-evidence.md) —
  PR #65 operator-reported detached logic/bias regression, GPIO34 pull/INT
  connectivity checks and the eight-sample PGOOD shadow cost measurements.

These are historical digital observations on one board. They do not
establish analog rail behavior, fault-detection latency, physical timing,
or hardware-interlock capability. The current implementation contract and
fault matrix are in [../pgood-supervision.md](../pgood-supervision.md).
