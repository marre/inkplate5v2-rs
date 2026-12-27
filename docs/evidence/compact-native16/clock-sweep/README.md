# Step 6: native clock sweep and comparison

Source `ca9d77b932cafc8545290c37b727bc77e5f7fc16`, ELF
`a30b5b38…15e88f2`, detached (pads parked; panel never powered). Logs:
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
| 16 MHz | SequentialPrefilled | 720 | 39,586 | 54.68 | 12,990 / 13,125 / 13,125 / 60,618 |
| 16 MHz | OverlappedPrefilled | 720 | 39,399 | 54.47 | 12,990 / 13,125 / 13,125 / 23,946 |
| 16 MHz | SequentialChanging | 720 | 89,037 | 123.57 | 28,455 / 35,268 / 37,785 / 38,610 |
| 16 MHz | OverlappedChanging | 720 | 79,023 | 109.67 | 24,840 / 34,095 / 38,475 / 40,425 |
| 13.33 MHz | SequentialPrefilled | 720 | 40,934 | 56.55 | 13,440 / 13,575 / 13,575 / 60,618 |
| 13.33 MHz | OverlappedPrefilled | 720 | 40,748 | 56.34 | 13,440 / 13,575 / 13,575 / 23,946 |
| 13.33 MHz | SequentialChanging | 720 | 90,587 | 125.72 | 29,040 / 35,661 / 38,235 / 39,060 |
| 13.33 MHz | OverlappedChanging | 720 | 79,012 | 109.65 | 24,840 / 34,095 / 37,920 / 40,425 |
| 8 MHz | SequentialPrefilled | 720 | 51,355 | 71.03 | 16,875 / 17,430 / 17,430 / 60,618 |
| 8 MHz | OverlappedPrefilled | 720 | 51,178 | 70.83 | 16,875 / 17,430 / 17,430 / 26,796 |
| 8 MHz | SequentialChanging | 720 | 101,087 | 140.30 | 32,760 / 39,363 / 42,060 / 42,750 |
| 8 MHz | OverlappedChanging | 720 | 79,043 | 109.68 | 24,840 / 34,095 / 37,920 / 40,425 |
| 16 MHz | SequentialChanging 9×720 | 6,480 | 802,409 | 123.62 | 28,530 / 34,515 / 37,350 / 37,698 |
| 16 MHz | OverlappedChanging 9×720 | 6,480 | 712,541 | 109.72 | 24,840 / 34,035 / 38,475 / 40,425 |
| 13.33 MHz | SequentialChanging 9×720 | 6,480 | 816,156 | 125.74 | 29,133 / 35,100 / 37,815 / 38,193 |
| 13.33 MHz | OverlappedChanging 9×720 | 6,480 | 712,543 | 109.72 | 24,840 / 34,035 / 37,920 / 40,425 |
| 8 MHz | SequentialChanging 9×720 | 6,480 | 911,473 | 140.45 | 32,895 / 38,700 / 41,505 / 42,138 |
| 8 MHz | OverlappedChanging 9×720 | 6,480 | 712,666 | 109.72 | 24,840 / 34,035 / 37,920 / 40,425 |

Interpretation:

- Prefilled transport floor scales with clock as expected: 54.5 µs,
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
