# Producer forward word-load fill — follow-up experiment/evidence

Diagnostics-only panel-off experiment on the #107 producer baseline. This is
not multicore qualification, not powered evidence and makes no optical,
analog or sustained-soak claim. Production guards, 1,911 us producer budget,
2,120 us slots, clocks, waveform, output byte order and DMA format are
unchanged. Two DMA slots remain; triple buffering was not investigated.

Board: Inkplate 5 Gen 2, ESP32 v3.1, 40 MHz crystal, 4 MB flash, MAC
`d0:ef:76:05:69:98`, `/dev/ttyUSB0`.

## Exact identities

- Baseline: `main` commit `0ceca47` (tree built from equivalent `715dc9d`
  merge worktree `/tmp/inkplate-pr107-src`), ELF SHA-256
  `4d2e33e60245e220dd03c5025623e11df58a39e2b0b10ed0fa0e424abc0619e1`.
- Candidate firmware commit: `768296a` based on `0ceca47`
  (`/tmp/inkplate-opt-producer`), ELF SHA-256
  `9ae7874dbf34cae1d8179fb00fd8f86e9dc0c599ee8857880ceb4b6b608787e1`.
- Both builds used `Cargo.lock` SHA-256
  `bc56f54c0760b07bbe9b61f0717218f45d9b97d5835d5c11982a0f0ab4e76cfe` and
  opt-level 2 (the #121 profile change; previous opt-level `s` #107 evidence
  is historical). Placement checks passed for both ELFs
  ([baseline](placement-baseline.txt), [candidate](placement-candidate.txt)).
- Exploration harness: branch `exp/producer-staged-read` commit `db5124a`
  (opt-level `s`, base `b9d7fe5`), ELF SHA-256
  `da24763f01ae50dfdbc81ad6e51d4b7e51a971ed72f7cdf091516c29e0589b0e`,
  lock SHA-256
  `a3cedbf3e66e1bccfb7666cabc980473356adf4ef6213950e9dee6b94c81c8eb`.
  These exact values are repeated in [identity.txt](identity.txt).

## Candidate change

`src/explicit_frame/word.rs`: when the source row base is 4-byte aligned
(framebuffer rows are 640 bytes), `WordKernel::fill` reads two aligned `u32`
words per 8-byte source chunk, traverses source chunks forward and writes
destination chunks backward. The byte order, positioned LUT4 waveform and
final DMA bytes are unchanged. Unaligned rows use the unchanged reverse
byte-loop fallback. Host tests compare the aligned path exhaustively across
all quads/positions/phases against the reference encoder and validate the
unaligned fallback (`every_quad_in_all_four_positions_and_all_phases`,
`unaligned_row_uses_byte_fallback_and_matches_reference`).

## Sequential producer A/B (`ARM <MODE> PRODUCER`)

One fresh boot per config/ELF, 180 detailed and 180 raw samples per boot,
raw control is the production fused fill. Mean/p50/p95/p99/max are in us;
the `slow` column is raw producer-total sequences above 1,911 us. Full
per-phase means and percentiles are in [analysis-baseline.json](analysis-baseline.json)
and [analysis-candidate.json](analysis-candidate.json); logs are in
[logs/producer-baseline](logs/producer-baseline/) and
[logs/producer-candidate](logs/producer-candidate/).

