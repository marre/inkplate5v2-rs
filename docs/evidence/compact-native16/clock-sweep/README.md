# Step 6: native clock sweep and comparison

Source `7dace114e471c096f70f54a02d86a36e2cfe897b`, ELF
`fc52f35d…546c5`, detached (pads parked; panel never powered). Logs:
[16 MHz](../logs/final/final-native-clk16.log),
[13.33 MHz](../logs/final/final-native-clk13.log),
[8 MHz](../logs/final/final-native-clk8.log).

The board was cold-booted with `CLK 16`, `CLK 13` and `CLK 8`. HAL `I2sParallel`
was constructed with the requested rate, keeping shared clock ownership with
the HAL. Readback was identical for every case at each rate:

| Requested CL | `CLKM_CONF` readback | `SAMPLE_RATE_CONF` | `FIFO_CONF` | `CONF1` |
| --- | --- | --- | --- | --- |
| 16 MHz | `0x00104005` (MCLK 32 MHz, div 5) | `0x00410041` | `0x00193820` | `0x189` |
| 13.33 MHz | `0x00104006` (MCLK 26.67 MHz, div 6) | `0x00410041` | `0x00193820` | `0x189` |
| 8 MHz | `0x0010400a` (MCLK 16 MHz, div 10) | `0x00410041` | `0x00193820` | `0x189` |

Measured detached results (rows=720 single phase or 9×720 image; row-period
start-to-start CCOUNT mean, p99 and case wall):

| Clock | Mode | Rows | Wall µs | Mean period µs | p50 / p95 / p99 / max cycles |
| --- | --- | ---: | ---: | ---: | --- |
| 16 MHz | SequentialPrefilled | 720 | 39,582 | 54.67 | 12,990 / 13,125 / 13,125 / 60,135 |
| 16 MHz | OverlappedPrefilled | 720 | 39,338 | 54.43 | 13,095 / 13,125 / 13,125 / 18,180 |
| 16 MHz | SequentialChanging | 720 | 88,950 | 123.41 | 28,500 / 34,440 / 37,785 / 38,610 |
| 16 MHz | OverlappedChanging | 720 | 79,057 | 109.70 | 24,840 / 33,735 / 37,710 / 40,155 |
| 13.33 MHz | SequentialPrefilled | 720 | 40,930 | 56.55 | 13,440 / 13,575 / 13,575 / 60,135 |
| 13.33 MHz | OverlappedPrefilled | 720 | 40,684 | 56.30 | 13,455 / 13,575 / 13,575 / 17,628 |
| 13.33 MHz | SequentialChanging | 720 | 90,531 | 125.61 | 29,115 / 35,010 / 38,235 / 38,370 |
| 13.33 MHz | OverlappedChanging | 720 | 79,051 | 109.68 | 24,840 / 33,735 / 37,710 / 40,155 |
| 8 MHz | SequentialPrefilled | 720 | 51,333 | 71.00 | 16,875 / 17,430 / 17,430 / 60,135 |
| 8 MHz | OverlappedPrefilled | 720 | 51,098 | 70.77 | 16,875 / 17,430 / 17,430 / 21,423 |
| 8 MHz | SequentialChanging | 720 | 101,086 | 140.27 | 32,895 / 39,183 / 42,060 / 42,138 |
| 8 MHz | OverlappedChanging | 720 | 79,069 | 109.69 | 24,840 / 33,735 / 37,710 / 40,155 |
| 16 MHz | SequentialChanging 9×720 | 6,480 | 801,880 | 123.52 | 28,806 / 33,993 / 36,885 / 37,698 |
| 16 MHz | OverlappedChanging 9×720 | 6,480 | 712,487 | 109.72 | 24,840 / 33,960 / 37,710 / 40,425 |
| 13.33 MHz | SequentialChanging 9×720 | 6,480 | 816,344 | 125.75 | 29,391 / 34,401 / 37,800 / 38,739 |
| 13.33 MHz | OverlappedChanging 9×720 | 6,480 | 712,515 | 109.72 | 24,840 / 33,960 / 37,710 / 40,425 |
| 8 MHz | SequentialChanging 9×720 | 6,480 | 911,298 | 140.40 | 32,970 / 37,968 / 41,100 / 42,279 |
| 8 MHz | OverlappedChanging 9×720 | 6,480 | 712,638 | 109.72 | 24,840 / 33,960 / 37,710 / 40,425 |

Interpretation:

- Prefilled transport floor scales with clock as expected: 54.4 µs,
  56.3 µs, 70.8 µs per row at 16/13.33/8 MHz (the 16 MHz raw 336-word shift is
  21 µs, plus fixed reset/guard/wait/latch/handoff CPU work).
- With changing PSRAM rows and overlap, the producer (~61.7 µs source-read
  bound) dominates: all three clock rates give the same ~712.5 ms for 6480
  rows (109.7 µs/row mean). Raising CL from 13.33 to 16 MHz buys essentially
  nothing in the realistic overlapped-changing case, and even 8 MHz remains
  producer-limited in overlap. Sequential changing is slower at 8 MHz because
  the raw transfer is no longer hidden.
- This confirms the detached transport negative/marginal-stop decision across
  all supported readback-verified native clocks. The ticket's clock-comparison
  gate is satisfied; native8 transport is stopped after its encoder-only
  measurement (no deterministic SPH mechanism; native16 did not show value),
  and the split 320+16 transfer was not pursued because the prerequisite
  conditions were not met. No tuned CPU delay, PCNT ISR or generic RMT/ETM
  assumption is used.
- Readback is digital clock configuration evidence only; no optical timing or
  panel validation is claimed.
