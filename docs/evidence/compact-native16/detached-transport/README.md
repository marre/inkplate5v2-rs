# Step 3: detached native16 finite-row transport

Source `7dace114e471c096f70f54a02d86a36e2cfe897b`, ELF
`fc52f35d…546c5`, feature `compact-native16`. Raw logs and identity:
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
| Sequential prefill | 720 | 39,582 µs | 54.67 µs | 12,990 / 13,125 / 13,125 / 60,135 cy | — |
| Overlapped prefill | 720 | 39,338 µs | 54.43 µs | 13,095 / 13,125 / 13,125 / 18,180 cy | — |
| Sequential changing | 720 | 88,950 µs | 123.41 µs | 28,500 / 34,440 / 37,785 / 38,610 cy | 61.64 µs |
| Overlapped changing | 720 | 79,057 µs | 109.70 µs | 24,840 / 33,735 / 37,710 / 40,155 cy | 61.64 µs |
| Sequential changing, 9×720 | 6,480 | 801,880 µs | 123.52 µs | 28,806 / 33,993 / 36,885 / 37,698 cy | 61.74 µs |
| Overlapped changing, 9×720 | 6,480 | 712,487 µs | 109.72 µs | 24,840 / 33,960 / 37,710 / 40,425 cy | 61.74 µs |

Overlapped-changing profiling means (cycles at 240 MHz): precheck 3.70 µs,
reset 5.50 µs, descriptor prep 0.43 µs, FIFO/start 7.77 µs, EOF observation
5.03 µs, drain wait 5.57 µs (EOF-to-idle observation 5.90 µs), stop/fence
5.98 µs, CKV/LE guards 7.22 µs, producer 61.74 µs, non-overlapped handoff
19.68 µs. Subphase measurements are overlapping/instrumented and are not
additive; the start-to-start mean is the end-to-end 109.72 µs.

## Investigation bounds and decision

- Descriptor reuse can save at most the measured 0.43 µs/row preparation
  cost. An individual/full reset investigation is bounded by the 5.50 µs
  measured reset+verify cost; skipping the full reset previously failed at
  row 1 and was not reproduced. Even subtracting both upper bounds leaves
  ~103.8 µs/row, still far above the ticket's 70 µs marginal threshold and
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

Focused PSRAM attribution controls and active-DMA comparison are in
[PSRAM attribution](../psram-attribution/README.md).
