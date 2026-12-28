# Issue #138: compact native16 BCK image transport and reduced explicit filler

Status: **experimental feasibility/measurement ticket — measurement complete
on the experimental branch, draft PR open; no merge/production claim.** No
production engine, public API, waveform, power lifecycle or guard was changed.
No panel bias/OE/GMODE/SPV or powered mode switching is authorized or claimed.
Digital logic-only evidence and host/target benchmarks are distinct from
physical timing, analog rail and optical qualification.

Latest follow-up measurement source: commit
`7a654193c036130481c1e424fe5ac4c8e8af8da2`, branch
`experiment/138-compact-native16`, matched 40 MHz ELF
`2abd9c091aeadfa287614898cb3d4dba70124aab195ef28317fcb3d180defbbb`
(`compact-native16`) and 80 MHz diagnostic ELF
`1ae58209e51d71bf1b0527373f7acd42a184f8ea95d2246d3d7e79c910d4ebaf`
(`compact-native16,compact-psram80`). Identity, toolchain, lock hash, ELF
sections/symbols and raw serial/flash logs:
[80 MHz follow-up identity](psram80/logs/identity.txt) and
[evidence record](psram80/README.md). The prior exact 40 MHz P1/attribution
milestone source `7dace114e471c096f70f54a02d86a36e2cfe897b` and ELF
`fc52f35d632127d792efebf730fa329cc76c7e4c65aefad3bceea9d91fa546c5`
remain archived under [final identity](logs/final/identity.txt).

This page is the working record for issue #138. It records the baseline and
source audit first, then the milestones in ticket order, including negative
results and remaining limits.

## Baseline identity

| Item | Value |
| --- | --- |
| Base `main` SHA | `fb564ebffa73996eefbab53aa8a7f8c8b1cdbfd8` |
| Experimental branch | `experiment/138-compact-native16` |
| Toolchain (`rustc +esp`) | `1.100.0-nightly (860c29730 2026-11-16)` |
| Cargo (`+esp`) | `1.100.0-nightly (3acc79c0c 2026-11-05)` |
| `espflash` | `4.7.0` |
| Root `Cargo.lock` SHA-256 | `53f8fff2259a256fd16c07c9546d4c08cca3f89f232751063a795650cba86e66` |
| Host baseline | `cargo fmt --check` clean; `cargo test --lib --tests` passes |

The root `Cargo.lock` is untracked on `main`; an exact copy is archived with
this evidence directory. Dependencies are pinned by `Cargo.toml`:
`esp-hal =1.3.0` (crate checksum
`e4674fd3b84d1c4bc941ce78d18961aca1121f80de7b339de87929b40541f88f`, release
commit `7d67ff7`), `esp-bootloader-esp-idf =0.7.0`, and PAC `esp32 =0.43.0`
(checksum `72ddbdc27ce06bcd2898e3cd34d71bebe18aef6684f77cf72dd8cba222ed31b8`).

## Progress

- [x] **Baseline and source audit** (commit `04b26ab`): pinned main/lock/
  toolchain, revisited prior evidence, audited pinned esp-hal 1.3.0 / PAC /
  ESP-IDF v5.4.2+v4.4.8 classic-ESP32 I2S/i80 clock, lane, reset, FIFO,
  descriptor and callback semantics (above).
- [x] **Step 2: compact encoders and producer-only benchmark** (initial commit
  `751512f`, initial ELF `ea7b0f94…216b87`; final exact-HEAD rerun in
  [final producer log](logs/final/final-producer.log)): host-verified 336-byte
  native8 and 672-byte native16/SPH encoders; full-frame changing-PSRAM device
  benchmark repeated on two fresh boots. Details and negative producer result:
  [producer evidence](producer/README.md). Final exact-HEAD 9×720 row sums:
  explicit 401,693 µs, native8 407,621 µs, native16 399,402 µs (native16 only
  ~0.5% faster than explicit; PSRAM source reads dominate).
