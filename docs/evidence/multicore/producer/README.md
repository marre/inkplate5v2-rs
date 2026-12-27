# Producer phase breakdown — panel-off diagnostics (issue #107 follow-up)

This is a diagnostics-only, panel-off measurement of the explicit image
producer. It is not a scan qualification, not powered evidence and makes no
timing/optical claim. It was collected on the same board and connection as the
main multicore evidence (ESP32 v3.1, 40 MHz, 4 MB flash, MAC
`d0:ef:76:05:69:98`, `/dev/ttyUSB0`).

Source state: producer-profile firmware and evidence commit `b9d7fe5` (on top
of `1fe19f4`), with analyzer sample-count/paired-repeat validation commit
`c889408` (Python-only; ELF unchanged). Exact diagnostic ELF SHA-256
`033b198d4e9111c4df9d2f893aa0382888401476043c6aaf76129568beb12a6e`
(`identity.txt`), Cargo.lock SHA-256
`bc56f54c0760b07bbe9b61f0717218f45d9b97d5835d5c11982a0f0ab4e76cfe`,
same `+esp` toolchain and espflash 4.7.0. Placement audit passed
(`symbols.txt`); the measured helpers (`fill_profiled`, `fill_words`,
`write_words`) are in `.rwtext`, and the 2,560-byte diagnostic scratch is in
`.bss` internal DRAM.

## Method

`ARM <MODE> PRODUCER [EVENODD|LOWHIGH]` runs six alternating pairs of
detailed and raw 30-block repetitions (12 repetitions; 180 detailed and 180
raw block samples per boot). Blocks are run sequentially rather than on the
production cadence: no absolute slot wait and no producer-deadline rejection;
each block still fills/prepares/starts a finite explicit chain, waits for
completion, checks EOF/completion and stops before reusing the next slot. No
bias, OE, GMODE or SPV is enabled and no frame vertical sequence is run; the
operation ends `Faulted` with the normal checked cleanup. `operation_ok` means
the measurement completed, not that a producer-deadline scan passed. The
STRESS/RENDER qualification failures previously reported remain unchanged.

Per detailed block the CCOUNT-derived fields are:

- `psram_read`: cold copy of the 24 source rows (15,360 B) from PSRAM into
  internal scratch, in reverse 8-byte chunks matching the producer's chunk
  order; includes PSRAM/cache wait states.
- `psram_warm`: a second identical copy immediately after the cold copy, used
  as an instrumentation cache-hit control.
- `cache_stall`: `psram_read - psram_warm` (the cache-miss/PSRAM wait estimate
  that lies inside `psram_read`, not an additional phase).
- `encode`: LUT waveform lookup and pixel encoding from internal scratch into
  internal staging words.
- `sram_write`: copy of the staged encoded words into the active slot's
  internal-SRAM DMA buffer.
- `descriptor`: `verify_stopped`, reset guard and `prepare_paced` descriptor
  list construction; `handoff`: checked I2S chain start including FIFO/TX
  start waits. Both are reported together in the tables.
- `producer_total`: `fill_total + descriptor + handoff`, where `fill_total`
  is the wall time of the full detailed fill
- `stall`: residual not covered by the measured detailed phases
  (`producer_total - psram_read - psram_warm - encode - sram_write -
  descriptor - handoff`); it bounds timer/loop and any interrupt overhead, but
  does not itself isolate interrupts.
- `dma_wait`: wait for the launched chain's completion/stop, excluded from
  `producer_total`.

The raw control uses the production fused `fill` with the same sequential
loop, descriptor preparation, handoff and DMA wait, timed only around those
stages. Detailed and raw repetitions alternate order between pairs to reduce
order bias. Its raw fill mean matches the production refill scale (for example
SINGLE 1,588 us, IDLE 1,589–1,591 us). All per-block mean/maximum/p50/p90/p95/
p99 values, including detailed slow-block sequences, are in `analysis.json`.
Slow-block sequences below use the production 1,911 us producer budget applied
to the raw control (`raw_producer_total`), because the detailed total includes
instrumentation.

## Results (microseconds; 180 samples per detailed/raw group per boot)

