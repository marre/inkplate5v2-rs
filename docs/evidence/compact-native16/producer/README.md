# Step 2: compact row encoders and producer-only benchmark

**2026-12-27 · Panel-off CPU-only measurement on one ESP32 v3.1 board.
No DMA, panel routing, bias, OE, GMODE, SPV, scope, analog or optical
evidence.**

This is the first milestone of issue #138. It adds host-verified compact
336-byte native8 and 672-byte native16/SPH row encoders and compares them
with the current production explicit 1,536-byte encoder using the same
immutable Gray4 PSRAM chart source.

## Exact identity and procedure

- Base `main` `fb564ebffa73996eefbab53aa8a7f8c8b1cdbfd8`; evidence commit
  `751512fdec3ab6aa3a8d4c4ce2b7d47493001128` on
  `experiment/138-compact-native16`; archived `Cargo.lock` SHA-256
  `53f8fff2259a256fd16c07c9546d4c08cca3f89f232751063a795650cba86e66`
  (parent directory copy).
- Toolchain `rustc +esp` 1.100.0-nightly (860c29730 2026-11-16), `cargo
  +esp` 1.100.0-nightly (3acc79c0c 2026-11-05), `espflash` 4.7.0. Board
  Inkplate 5 Gen 2, ESP32 v3.1, 40 MHz crystal, 4 MB flash, MAC
  `d0:ef:76:05:69:98`, `/dev/ttyUSB0`.
- Build: `cargo +esp build --locked --release --example compact_probe
  --features compact-native16 --target xtensa-esp32-none-elf
  -Zbuild-std=core`. ELF SHA-256
  `ea7b0f9443d41fa948577a7964420323a0f0385a58fc978de05e162e04216b87`.
  A clean rebuild of the same commit reproduced this ELF hash.
- Flash: `espflash flash --port /dev/ttyUSB0 --baud 115200
  --non-interactive --skip-update-check
  target/xtensa-esp32-none-elf/release/examples/compact_probe` (log in
  [flash.log](flash.log)). Boot reported `Initialize: Ok(()); state=Idle`,
  4,194,304-byte PSRAM in Normal single-core 40 MHz mode, both 460,800-byte
  probe generations passed with `APP=false`, CPU clock 240,000,000 Hz,
  single core, Wi-Fi off, RTC WDT 30 s reset supervision, and no automatic
  panel power or scan.
- Each session reset to a fresh boot, sent `STATUS` (Idle), `BENCH COMPACT`,
  then `STATUS` (Idle). The board remained Idle throughout; only CPU
  encoding was measured. No panel power, bias, OE, GMODE, SPV or refresh
  was requested. The chart was drawn before `BENCH COMPACT`; the benchmark
  performs an untimed full-frame read warm-up before timing so all encoders
  start from equivalent cache state (see below).

## Encoder implementation

New opt-in feature `compact-native16` (implies `diagnostics`; production
API and explicit engine unchanged). New pure module
`src/compact_frame.rs`:

- Native8 row: 336 bytes = 320 active + 16 zero padding samples, in the
  validated 8-bit FIFO order (`memory[i ^ 2] = reverse_pixels(logical[319-i])`).
- Native16/SPH row: 672 bytes = 336 16-bit words (320 active SPH-low data
  words + 16 SPH-high padding words `0x0100`), with the 16-bit word-pair
  FIFO swap. Active word bits 0..7 are the same wire data byte as native8;
  bit 8 is SPH; bits 9..15 stay zero.
- Both encoders reuse the existing `FusedPhase` wire byte tables
  (`low[256]`, `high[256]`, 512 B each table pair) so the waveform phase
  values, right-to-left pixel order, two-bit lane reversal and fixed tails
  are identical to the production explicit stream. Existing explicit code
  is untouched except a read-only `wire_tables()` accessor and an opt-in
  feature gate for the test/reference `GrayPhase`.