- [x] **Step 3: detached native16 finite-row transport**:
  [detached transport evidence](detached-transport/README.md). Final 16 MHz
  9×720 overlapped-changing 712,487 µs (~109.7 µs/row mean, p99 157.1 µs,
  max 168.4 µs); sequential 801,880 µs (~123.5 µs/row); prefilled floor
  39,338 µs for 720 rows (~54.4 µs/row). Decision: **negative/marginal-stop**
  (>70 µs marginal threshold; descriptor/reset savings upper-bounded far below
  the needed reduction; full reset preserved).
- [x] **Step 4: routed logic-only native16 qualification**:
  [routed logic evidence](routed-logic/README.md). 1, 2, 32, 720 and 6,480
  changing rows pass normal/inverted and repeated cold boots with per-row
  `CL=336`, `SPH-low=320`, `LE=1` and exact expected `D0/D1` gated counts,
  selector-handover CL checked with the counter running, verified release and terminal Faulted.
  Diagnostic instrumentation makes routed 6480 rows 2,438,640 µs vs detached
  712,487 µs (3.42×, corrected from an earlier arithmetic slip), not a production timing result; no analog/optical claim.
- [x] **Follow-up: focused PSRAM bottleneck attribution**:
  [PSRAM attribution evidence](psram-attribution/README.md). Rotated-order
  same-build controls: changing PSRAM explicit encode 62.02 µs/row vs
  read-only aligned checksum 50.69 µs, copy 51.52 µs, warm/repeated cached
  encode ~20.0 µs/row, SRAM checksum 8.80 µs, store-only 3.53 µs; 4-row SRAM
  staging end-to-end 71.53 µs/row (+15.0%) is a net loss. Cold-after-draw
  720-row pass retained (+2.55 µs/row mean, p99 101.8 µs); 3 rotations
  repeatable. Active explicit production-control max refill 1501 µs, min
  margin 335 µs; native16 active-DMA producer mean 61.78 µs vs CPU-only
  61.63 µs. Largest actionable cost is PSRAM/cache source fetch; no narrow
  code-only optimization identified (no-op/no-go; 80 MHz historical context
  only, no production clock change).
- [x] **Step 5: explicit reduced-filler control**:
  [reduced filler evidence](reduced-filler/README.md). Final 9-phase 270-block
  rows wall and minimum margins: baseline 79.625 µs target 571,045 µs / 335 µs;
  77 µs 554,031 µs / 272 µs; 75 µs 541,070–541,071 µs / 224 µs; 72 µs
  521,631 µs / 152 µs. All guards/deadlines preserved, max late 1 µs, max
  handoff 188–191 µs, pads pass, verified cleanup; repeated boots match.
  Decision: **positive lower-risk candidate** (72 µs saves ~8.65% of the nine
  image row groups; separate waveform/optical qualification still required).
- [x] **Step 6: native clock sweep and comparison**:
  [clock sweep evidence](clock-sweep/README.md). Readback-verified 16 MHz
  (`CLKM_CONF 0x104005`), 13.33 MHz (`0x104006`) and 8 MHz (`0x10400a`) with
  identical profile registers; prefilled floor scales 54.43→56.30→70.77 µs,
  but overlapped-changing 6,480 rows stays ~712.5 ms at every clock
  (producer-bound); native8 transport stopped after encoder measurement, no
  split 320+16 investigation (prerequisites not met).
- [x] **Step 7: hybrid feasibility design/host model**:
  [hybrid design](hybrid-design.md). No hybrid implementation or powered mode
  switching. Documents the HAL-owned runtime-clock blocker, checked transition
  sequence/idle/fault rules, actual SRAM (`.bss` 121,184 B; explicit 73,728 B
  arena plus native `NATIVE_MEMORY` 1,368 B and attribution scratch 3,840 B
  remain linked — no 72 KiB reclaim claim) and recommendation to prefer the reduced explicit filler candidate.