| Mode / mapping | PSRAM read mean/max | Cache stall mean/max | Encode mean/max | SRAM write mean/max | Desc+handoff mean/max | Detailed total mean/max | Raw fill mean/max | Raw total mean/max | Residual stall mean/max |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| SINGLE / Normal | 1053.7 / 1727.9 | 1010.5 / 1684.7 | 577.7 / 577.7 | 155.5 / 155.5 | 70.2 / 93.4 | 1913.4 / 2609.2 | 1587.8 / 1592.0 | 1658.0 / 1686.0 | 13.0 / 20.2 |
| IDLE / Evenodd | 1061.0 / 1869.0 | 1015.8 / 1823.8 | 578.5 / 598.8 | 155.9 / 177.4 | 45.2 / 82.7 | 1894.9 / 2750.3 | 1591.5 / 1613.1 | 1636.6 / 1668.7 | 9.1 / 20.2 |
| IDLE / LowHigh | 1055.0 / 1727.9 | 1011.8 / 1684.7 | 578.2 / 598.8 | 155.5 / 156.8 | 70.2 / 94.0 | 1915.1 / 2609.2 | 1589.4 / 1612.1 | 1659.6 / 1704.3 | 13.0 / 20.2 |
| CPU / Evenodd | 1058.8 / 1864.8 | 1014.6 / 1820.9 | 697.3 / 699.2 | 213.0 / 213.2 | 47.2 / 85.2 | 2071.4 / 2924.4 | 1721.6 / 1745.7 | 1768.3 / 1800.2 | 10.9 / 22.0 |
| CPU / LowHigh | 1055.5 / 1728.7 | 1011.6 / 1684.8 | 699.1 / 718.9 | 213.3 / 232.7 | 71.9 / 96.1 | 2098.6 / 2792.5 | 1721.8 / 1743.7 | 1793.6 / 1838.3 | 14.8 / 22.0 |
| STRESS / Evenodd | 2018.6 / 2386.0 | 1815.5 / 2142.4 | 578.0 / 598.7 | 155.5 / 157.1 | 143.7 / 174.0 | 3118.0 / 3539.3 | 3845.0 / 4336.3 | 3981.2 / 4501.5 | 19.2 / 29.2 |
| STRESS / LowHigh | 2024.4 / 3414.6 | 1977.8 / 3371.4 | 578.0 / 598.8 | 155.6 / 175.8 | 113.8 / 209.3 | 2937.7 / 4363.0 | 2067.4 / 3462.5 | 2180.0 / 3650.7 | 19.3 / 34.0 |
| RENDER / Evenodd | 1379.0 / 2484.6 | 1298.1 / 2192.4 | 581.9 / 603.6 | 156.9 / 177.7 | 71.3 / 169.6 | 2282.1 / 3621.7 | 1761.7 / 2593.4 | 1813.3 / 2717.4 | 11.9 / 23.9 |
| RENDER / LowHigh | 1528.4 / 2042.2 | 1484.0 / 1998.9 | 580.1 / 598.2 | 156.3 / 157.4 | 90.9 / 172.6 | 2416.0 / 3010.4 | 1617.4 / 1661.8 | 1688.9 / 1779.5 | 15.9 / 25.7 |

`psram_warm` control means were 43.2–46.5 us except under STRESS Evenodd
(200.7 us, max 257.0) and RENDER Evenodd (81.3 us, max 292.2), showing that
Evenodd contention also evicts lines during the warm control. The cache-miss/
PSRAM estimate dominates every configuration; CPU contention instead raises
encode (~+20%) and SRAM write (~+37%) with PSRAM read unchanged; STRESS/RENDER
raise PSRAM/cache wait and descriptor/handoff, not encode or SRAM write.


Detailed percentile capture (p50/p90/p95/p99, microseconds; all other
detailed fields have the same four percentiles in `analysis.json`):

