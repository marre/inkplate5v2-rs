# Step 7: hybrid feasibility design (documentation/host-model only)

No hybrid code, powered mode switching, panel integration or production API
change is added. This is a feasibility design and an explicit recommendation
derived from the measured results.

## Recommendation

**Do not implement hybrid native16 integration under this ticket.** The
detached transport is negative/marginal-stop: overlapped-changing 6,480 rows
took 712,487 µs at 16 MHz (~109.7 µs/row mean; p99 37,710 cycles = 157.1 µs,
max 40,425 cycles = 168.4 µs), vs the measured explicit reduced-filler control
at the 72 µs in-block row target (521,631 µs for nine image phases, ~80.5
µs/row effective including the unchanged 209 µs slot gap per 24 rows, min
margin 152 µs). The native16 producer alone is ~61.7 µs/row (PSRAM source
fetch), so there is no path to the ticket's ≤70 µs sustained threshold without
changing the producer/cache regime; the clock sweep shows no benefit from
higher native CL in overlapped-changing mode and the PSRAM attribution
controls confirm source/cache fetch dominates. The reduced explicit filler is
the lower-risk positive candidate for separate waveform/panel review; no
optical authorization is implied by either result.

## Preserved boundaries (if revisited later)

- All 49 uniform/clean/park passes (the documented 48 clean frames plus the
  final park byte) stay on the proven explicit engine. Only the nine
  image passes could ever be compact if later measurements changed the
  decision; explicit waveform values, phase count, guard minima, PGOOD
  supervision, checked power lifecycle, fault latch, 500 ms discharge and
  shutdown remain unchanged.
- Two-slot ownership is mutually exclusive with explicit session ownership:
  one producer/owner per DMA arena, no concurrent rendering, single core,
  Wi-Fi off. No storage may be recycled after an uncertain stop; both arenas
  stay permanently quarantined until the terminal reset.
- **Clock management blocker.** `I2sParallel::new` consumes `I2S1`/DMA and
  retains the HAL clock guard with one requested rate (explicit = 32 MHz
  request, `CLKM_CONF 0x108102`, MCLK 64 MHz; native16 = 16 MHz request,
  `CLKM_CONF 0x104005`, MCLK 32 MHz; 13.33/8 MHz readbacks above). The pinned
  HAL has no runtime rate-change API on the owned guard, and the project rule
  forbids bypassing shared HAL clock management. A real in-boot hybrid would
  need an upstream HAL-supported reconfiguration or separate owned HAL
  instance, with exact readback verification at every transition; it cannot be
  done safely by writing `CLKM_CONF` directly in this BSP.
- **Checked transition design (not implemented).**
  1. Only from verified `Idle` between frames; no DMA pending, all pads
     detached/idle, explicit session ended and quiesced. Set state `Faulted`
     immediately; no retry on any transition failure.
  2. Stop/park: drive CKV/LE/data/CL low at the GPIO latch level before any
     selector change; hand off GPIO0/CL from the current signal to the next
     with the pad held driven low across `disconnect`/`connect` (the proven
     explicit/native detach ordering), then confirm known idle levels before
     enabling the next route.
  3. Reconfigure clock only through the reviewed/owned HAL mechanism; re-read
     `CLKM_CONF`, `SAMPLE_RATE_CONF`, `FIFO_CONF`, `CONF1`, start bits clear
     and the channel/profile fields before any TX_START; fail closed on any
     mismatch. No extra CL edges may be emitted during selector handover or
     clock change; PCNT/CKV checks must run across routing as in Step 4.
  4. Native idle differs from explicit idle (`0x0500` explicit idle word vs
     SPH-high/CKV-low/LE-low/CL-low native idle). Route order and latches must
     establish the target idle while outputs are held low/known; no hidden
     `TX_START` or idle word may be left in the DMA chain across modes.
  5. Fault/abort at every point: latch `Faulted`, attempt ordered quiesce and
     cleanup while retaining primary + cleanup evidence, verify standby,
     quarantine both arenas, keep fault latch and ownership; never return to
     Idle or rearm without a full external reset/reinitialization contract.
- Existing image arena is **not** claimed reclaimable: both engines would be
  linked together, so both arenas/descriptors remain allocated unless the
  explicit engine is removed or an independently reviewed overlay is proven.

## Actual linked SRAM / footprint (final ELF `fc52f35d…546c5`)

- `.bss` total `0x1d960` = 121,184 B; `.data` 4,616 B; `.stack` region
  70,808 B; `.rwtext` 18,060 B; `.text` 219,667 B; app flash segment
  285,280 / 4,128,768 B (6.91%).
- Explicit proven engine storage remains linked: `claim_storages_6BUFFER`
  `0x12000` = 73,728 B plus descriptor arrays (≈8.6 KiB + 0.6 KiB);
  `OPTICAL_TABLES` 2,048 B; `TIMING_BUFFER` 4,092 B.
- Compact native16 adds `NATIVE_MEMORY` 1,368 B (1,344 B two-slot arena +
  two 12 B descriptors), `ATTR_SCRATCH` 3,840 B bounded attribution scratch
  (4-row source tile + store-control words), plus benchmark-only `SAMPLES`
  25,920 B (row-period statistics; not a transport staging buffer). Output buffers in the
  benchmark/transport path are 1,536 B explicit, 672 B native16, 336 B
  native8; no heap allocator is installed.
- Therefore a 72 KiB savings claim is explicitly rejected while both paths
  are linked. A future implementation would need a removal/overlay plan and
  exact linked-size report before claiming any SRAM reclamation.

## Remaining gates for any future revisit

Fresh optical waveform/exposure review, analog/setup-hold/edge qualification,
the XSTL 240-vs-320 period conflict, HAL runtime clock-ownership support,
independent hardware routing/PCNT re-qualification, and explicit maintainer
authorization for powered/optical testing. None is claimed here.