- [x] **Follow-up: 80 MHz Normal single-core PSRAM diagnostic A/B**:
  [80 MHz evidence](psram80/README.md). Opt-in `compact-psram80` selected HAL
  `PsramCacheF80mS80m` (80 MHz PSRAM, flash family F80m unchanged from matched
  baseline) only in `compact_probe`; `PsramSize::AutoDetect` and Normal mode
  retained, no raw clock/size writes. Preflight verified ESP32 rev v3.1, 4 MB
  flash, 4,194,304 B mapped capacity, 3 identical cold-boot readbacks per
  profile and full 4 MiB mask probes; partition fit 7.28%; device restored to
  40 MHz default after runs. Matched exact 40/80 ELFs:
  producer explicit 61.99→42.24 µs/row, native16 61.63→41.93 µs/row, native8
  62.94→43.19 µs/row (ranking unchanged; source-bound). PSRAM controls:
  changing checksum 50.73→30.98 µs, copy 51.52→31.77 µs, warm/SRAM encode
  unchanged ~20.0 µs, staged 71.53→51.75 µs (still loss vs direct), tile
  encode-only 20.32 µs plus 334.8→206.9 ms staging, cold-after-draw retained
  (80: 43.49 vs 42.20 µs mean, p99 62.09 µs). 16 MHz native16 detached
  prefilled floor unchanged 54.62 µs, overlapped-changing 109.83→90.07 µs/row
  (still over 70 µs threshold, no-go; no 8/13.33 clock rerun needed).
  Explicit reduced-filler 80 MHz passed all targets 79.625→50 µs normal/invert
  and exact fresh-boot repeats: baseline 570,672 µs / margin 807 µs, 72 µs
  521,268 µs / 625 µs, 60 µs 443,512 µs / 337 µs, 52 µs 391,673 µs / 147 µs,
  50 µs 378,699 µs / 98 µs; refill p50/p95/p99/max 1018/1020-21/1021/1023-24
  µs, max late 0, handoff 188-190 µs, pads/cleanup pass, terminal Faulted.
  Conservative useful candidate if #91 qualifies profile: 60 µs (saves 127
  ms of nine-phase scan; derived full-refresh ~2.50→2.38 s). 80 MHz appears
  stable enough to merit separate #91 profile qualification, not a production
  claim. All earlier 40 MHz negative conclusions preserved.

Final source and host checks (source `7a65419`): `cargo fmt --check` clean;
195 default host tests and 197 host tests with `compact-native16` pass; clippy
`-D warnings` clean for the compact feature; target builds of `compact_probe`
pass for both `compact-native16` and `compact-native16,compact-psram80` (one
pre-existing dead `parallel` field warning). CI workflow adds host compact
feature checks and both target `compact_probe` builds. Earlier 40 MHz
milestone host checks above were 195/197 with the same clean clippy; the exact
40 MHz ELFs and raw logs tied to source `7dace11` remain archived.

## Scope and non-goals (from the ticket)

- Full-frame only; exactly two active producer/DMA slots, no triple buffering;
  single core, no concurrent rendering, Wi-Fi off.
- Preserve existing waveform values/phase count, fixed 58-frame plan, PGOOD
  handling, checked power lifecycle, bounded waits, no automatic retry, fault
  latch, 500 ms discharge and shutdown.
- Preserve fresh EOF/error/descriptor evidence distinct from transmitter drain
  and confirmed stopped ownership. `TX_IDLE` under `TX_STOP_EN=0` is not a
  standalone progress/completion indication (the native16 profile uses
  `TX_STOP_EN=1`, which must be audited separately, not equated).
- No log output in the critical transfer path; no new large staging buffers;
  no parameter/data import from restricted sources.
- No scope or logic analyzer is available. PCNT counts cannot prove setup/hold,
  duty cycle, skew or analog exposure. The XSTL 240-period vs functional
  320-period conflict remains unresolved.