| Mode / mapping | PSRAM read p50/p90/p95/p99 | Cache stall p50/p90/p95/p99 | Detailed total p50/p90/p95/p99 |
| --- | ---: | ---: | ---: |
| single-normal | 1047.6/1047.6/1047.6/1367.8 | 1004.4/1004.4/1004.4/1324.5 | 1903.6/1931.1/1931.1/2210.2 |
| idle-evenodd | 1050.6/1052.6/1068.3/1694.9 | 1005.4/1007.4/1023.1/1649.7 | 1886.6/1898.0/1909.0/2543.2 |
| idle-lowhigh | 1047.6/1047.6/1066.4/1367.8 | 1004.4/1004.4/1023.2/1324.5 | 1908.9/1931.1/1934.7/2210.2 |
| cpu-evenodd | 1048.5/1054.6/1054.6/1694.9 | 1004.5/1010.6/1010.7/1651.0 | 2060.1/2072.9/2075.2/2699.2 |
| cpu-lowhigh | 1048.5/1048.5/1066.5/1368.5 | 1004.5/1004.5/1022.6/1324.6 | 2094.3/2114.9/2121.9/2395.0 |
| stress-evenodd | 2183.9/2315.2/2331.1/2382.4 | 2017.4/2125.3/2131.1/2142.4 | 3277.0/3430.1/3453.9/3498.8 |
| stress-lowhigh | 2023.5/2028.1/2031.6/2677.7 | 1980.3/1984.9/1988.4/2634.5 | 2924.2/3028.6/3030.4/3549.9 |
| render-evenodd | 1186.9/2238.3/2290.6/2382.6 | 1137.8/2081.7/2112.4/2145.5 | 2046.7/3318.8/3380.1/3539.4 |
| render-lowhigh | 1131.9/2024.3/2028.1/2038.5 | 1087.7/1981.1/1984.9/1995.3 | 2044.4/2945.5/2970.9/2988.6 |
## Instrumentation overhead and interactions

Measured as detailed minus raw producer-total mean (and raw fill mean):

| Mode / mapping | Detailed − raw total (us) | Percent | Warm control (us) | Residual stall (us) |
| --- | ---: | ---: | ---: | ---: |
| SINGLE / Normal | +255.3 | +15.40% | 43.2 | 13.0 |
| IDLE / Evenodd | +258.4 | +15.79% | 45.2 | 9.1 |
| IDLE / LowHigh | +255.5 | +15.40% | 43.2 | 13.0 |
| CPU / Evenodd | +303.1 | +17.14% | 44.1 | 10.9 |
| CPU / LowHigh | +305.1 | +17.01% | 43.9 | 14.8 |
| STRESS / Evenodd | -863.2 | -21.68% | 203.1 | 19.2 |
| STRESS / LowHigh | +757.6 | +34.75% | 46.6 | 19.3 |
| RENDER / Evenodd | +468.8 | +25.85% | 80.9 | 11.9 |
| RENDER / LowHigh | +727.1 | +43.05% | 44.4 | 15.9 |

On SINGLE/IDLE/CPU (no PSRAM-cache contention) phase splitting adds a stable
15.4–17.1% (255–305 us), including the warm control and staging copies. Under
PSRAM contention the raw-vs-detailed delta is not a pure additive overhead:
splitting the fused access changes cache residency/scheduling, making detailed
faster than raw under STRESS Evenodd (−21.4%) and slower under other contended
cases (+25.8–43.1%). Detailed absolute phase times are therefore diagnostic
attribution, not a substitute for production refill time; the raw control is
the production-like total.

## Consecutive slow blocks (raw total > 1,911 us; 30-block repetitions)

- SINGLE / Normal, IDLE / Evenodd, IDLE / LowHigh, CPU / Evenodd, CPU / LowHigh, RENDER / LowHigh: no raw block exceeded 1,911 us.
- RENDER / Evenodd: 21 runs; longest 4 blocks; first entries block 0 len 2 (repeat 1), block 7 len 1 (repeat 1), block 17 len 1 (repeat 1), block 26 len 1 (repeat 1). Raw fill produced 18 runs (longest 4).
- STRESS / Evenodd: 6 runs; longest 30 blocks; first entries block 0 len 30 (repeat 1), block 0 len 30 (repeat 2), block 0 len 30 (repeat 5), block 0 len 30 (repeat 6). Raw fill produced 6 runs (longest 30).
- STRESS / LowHigh: 6 runs; longest 30 blocks; first entries block 0 len 30 (repeat 1), block 0 len 30 (repeat 2), block 0 len 30 (repeat 5), block 0 len 30 (repeat 6). Raw fill produced 6 runs (longest 30).

Exact detailed percentages for every field are in `analysis.json`; each log in
`logs/` is a complete fresh boot with `Producer profile: Ok(360)` and
`Completed: operation_ok=true`, terminal `state=Faulted` and no `FAIL:` line.
