# Deterministic shared-filler image cadence

**2026-12-18 · Detached logic-only proof on one ESP32 v3.1 board.
No panel power, routing, scope, analog or optical claim.**

Source commit `8b67240` on `integration/explicit-image-cadence` (stacked
on PR #72). The 24-row paced descriptor path and pure cadence plan are
in `src/explicit_frame/cadence.rs` and `transport/registers/explicit`.
ELF SHA-256:

- 40 MHz (`F80mS40m`): `8f662edba6dd2772f4baacafabeeb08ce34b55a3396fc4b5aef7e6d89b8a6f8f`
- 80 MHz (`F80mS80m`): `599b460c533b09d49eccdede77ae36d5fb4a17860099bf99b7366a6292d79950`

Each `BENCH WORD LUT4 IMAGE PACED` command ran once per fresh boot with
Normal APP-off (`APP=false`, both 2,109,440-byte probe generations),
no worker, `Initialize: Ok(()); state=Idle`, and ended
`Explicit frame: Ok(...); state=Faulted`.

## Cadence design

- The explicit 16-bit profile sends a 384-pair (1,536 byte) data row in
  24 µs at the 32 Mword/s profile. A shared immutable filler buffer is
  emitted after each data row: `extra_pairs = 890` 32-bit pairs
  (3,560 bytes, 1,780 samples) of `SPH`-high, all-clocks-low words.
  Total row period = 1,274 pairs = 2,548 samples = 79.625 µs.
- Each 24-row block has 48 descriptors alternating data-row and shared
  filler descriptors; only the last filler has EOF. No data or filler
  buffer is modified while DMA can access it, and every chain retains
  the existing bounded start/fresh-EOF/TX-idle/stop ownership. The
  filler is shared only between descriptors in the same immutable
  finite chain.
- 720 rows = 30 blocks. The row stream alone is 57.33 ms; measured
  elapsed includes the deterministic per-block chain handoffs.

## Measured detached results

| Profile | rows/block | blocks | elapsed/phase µs | max refill µs | start / max-start / max-handoff µs | refill idle count | validation/phase µs | Log |
| --- | ---: | ---: | ---: | ---: | --- | ---: | ---: | --- |
| 40 MHz | 24 | 30 | 63977–63981 | 1636 | 3929–3935 / 196–199 / 153 | 0/29 | 191188–191304 | [40 log](8f662ed-normal40-paced.log) |
| 80 MHz | 24 | 30 | 63504–63513 | 1162 | 3937–3940 / 195–198 / 153 | 0/29 | 176714–176816 | [80 log](599b460-normal80-paced.log) |

All eight variable phases passed independent scalar Gray4 validation
for every 16-row/24-row block before timing and again for the final
blocks. `already_idle_after_refill` was 0/29 on both profiles: DMA was
still active after every refill, so refill overlapped the deterministic
chain rather than relying on finite-block idle gaps. Worst 24-row
refill used ~82% of the measured chain block at 40 MHz and ~59% at
80 MHz. `max-wait` was 1903 µs on the final block, which has no next
refill; the sum of waits across the phase was ~10.2 ms (40 MHz) and
~23.9 ms (80 MHz) as the faster producer waited for the paced chain.

`extra_pairs = 890` is a provisional choice that places the measured
720-row frame near the 64 ms vendor-image comparison while preserving
positive 40 MHz refill headroom after block handoffs; it is not claimed
as an exposure specification. Vertical start/SPV, frame setup/settle,
PGOOD/PMIC supervision, exact stack/SRAM accounting and panel exposure
equivalence remain to be integrated and qualified. No production
refresh path or default changed. The device was left Faulted after the
final 80 MHz run.