| Config | Base raw fill mean | Base raw fill p50/p95/p99/max | Cand raw fill mean | Cand raw fill p50/p95/p99/max | Fill delta | Raw total mean base/cand | Slow seqs base/cand |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| single-normal | 1589.0 | 1588.2/1590.2/1590.2/1590.2 | 1487.6 | 1486.8/1488.8/1488.8/1488.8 | -101.4 | 1648.7/1546.9 | 0/0 |
| idle-evenodd | 1592.7 | 1591.2/1611.0/1611.5/1611.5 | 1488.2 | 1486.9/1505.5/1507.1/1507.3 | -104.5 | 1634.1/1529.4 | 0/0 |
| idle-lowhigh | 1590.6 | 1588.2/1608.5/1610.4/1610.5 | 1489.1 | 1488.8/1506.1/1508.3/1509.0 | -101.5 | 1650.2/1548.3 | 0/0 |
| cpu-evenodd | 1724.8 | 1722.2/1740.1/1745.6/1746.9 | 1613.2 | 1610.0/1629.0/1635.0/1635.4 | -111.6 | 1767.9/1656.2 | 0/0 |
| cpu-lowhigh | 1723.8 | 1722.2/1741.0/1743.3/1744.0 | 1612.0 | 1610.2/1628.4/1631.6/1631.7 | -111.9 | 1785.0/1673.3 | 0/0 |
| render-evenodd | 2525.9 | 1903.4/4343.8/4359.5/4368.0 | 2452.9 | 1799.4/4318.1/4352.3/4352.3 | -73.1 | 2602.6/2527.7 | 28/21 |
| render-lowhigh | 1640.4 | 1626.4/1689.3/2053.7/2055.8 | 1534.7 | 1534.9/1591.0/1633.7/1728.8 | -105.7 | 1702.2/1596.0 | 1/0 |
| stress-evenodd | 3865.8 | 4022.6/4365.4/4375.6/4379.8 | 3839.9 | 4010.9/4336.2/4354.2/4355.5 | -26.0 | 3990.9/3958.9 | 6/6 |
| stress-lowhigh | 2064.5 | 2051.3/2070.8/2486.0/3638.5 | 2059.4 | 2050.8/2068.6/2296.3/2959.4 | -5.2 | 2156.4/2151.6 | 6/6 |

## Original paced logic-only A/B

Fresh boots per exact ELF, default IRQ selection, `ARM <MODE> NORMAL
[EVENODD|LOWHIGH]`; 2 boots per config except RENDER (4). Passed logs were
accepted by `check_probe.py`; failed logs are retained below and were
rejected by the checker as expected. Summary JSON is [logic-summary.json](logic-summary.json);
logs are in [logs/paced-baseline](logs/paced-baseline/) and
[logs/paced-candidate](logs/paced-candidate/).

| Config | Baseline | Candidate |
| --- | --- | --- |
| single-normal | OK 2/2, max_refill 1,637 us, margin 235 us | OK 2/2, max_refill 1,536 us, margin 336 us |
| idle-evenodd | OK 2/2, max_refill 1,680 us, margin 190–191 us | OK 2/2, max_refill 1,578 us, margin 292 us |
| idle-lowhigh | OK 2/2, max_refill 1,637 us, margin 234–235 us | OK 2/2, max_refill 1,536 us, margin 337 us |
| cpu-evenodd | OK 2/2, max_refill 1,810 us, margin 61–62 us | OK 2/2, max_refill 1,700 us, margin 169–170 us |
| cpu-lowhigh | OK 2/2, max_refill 1,767 us, margin 102–104 us | OK 2/2, max_refill 1,658–1,661 us, margin 212 us |
| render-evenodd | FAIL 4/4 at block 1: 2 × Handoff (2,131–2,132 us), 2 × ProducerLate (refill 3,585–3,608 us) | FAIL 4/4 at block 1: 1 × Handoff (2,132 us), 3 × ProducerLate (refill 3,545–3,563 us) |
| render-lowhigh | OK 4/4, max_refill 1,720–1,723 us, margin 146–150 us | OK 4/4, max_refill 1,621–1,623 us, margin 248–250 us |
| stress-evenodd | FAIL 2/2 at block 1: 2 × Handoff (2,142–2,143 us) | FAIL 2/2 at block 1: 2 × ProducerLate (refill 4,169–4,170 us) |
| stress-lowhigh | FAIL 2/2 at block 1: 1 × ProducerLate (refill 2,139 us), 1 × Handoff (2,139 us) | FAIL 2/2 at block 1: 1 × ProducerLate (refill 2,140 us), 1 × Handoff (2,138 us) |

## Six-strategy exploration (separate harness, negative results)

The `db5124a` harness ran 120 blocks per strategy per workload/mapping on one
fresh boot (720 blocks/boot), with all six strategies compared in the same
ELF and rotated order. Means and p95 are total producer time in us; full
p50/p90/p95/p99/max and slow counts are in
[exploration-summary.json](exploration-summary.json), logs in
[logs/exploration](logs/exploration/):