- Active fill uses forward aligned source `u32` reads (two per 8-byte
  source chunk, matching #123), writes destination `u32` words in reverse
  chunk order, and uses an unaligned byte-loop fallback for non-4-byte-aligned
  source rows. Both functions are IRAM-resident on Xtensa
  (`#[esp_hal::ram]`) like the production explicit kernels. Destination
  alignment is checked before any store; fixed tails are initialized
  separately once per destination (`initialize_native8_tail` /
  `initialize_native16_tail`) and never modified by active fill.
- No allocator, no new staging buffers and no output whole-frame copy. The
  benchmark-only row sample log is a single `[u32; 720*9]` static
  (25,920 B, see allocation note below).

## Host verification

`cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`,
`cargo clippy --lib --tests --features compact-native16 -- -D warnings`,
`cargo test --lib --tests` and `cargo test --lib --tests --features
compact-native16` all pass. Default library suite: 183 tests (plus 3+5+5+11+1
integration tests); the new module adds 5 tests:

- every 16-bit Gray4 quad value across positions and phases, aligned and
  unaligned source, compared with the scalar `GrayPhase` reference,
  independent wire-order decoder and explicit FIFO layout;
- full real chart normal and inverted, all 9 phases × 720 rows;
- all-zero, all-one, alternating and asymmetric edge patterns, all phases;
- fixed tails preserved, destination alignment rejection, tail values;
- native16 active data matches the existing explicit stream bytes.

## Target ELF, IRAM and instruction audit

Exact ELF `ea7b0f94…216b87`:

| Item | Observation |
| --- | --- |
| Flash app size | 155,888 B (3.78% of 4,128,768 B partition) |
| `.text` / `.rodata` / `.data` | 90,271 B / 10,008 B / 1,672 B |
| `.rwtext` (IRAM) | 0x41b4 = 16,820 B |
| `.bss` | 0x68ec = 26,860 B (SAMPLES 0x6540 = 25,920 B + 940 B) |
| `.stack` link region | 0x2908c bytes (not a high-water measurement) |
| `fill_native8_active` | `.rwtext` 0x40084204, size 0x152 B |
| `fill_native16_active` | `.rwtext` 0x40084358, size 0x145 B |
| `WordKernel::fill`/forward | `.rwtext` 0x40084010 (0x54), 0x4008417c (0x86), fallback 0x400840f4 (0x87) |
| `warm_source_cache` | `.text` 0x400e5b68, 0x2d B |
| `producer_benchmark` | `.text` 0x400e2fd4, size 0x2b92 B |

Generated Xtensa code in the aligned paths uses two `l32i` source loads per
8-byte chunk, byte-table `l8ui` lookups into the DRAM tables, `s32i`
destination stores and no calls; the unaligned byte-loop path is separate.
The compact kernels are smaller than the explicit forward+fallback pair but
the dominant measured cost is the PSRAM source read (~61–62 µs/row), not
the output stores or lookup arithmetic.

Measured sizes: input 640 B per row from caller PSRAM; output 1,536 B
explicit, 336 B native8, 672 B native16; tables 2,560 B explicit
(2,048 B `WordTables` + 512 B wire tables), 512 B compact wire tables.
The 25,920 B static sample log is benchmark-only and not part of any
transport or production storage; the per-row output buffers are stack
objects (1,536/336/672 B) and validation uses one reference buffer at a
time.

## Device results

Both fresh-boot sessions produced **exactly identical** per-row and per-phase
values (raw logs [producer-bench.log](logs/producer-bench.log) and
[producer-bench-2.log](logs/producer-bench-2.log)). Percentiles are
nearest-rank over the row CCOUNT values; `p50/p95/p99` are 0-based sorted
indices as implemented. `row_us` is the sum of per-row CCOUNT deltas;
`wall_us` includes per-phase LUT setup and loop/timer overhead. CPU is
240,000,000 Hz.

| Encoder | Row CCOUNT mean / p50 / p95 / p99 / max | Per-row time | 720-row row_us / phase wall_us | 9×720 row_us / wall_us |
| --- | --- | ---: | ---: | ---: |
| Explicit 1536 B | 14,877 / 14,849 / 14,849 / 16,311 / 16,311 | 61.990 µs | 44,632 / 45,051–45,063 µs | 401,694 / 407,416 µs |
| Native8 336 B | 15,096 / 15,076 / 15,077 / 15,584 / 16,051 | 62.941 µs | 45,289 / 45,701 µs | 407,602 / 413,530 µs |
| Native16 672 B | 14,793 / 14,774 / 14,774 / 15,261 / 15,749 | 61.639 µs | 44,378–44,382 / 44,841–44,856 µs | 399,419 / 405,780 µs |

Setup and fixed-tail costs (measured separately per phase/encoder):

| Encoder | LUT setup per phase | 9-phase LUT setup sum | Tail init once | Output bytes | LUT bytes |
| --- | ---: | ---: | ---: | ---: | ---: |
| Explicit | 34,760–34,761 cyc (144.8–144.8 µs) | 312,848 cyc (1,303.5 µs) | 5,345 cyc (22.3 µs) | 1,536 | 2,560 |
| Native8 | 23,188 cyc (96.6 µs) | 208,692 cyc (869.6 µs) | 989 cyc (4.1 µs) | 336 | 512 |
| Native16 | 25,471 cyc (106.1 µs) | 229,239 cyc (955.2 µs) | 1,008 cyc (4.2 µs) | 672 | 512 |

The Native8/Native16 per-phase setup difference uses the same
`FusedPhase::new` constructor; it reflects measured codegen/layout effects,
not different table sizes. All per-phase row values for a given encoder are
the same to rounding (Native16 mean alternates 14,792/14,794 cycles; p99
alternates 15,261/15,749 cycles). The uncompressed explicit output is
still the fastest compact producer at 61.99 µs/row; native16 is only
0.35 µs/row (0.57%) faster, while native8 is 0.91 µs/row (1.47%) slower.

### Order-bias investigation and fix

The initial benchmark ran Explicit first immediately after chart drawing;
Explicit phase 0 showed p95 22,529 / max 26,356 cycles and mean 15,432 (while
phases 1–8 were 14,877/16,310), inflating its overall mean to 14,939. This
is consistent with dirty-cache writeback work from the preceding framebuffer
draw. A full-frame read warm-up before timing removed the bias: after the
fix all three encoders start from equivalent steady state, Explicit phase 0
matches the other phases, and the two fresh-boot runs are identical. The
pre-fix log (`ELF a5b40253…`, uncommitted warm-up-blind code) is retained as
[order-bias-before-warmup.log](logs/order-bias-before-warmup.log) for audit
only and is not used in the results table.

## Interpretation and decision impact

- **Negative producer result for compact encoders:** reducing the row from
  1,536 B to 672 B (56.25%) and halving destination stores does **not**
  materially reduce CPU producer time from changing PSRAM rows. At 40 MHz
  Normal PSRAM, source reads dominate (~61.6–62.9 µs/row); explicit and
  native16 are within 0.6%, and native8 is slightly worse. The LUT setup
  and output-size savings are real but small relative to per-row cost.
- The measured native16 producer floor is ~61.64 µs/row before any
  non-overlapped transport/reset/latch/handoff work. This is inside the
  ticket's ≤70 µs viability band but above the ≤50 µs strong-candidate
  band and above the 24–30 µs stretch floor. A sustained native row period
  must be measured with the detached finite-row transport and stop/reset
  path; two buffers cannot remove a sustained producer deficit.
- The existing explicit path's 79.625 µs in-block cadence has ~17.7 µs of
  headroom above this producer row cost. The independent reduced-filler
  control (77/75/72 µs rows) can therefore be compared later without
  changing producer code; do not infer native16 adoption from these
  producer-only numbers.
- This is host/device CPU evidence only. It does not establish PSRAM
  contention under concurrent DMA, physical CL/SPH/LE/CKV timing, analog
  rails, panel exposure, optical behavior or multicore qualification.
  Only the single-core, Wi-Fi-off, panel-off case was tested.

## Final exact-HEAD re-measurement (source `ca9d77b`, ELF `a30b5b38…15e88f2`)

The final branch build includes the shared sample-buffer refactor used by the
later native transport benchmark, so code layout shifted slightly while the
encoder logic stayed identical. Re-running the probe on a fresh boot gives the
authoritative final numbers (raw log:
[final-producer.log](../logs/final/final-producer.log)):

| Encoder | Row cycles mean / p50 / p95 / p99 / max | 9×720 row sum / wall µs | LUT setup / tail cycles |
| --- | --- | ---: | ---: |
| Explicit | 14,877 / 14,849 / 14,849 / 16,313 / 16,313 | 401,695 / 407,547 | 314,414 / 5,339 |
| Native8 | 15,107 / 15,078 / 15,078 / 16,540 / 16,540 | 407,893 / 413,498 | 215,325 / 505 |
| Native16 | 14,801 / 14,773 / 14,773 / 16,237 / 16,237 | 399,643 / 405,386 | 222,570 / 1,495 |

The conclusion is unchanged: native16/672 B is only ~0.5% faster than the
1,536 B explicit encoder, native8 is slower, and changing-PSRAM source reads
dominate producer cost. The earlier two-boot repeatability table and logs
remain above as historical evidence from commit `751512f`.

## Reproduction

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo clippy --lib --tests --features compact-native16 -- -D warnings
cargo test --lib --tests
cargo test --lib --tests --features compact-native16
. "$HOME/export-esp.sh"
cargo +esp build --locked --release --example compact_probe \
  --features compact-native16 --target xtensa-esp32-none-elf -Zbuild-std=core
sha256sum Cargo.lock target/xtensa-esp32-none-elf/release/examples/compact_probe
espflash flash --port /dev/ttyUSB0 --baud 115200 --non-interactive \
  --skip-update-check target/xtensa-esp32-none-elf/release/examples/compact_probe
# Fresh boot; confirm Initialize Ok/Idle and PSRAM Normal probes; send:
STATUS
BENCH COMPACT
STATUS
```