- No powered mode switching or production integration under this ticket.
- The existing multicore qualification (#103/#107/#124/#108) is not reopened.

## Historical revisit

| Source | Relevant observation | Implication for #138 |
| --- | --- | --- |
| #39–#55 native8 | 8-bit I2S1 LCD rows, BCK as CL, SPH/LE/CKV direct GPIO; EOF vs TX_IDLE and IRAM/guard experiments; #53 final ordinary refresh 4.019 s / encoded 3.475 s. Native8 remained limited by SPH release phase at the 320th CL edge, not intrinsically by the 336-byte payload. | Native8 is a compact *representation*. Its transport is secondary and only considered if native16 succeeds and deterministic SPH is found. |
| #65–#69 explicit/native16 | Explicit `TX_STOP_EN=0` fixed the multi-row freeze (`CONF1 0x189 → 0x89`). Native16 logic 1/2/32/720-row runs passed exact 336/320/1 counts with `I2S1O_BCK` CL; SPH was in the 16-bit data stream and CKV/LE stayed CPU GPIO. A combined full reset omission failed at row 1 (#69). Descriptor reuse saved ≈3.9 µs/row in preparation. The 80.5 µs/row native figure was PCNT/instrumented diagnostics, not comparable to ordinary production. | Native16 BCK is the primary candidate: 672 B/row (56.25% less DMA payload than explicit 1536 B), SPH embedded, CL hardware. Finite per-row reset/start/stop and ownership are the cost and risk; start from the proven full reset/stop/start sequence. |
| #70/#73/#82 evidence | LUT4 positioned word encoder; 24-row two-slot shared-filler image cadence: 79.625 µs row (1911 µs block, 2120 µs slots, 209 µs nominal gap); 40 MHz full changing PSRAM inputs stayed within the 1911 µs budget only after #123. #129 observed `Handoff` at target+11..20 µs under multicore paced runs (pre-start spin overshoot), with healthy fill margins. | Re-measure a same-build single-core control. `LAUNCH_LATE_US=20`/`SPIN_LATE_US=10`/gap ≤250 µs are software envelopes, not panel requirements (see `launch-handoff-analysis.md`); reduced-filler work must preserve them and all other guards. |
| #84/#99/#100 | Consolidated explicit 16-bit driver; simple IRQ scan path; native/experiment surfaces retired. | Keep production engine/API unchanged; put experiments behind a new opt-in feature and dedicated example. |
| #123 forward word loads | Aligned source u32 loads with reversed destination traversal improved the 24-row refill by ~101–112 µs; single-normal logic max refill 1536 µs / minimum margin 336 µs; paced baseline 1637/235. | Use the same forward aligned u32 source-load pattern for the compact encoders. Compare against the current production explicit encoder from the same immutable Gray4 PSRAM source. |
| #124/#129/#134 | LowHigh multicore paced runs abort pre-start with 11–20 µs lateness; level-4 WDT-3.15 handler preemption is the leading explanation; guard-policy decision remains open. | Out of scope here: single-core only, no concurrent rendering; no guard relaxation. Reduced-filler control must stop on producer lateness/guard failure. |
| Appendix A (2026-12-27 research) | Derived model (not new measurements): native row shift = 336/f MHz plus at least 3 µs latch guards; native16 bandwidth model 32 MB/s at 16 MHz vs explicit 64 MB/s; projections 1.874–2.042 s full refresh depend on unchanged setup/shutdown and optical equivalence. FastEPD/i80 sources show asynchronous transaction interfaces and callback semantics, not four physical buffers or reset-free transfer. | Measure producer and detached transport before accepting projections. Treat all modeled row/frame numbers as hypotheses until measured. |

## Classic ESP32 I2S/i80 backend source audit

References were read at exact revisions as behavior references only; no code,
register sequence or table was copied. Provenance remains original Apache-2.0
code plus the existing MIT waveform notice.

| Reference | Revision / identity | Inspected files |
| --- | --- | --- |
| `esp-hal` pinned dependency | crates.io `esp-hal` 1.3.0, checksum `e4674fd3…f88f`, release commit `7d67ff7`; local registry `~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/esp-hal-1.3.0` | `src/i2s/parallel.rs`, `src/dma/engine/i2s.rs`, `src/dma/mod.rs`, `src/i2s/master/mod.rs`, `src/i2s/clocks/v1.rs`, `src/clock/dividers.rs` |
| PAC `esp32` | crates.io `esp32` 0.43.0, checksum `72ddbdc2…31b8` | `src/i2s0/{clkm_conf,conf,conf1,conf2,conf_chan,fifo_conf,sample_rate_conf,lc_conf,int_raw,state,out_link}.rs` |
| ESP-IDF v5.4.2 | tag `b887a94bc2f5288bf219c4c0021f2c32cfe6a9c1` (Apache-2.0, behavior reference only) | `components/esp_lcd/i80/esp_lcd_panel_io_i2s.c` SHA-256 `b88af490…a9766`; `components/hal/esp32/include/hal/i2s_ll.h` SHA-256 `5eb14122…1178e3`; `components/soc/esp32/lcd_periph.c` SHA-256 `c5f3cfc9…9e5831`; `components/soc/esp32/include/soc/soc_caps.h` SHA-256 `2b25a5d3…f8b5b7` |
| ESP-IDF v4.4.8 | tag `aeb89a48e06151c0a26fef237f3eda4475c71deb` (Apache-2.0, behavior reference only) | `components/esp_lcd/src/esp_lcd_panel_io_i2s.c` SHA-256 `561b8e78…8500bce` |
| Classic ESP32 TRM v5.9 | existing repository references (chapter 6 GPIO matrix, chapter 22 I2S, reserved OUT_LINK bit 31) | as documented in `docs/esp32-guidelines.md`, `docs/i2s-transport.md` |
| Historical BSP native8/native16 branches | own repository commits `6f9c8e3`, `77652ec`, `91082ef`, `ae6cd00`, `99a50ff` | archived code and hardware records; no restricted source |

### Clock ownership and word/BCK rates

- HAL `I2sParallel::new_internal` configures the peripheral with
  `i2s.setup(frequency, pins.bus_width())`, connects the DMA channel and WS
  pin, and retains `PeripheralGuard` plus `I2sDirClkGuard::request_tx(...)`.
  The shared clock tree is written only through HAL
  `ClockTree::with(... configure_mclk(...))`.
- HAL `calculate_clock` uses MCLK = 2 × requested rate and sets BCK divider
  `2` for 8-bit / `1` for 16-bit. The explicit engine requests 32 MHz to get
  MCLK 64 MHz; the measured/read-back explicit `CLKM_CONF=0x00108102` decodes
  to `N=2`, `B=1`, `A=2` (`2 + 1/2 = 2.5`, 160 MHz / 2.5 = 64 MHz) with
  `CLK_EN=1`.
- Historical native8 used request 16 MHz with `SAMPLE_RATE_CONF=0x00208082`
  (8-bit, BCK divisor 2; read-back clock divider 5 = 32 MHz MCLK); historical
  native16 used request 16 MHz with the 16-bit profile
  `SAMPLE_RATE_CONF=0x00410041` (bits=16, BCK divisor 1) and read back
  `CLKM_CONF=0x00108102` in the #70-era profile was for the explicit 32 MHz
  build; the native16 counts of 336 clocks/row are historical hardware
  evidence, not a measured frequency.
- For #138, the HAL constructor remains the owner of the shared clock guard;
  a local profile may change only I2S-local fields (`CONF2`,
  `SAMPLE_RATE_CONF`, `FIFO_CONF`, `CONF1`, `CONF_CHAN`, `CONF`, `TIMING`)
  and must read back and verify `CLKM_CONF` with the HAL-computed fields.
  We do not write `CLKM_CONF` or system clocks. BCK phase/frequency for
  native16 must be read back and counted per row before trusting a timing
  model; the historical `I2S1O_BCK` route is preserved as the baseline.

### Lane map and routing differences

- HAL `parallel.rs::data_out_signal` uses an offset of 8 for 16-bit on I2S1
  (`I2S1O_DATA_8..23`) and 0 for 8-bit (`I2S1O_DATA_0..7`). Historical native8
  and the explicit 16-bit engine already use these mappings.
- Native16 plan: logical word bits 0..7 → D0..D7 → `I2S1O_DATA_8..15`;
  bit 8 → SPH → `I2S1O_DATA_16`; CL → `I2S1O_BCK`; CKV/LE stay direct GPIO
  (GPIO32/GPIO2). This matches the historical passing native16 probe
  (`NATIVE_DATA`, `OutputSignal::I2S1O_BCK.connect_to(&cl)`), not the explicit
  DATA19 CL lane.
- ESP-IDF v5.4.2 i80 differs usefully as a reference: it connects 16-bit data
  lanes starting at `data_sigs[i + 8]`, routes `wr_sig = I2S1O_WS_OUT_IDX`
  with optional inversion, sets bit mode 32 for commands and 16 for color
  data, and expands 8-bit/16-bit color words into 32-bit FIFO slots
  (`SOC_I2S_TRANS_SIZE_ALIGN_WORD=1`). It is not a drop-in classic-ESP32
  recipe for our profiles. In particular, ESP-IDF issue #18916's
  word-expansion/callback report is not generalized to our 336-byte row;
  we will verify the actual `I2S1O_BCK` path and counts on the board.
- HAL `connect_to` uses peripheral output enable (`OEN_SEL=0`); historical
  native16 notes that `I2S1O_BCK`'s peripheral OE is tied high, so clearing
  `GPIO_ENABLE` does not release GPIO0 while BCK is selected. Detach must keep
  GPIO0 driven low through the selector handover to GPIO (preloaded low), then
  release, and PCNT must be paused before tri-stating so the board pull-up is
  not counted as an extra clock. The explicit custom lane helper instead
  selects software OE (`OEN_SEL=1`); native16 routing will keep the
  historically proven public HAL route/handover baseline and record the
  selector/OE readbacks.

### Register write set and readback contract

| Field / register | Explicit 8-bit word stream (production) | Historical native16 profile | Notes |
| --- | --- | --- | --- |
| HAL constructor request | `Rate::from_mhz(32)` | `Rate::from_mhz(16)` | HAL owns MCLK/clock guard; 32→MCLK 64 MHz, 16→MCLK 32 MHz |
| `CONF2` (bit5 `LCD_EN`) | `0x20` | `0x20` | LCD mode, no WRX2/SDX2 |
| `SAMPLE_RATE_CONF` | `0x0041_0041` | `0x0041_0041` | 16-bit TX/RX, BCK divisor 1 |
| `FIFO_CONF` | `0x0019_3820` | `0x0019_3820` | data_num 32, FIFO modes 1, `DSCR_EN` |
| `CONF1` | `0x89` (`TX_STOP_EN=0`) | `0x189` (`TX_STOP_EN=1`) | explicit multi-descriptor freeze forced clear; native16 was proven with auto-stop set in per-row transfers |
| `CONF_CHAN` | `9` | `9` | mono/right-first channel fields |
| `CONF` | TX/RX mono and right-first | same | no start bits |
| `TIMING` | `0` | `0` | |
| `LC_CONF` per start | `0x0a00` | `0x0a00` | bits 9/11 descriptor/data burst, no auto-writeback, EOF mode 0, no owner check |
| Start/stop sequence | full reset, stale `INT_RAW` check, `OUT_LINK` addr/start, FIFO-ready `TX_REMPTY`, nominal 1 µs guard, `TX_START`; completion requires fresh `TOTAL_EOF`, no `OUT_DSCR_ERR`, TX idle, link stop, `TX_START` clear, bounded stopped predicate, fence, final EOF descriptor | preserve the proven per-row full stop/reset/start; one finite row transfer per start/stop; audit the same completion/ownership predicates | Different `TX_STOP_EN`/profile semantics; do not transfer TX_IDLE conclusions between them without verification |

### Reset, FIFO, descriptor and callback semantics

| Operation | PAC field / location | Behavior in pinned HAL and ESP-IDF reference | Native16 baseline plan |
| --- | --- | --- | --- |
| TX engine reset | `CONF.TX_RESET` bit 0 | HAL `tx_reset(sample_period_cycles)` holds reset for ≥1 I2S module clock; otherwise next transfer sends no data / TX_IDLE stays set. ESP-IDF i80 calls `tx_reset` per transfer start. Explicit uses a 1 µs guard. | Keep full reset with ≥1 µs guard before row start (structural baseline). |
| TX FIFO reset | `CONF.TX_FIFO_RESET` bit 2 | HAL constructor/setup and i80 init; explicit `reset_stopped_with` pulses it. | Keep in baseline; test component omission later only in isolated detached diagnostics. |
| DMA out reset | `LC_CONF.OUT_RST` bit 1 | HAL DMA `do_prepare` toggles it; i80 init resets it; explicit pulses it in `reset_stopped_with`. | Keep in baseline; audit individual components one at a time after baseline passes. |
| Link stop/start | `OUT_LINK.OUTLINK_STOP`, `OUTLINK_START`, `CONF.TX_START`, `INT_CLR` | HAL DMA start sets `outlink_start` and later tx start; ESP-IDF waits for `OUT_EOF` then stops/starts per transaction; our explicit requires fresh `TOTAL_EOF` + `TX_IDLE` + no descriptor error, link stop, `TX_START` clear, bounded stopped check and fence; timeout retains pending ownership. | Preserve. A timeout is not proof DMA stopped; never recycle uncertain storage. |
| Descriptor preparation | `DmaDescriptor`: 12 bytes, flags size bits 0..10, length bits 12..22, `SUC_EOF` bit 30, `OWNER` bit 31 | HAL `reset_for_tx` sets owner DMA and EOF flag; explicit resets size/length/buffer/next and checks internal-DRAM address/alignment; expected final EOF descriptor is verified via `OUT_EOF_DES_ADDR`. | Keep finite descriptor(s) (one/two row slots only), no circular list, no auto-writeback; validate addresses/flags before start. |
| FIFO readiness / drain | `INT_RAW.TX_REMPTY` bit 5, `TX_IDLE` bit 0 state, `OUT_EOF` bit 12, `OUT_TOTAL_EOF` bit 16, `OUT_DSCR_ERR` bit 14 | HAL uses `TX_REMPTY` before `TX_START` and notes TX_IDLE can stay set for one sample period after start. ESP-IDF uses `out_eof_mode=1` and waits only for `OUT_EOF` in its ISR (not a final physical edge proof). Explicit uses `out_eof_mode=0` and waits for `OUT_TOTAL_EOF && TX_IDLE`, with separate `TX_REMPTY` prestart. | Preserve distinct FIFO-ready, completion, drain/idle and stopped checks. `TX_STOP_EN=1` native16 must be validated on board; do not assume ESP-IDF `OUT_EOF` semantics apply to our profile. |
| Callback/queue | ESP-IDF `i80` OUT_EOF ISR callback + `trans_queue_depth=4` | Shows asynchronous transaction interface, not four physical row buffers and not a final pin-edge guarantee (issue appendix). Our design has no callbacks in the row path and uses bounded polling; any future bounded notification must not treat EOF as a pin edge. | Keep no callback/logging in critical transfer path. |

The historical native16 full-reset omission failed at row 1 (issue #69 notes);
the baseline therefore keeps the complete reset sequence. Individual reset
components (TX engine, FIFO, DMA, link/descriptor reuse) will be isolated
only in detached diagnostics after the baseline passes, never by weakening
checks or reusing uncertain storage.