| Config | Direct mean/p95 | Word-fwd mean/p95 | Word-fwd delta | Word-rev delta | Row-fwd delta | Block-fwd delta |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| single-normal | 1666.3/1681.1 | 1556.4/1579.4 | -109.9 | -109.5 | +36.7 | +36.5 |
| idle-evenodd | 1650.5/1661.5 | 1533.1/1544.4 | -117.4 | -117.5 | +31.8 | +32.0 |
| idle-lowhigh | 1667.7/1681.1 | 1557.9/1587.8 | -109.8 | -109.3 | +37.1 | +36.7 |
| cpu-evenodd | 1776.7/1785.1 | 1659.0/1670.4 | -117.7 | -110.3 | +25.9 | +29.1 |
| cpu-lowhigh | 1796.3/1816.0 | 1683.2/1706.3 | -113.1 | -105.4 | +31.8 | +33.0 |
| render-evenodd | 1825.4/2448.0 | 1708.6/2356.8 | -116.8 | +451.1 | +27.7 | +143.2 |
| render-lowhigh | 1790.6/2207.0 | 1630.9/2089.5 | -159.7 | -60.2 | -52.9 | +42.0 |
| stress-evenodd | 3983.5/4465.6 | 3916.7/4449.7 | -66.8 | -60.3 | -1332.4 | -1414.0 |
| stress-lowhigh | 2198.5/2259.2 | 2190.1/2255.6 | -8.4 | -21.5 | +526.8 | +527.9 |

Negative/limited results:

- Per-row or per-block staging reads add ~1.9–2.2% uncontended and are
  mapping-dependent under contention: block staging cuts STRESS Evenodd by
  ~35% but still leaves ~2.57 ms mean (above 1,911 us) and hurts STRESS
  LowHigh by ~24%; row staging helps RENDER LowHigh but hurts RENDER Evenodd
  and STRESS LowHigh. Do not select staged implementations from the split
  instrumented phases alone.
- Reverse source traversal with aligned word loads matches forward
  uncontended but regresses RENDER Evenodd (+24.7%) and is not preferred.
- Forward aligned word loads are selected because they help SINGLE (~6.6%)
  and every uncontended workload, and improve RENDER LowHigh; they do not
  solve RENDER Evenodd or either STRESS case.
- Handoff faults (~2,131–2,143 us launch overshoot at block 1) remain under
  RENDER/STRESS; they are separate from fill latency and require follow-up
  audit of the timing-critical launch/spin path.
- No alignment experiments beyond the necessary 4-byte word-load guard were
  added, to avoid duplicating #122; unaligned rows preserve the old fallback.

## Go/no-go

- Candidate is useful as an encoder/fill optimization: consistent ~100–112 us
  paced max-refill improvement and ~100 us extra positive margin on
  SINGLE/IDLE/CPU, and RENDER LowHigh passes 4/4 with 248–250 us margin versus
  146–150 us baseline.
- Candidate is **not qualified for multicore**: RENDER Evenodd and both STRESS
  mappings still fail at block 1; no sustained soak was run because those
  blockers remain; no powered multicore scan or fault injection was done.
  #108 remains blocked and multicore defaults remain disabled. Keep all guards
  and budgets unchanged.
- Next experiments in order: controlled/throttled rendering for RENDER
  Evenodd (bounded APP chunks/headroom, no busy shared-PSRAM polling or
  scheduler calls on the timing path), configurable contention-sweep envelope
  and fail-closed backpressure for STRESS, launch-handoff/spin cache audit,
  then encoder/IRAM work and only then internal SRAM tiles.

## Host/target checks

Candidate branch passed host fmt, Clippy and tests across default,
diagnostics and defmt configurations, target CI matrix builds (library, demos,
multicore probe, Embassy/defmt variants) and placement checks for exact
baseline/candidate ELFs; Python analyzer/checker tests passed and all retained
producer logs were accepted by `analyze_producer.py` (six detailed/raw pairs,
360 samples). The exact candidate ELF was rebuilt with `--locked` and matched
`9ae7874d…`.

Note on baseline history: the original #107 opt-level `s` evidence recorded
RENDER LowHigh paced failures. Under the current opt-level 2 main baseline
(`0ceca47`), RENDER LowHigh passed 4/4 paced boots in this capture while
RENDER Evenodd remained 0/4; both historical and current baseline evidence are
retained and the exact ELFs/locks are recorded so the difference is auditable.
No candidate may override a failure without exact-head paced and review
validation.
