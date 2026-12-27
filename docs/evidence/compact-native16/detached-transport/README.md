# Step 3: detached native16 finite-row transport

Source `ca9d77b932cafc8545290c37b727bc77e5f7fc16`, ELF
`a30b5b38…15e88f2`, feature `compact-native16`. Raw logs and identity:
[final identity](../logs/final/identity.txt),
[16 MHz log](../logs/final/final-native-clk16.log),
[13.33 MHz log](../logs/final/final-native-clk13.log),
[8 MHz log](../logs/final/final-native-clk8.log),
[flash log](../logs/final/final-flash.log).

## What was implemented

- One board-selected HAL `I2sParallel` clock profile per boot (hidden
  `initialize_native_clock`; normal `initialize()` remains the 32 MHz explicit
  path). The owned HAL constructor still manages the shared PLL/MCLK clock
  guard; no shared clock register is written by the BSP. Local profile writes
  are the historical native16 LCD 16-bit profile: `CONF2=0x20`,
  `SAMPLE_RATE_CONF=0x410041`, `FIFO_CONF=0x193820`, `CONF1=0x189`
  (`TX_STOP_EN=1`, kept distinct from explicit `0x89`), `CONF_CHAN=9`,
  `TIMING=0`, mono/right-first. Readback is checked before and after.
- Exactly two aligned internal-DRAM row slots, 672 B each (1,344 B arena plus
  two 12 B descriptors = `NATIVE_MEMORY` 1,368 B), behind a boot-exclusive
  claim. Rows are finite single-descriptor transfers; the full proven
  stop/reset/start sequence is preserved per row: precheck stopped, FIFO
  reset + DMA out reset + held TX reset, FIFO-ready wait before TX start,
  fresh `OUT_TOTAL_EOF`/`DSCR_ERR` check, independent `TX_IDLE` drain wait,
  link stop + `TX_START` clear + bounded stopped check + fence, and matching
  `OUT_EOF_DES_ADDR`. No logging is in the transfer path.
- The shared host-tested row loop enforces two-slot ownership: fill only an
  inactive CPU-owned slot, one active DMA slot, clear ownership only after
  verified stop, and permanent quarantine on any transition/stop/encoding
  failure. It supports sequential/overlapped × prefilled/changing modes.
- Host tests include every phase/quad/chart encoder check, every injected
  transition failure, slot reuse/double-DMA rejection, stale EOF/descriptor
  error predicates, late-producer boundary, and detached lifecycle
  PGOOD/standby/quiesce/end-session failure retention. First detached execution
  showed that active-power `controller.cleanup` does not verify a never-powered
  sleeping PMIC (`ConfigNotRestored` / `UntrustedControl`); the final path
  quiesces transport, re-verifies prepared standby, then ends the session and
  remains terminal `Faulted`.

## Final 16 MHz detached results (single core, 240 MHz, 40 MHz Normal PSRAM)

`p50/p95/p99/max` are row-period CCOUNT samples (start-to-start). `mean` is
the period mean; `elapsed` is the whole case wall.

| Mode | Rows | Elapsed | Mean period | p50 / p95 / p99 / max | Producer mean |
| --- | ---: | ---: | ---: | --- | ---: |
| Sequential prefill | 720 | 39,586 µs | 54.68 µs | 12,990 / 13,125 / 13,125 / 60,618 cy | — |
| Overlapped prefill | 720 | 39,399 µs | 54.47 µs | 12,990 / 13,125 / 13,125 / 23,946 cy | — |
| Sequential changing | 720 | 89,037 µs | 123.57 µs | 28,455 / 35,268 / 37,785 / 38,610 cy | 61.70 µs |
| Overlapped changing | 720 | 79,023 µs | 109.67 µs | 24,840 / 34,095 / 38,475 / 40,425 cy | 61.70 µs |
| Sequential changing, 9×720 | 6,480 | 802,409 µs | 123.62 µs | 28,530 / 34,515 / 37,350 / 37,698 cy | 61.73 µs |
| Overlapped changing, 9×720 | 6,480 | 712,541 µs | 109.72 µs | 24,840 / 34,035 / 38,475 / 40,425 cy | 61.74 µs |

Overlapped-changing profiling means (cycles at 240 MHz): precheck 3.72 µs,
reset 5.53 µs, descriptor prep 0.47 µs, FIFO/start 7.80 µs, EOF observation
5.00 µs, drain wait 5.52 µs (EOF-to-idle observation 5.85 µs), stop/fence
5.90 µs, CKV/LE guards 7.29 µs, producer 61.74 µs, non-overlapped handoff
19.88 µs. Subphase measurements are overlapping/instrumented and are not
additive; the start-to-start mean is the end-to-end 109.72 µs.

## Investigation bounds and decision

- Descriptor reuse can save at most the measured 0.47 µs/row preparation
  cost. An individual/full reset investigation is bounded by the 5.53 µs
  measured reset+verify cost; skipping the full reset previously failed at
  row 1 and was not reproduced. Even subtracting both upper bounds leaves
  ~103.7 µs/row, still far above the ticket's 70 µs marginal threshold and
  50 µs strong-candidate threshold. The producer alone is ~61.7 µs (PSRAM
  source reads dominate), leaving <8.3 µs for all non-overlapped work to meet
  70 µs; observed handoff/guards/waits exceed that by a wide margin.
- The CPU work does not overlap the raw row shift for producer reasons: in
  changing mode the producer takes ~61.7 µs while the 16 MHz row shift is
  ~21 µs, and the per-row stop/start/latch/handoff path remains CPU-bound.
  Prefilled transport floor is 54.5–54.7 µs/row even with no producer work.
- Result: **negative / marginal-stop**. Eliminating one reset component or
  reusing descriptors cannot change the go/no-go classification, and it is
  not worth weakening the proven full-reset sequence. No full-reset skip was
  run on the panel/device outside the historical failed control.
- Limits: detached pads (no routing or optical claim), instrumented CCOUNT
  profiling, one boot per clock for the full sweep, no analog setup/hold,
  electrical or optical qualification; the 240 vs 320 XSTL period question
  remains open.
