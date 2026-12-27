# Multicore qualification — issue #103 (experimental, panel-off) device evidence

Date: 2026-12-26 UTC / 2026-12-27 local. Board: Inkplate 5 Gen 2, ESP32 revision
v3.1, 40 MHz crystal, 4 MB flash, MAC `d0:ef:76:05:69:98`, CH340 on
`/dev/ttyUSB0`. Source: merge commit
`78bbfe9ba9306c57fe8301333919dc2e84a6aa38` (`diag/multicore-qualification`
including `7a5fb7e` render/deadline fixes and current `main`); exact
diagnostic ELF SHA-256
`89531edfbe62eb15f561f8e6d815d182f924c754776815175cedec35f8c1e3fd`
(`/tmp/inkplate-pr107/multicore_probe-merged.elf`), Cargo.lock SHA-256
`bc56f54c0760b07bbe9b61f0717218f45d9b97d5835d5c11982a0f0ab4e76cfe`,
toolchain rustc/cargo `+esp` 1.100.0-nightly (860c29730 2026-11-16), espflash
4.7.0. Exact identities are in [identity.txt](identity.txt).
Placement audit passed with addresses matching the previous ELF
([placement.txt](placement.txt)).

## Host and target checks

Before device runs, the merged source passed `cargo fmt --check`, Clippy and
tests across default, `diagnostics`, `defmt` and `defmt,diagnostics`
features, the Python `docs/evidence/multicore` tests, and the complete ESP32
target matrix (library check, demo/diagnostics/HIL/Embassy/defmt builds and
the panel-off multicore probe build).

## Flashing and safety

The exact ELF was flashed with espflash 4.7.0
([flash.log](flash.log)) while the separate config-storage test layout from
PR #121 was installed (`ink_cfg` preserved; the probe does not access it).
The pre-session full 4 MB backup remains
`/tmp/inkplate-pr107/flash-before.bin` (SHA-256
`385ed84c092800d2a5d6c77f30ae3c979c24cc6c017bb9304798f9f818a8f934`) and the
original stock backup remains `/tmp/inkplate-b4c27ce/original-flash.bin`
(SHA-256 `926c5bd6b108dd437952912527d087fffd78ea29e35ecb997d30e0c97d40dbe3`).
Every run used a fresh reset/boot and explicit `ARM` command. No bias, OE,
GMODE or SPV was requested; no automatic operation ran at boot; no panel
power was applied.

## Executed non-soak matrix (97 fresh boots)

All 97 captures are in [logs/](logs/) after only stripping leading
CH340/reset noise and normalizing line endings. Per-log status and rejection
reasons are in [logs-status.txt](logs-status.txt). 81 captures passed the
standard checker; 16 completed with a candidate `Logic: Err` and are
rejected by the standard checker as required.

| Stage | Result |
| --- | --- |
| Memory, Evenodd: SINGLE/IDLE/STRESS/RENDER/CPU/IRQ × 3 boots | 18/18 passed |
| Memory, LOWHIGH: IDLE/STRESS/RENDER/CPU/IRQ × 3 boots | 15/15 passed |
| Logic IRQ/POLLED, NORMAL+INVERT (Evenodd + LowHigh: 44 runs) | 28 passed; 16 STRESS/RENDER rejected (see below) |
| P1.7/GPIO34 fixture IRQ: SINGLE/IDLE/STRESS/RENDER/CPU/IRQ Evenodd + IDLE/STRESS/RENDER/CPU/IRQ LowHigh | 11/11 passed |
| Deadline fixture IRQ: SINGLE/STRESS/RENDER/CPU/IRQ Evenodd + STRESS/RENDER/CPU/IRQ LowHigh | 9/9 passed with expected `CycleRefill { frame: 0, block: 0, ProducerLate }` and verified fail-closed cleanup (`DmaUnconfirmed` pending-stop retained) |

Memory runs reported 8 PRO passes each; multicore modes observed 50 handler
map episodes per boot; SINGLE reported none; APP progress was positive for
every active workload; RENDER progress was 72 units per pass (144/216/288
units for 2/3/4 passes). PRO 4 KiB chunk maxima spanned 628.4–20,189.1 us
(RENDER contention), gap maxima 0.12–21.44 us.

Passed logic-only minimum margins (us) by mapping/workload; all reported 30
blocks, masks `2/2/10/10/2/2`, positive finite margin, late <= 9 us and
handoff <= 190 us:

| Workload | Evenodd IRQ | Evenodd POLLED | LowHigh IRQ | LowHigh POLLED |
| --- | ---: | ---: | ---: | ---: |
| SINGLE (Normal mapping) | 254/255 | 254/254 | — | — |
| IDLE | 226/226 | 226/225 | 254/254 | 254/254 |
| CPU | 87/86 | 88/86 | 117/117 | 118/117 |
| IRQ | 225/225 | 225/225 | 254/254 | 254/254 |

### Candidate failures (STRESS and RENDER contention)

All 16 completed with `Completed: operation_ok=false; reset required; no
retry`, terminal `state=Faulted` and cleanup evidence preserved; none
produced a corrupt memory or unexpected reset result. The unchanged
production logic guard rejected the contended producer:

- STRESS Evenodd (IRQ and POLLED, NORMAL/INVERT): `CycleRefill { frame: 0,
  block: 1, reason: ProducerLate }`, link ~3210–3232 us, refill ~3156–3177
  us.
- STRESS LowHigh (IRQ and POLLED): three block-1 `CycleTiming Handoff`
  failures (`us=2131–2132`); INVERT IRQ hit `CycleRefill ProducerLate`
  (link 2119 us / refill 2056 us).
- RENDER Evenodd (IRQ and POLLED, NORMAL/INVERT): `CycleRefill { frame: 0,
  block: 16, reason: ProducerLate }`, link ~2013–2027 us, refill
  ~1987–2001 us.
- RENDER LowHigh (IRQ and POLLED, NORMAL/INVERT): `CycleRefill { frame: 0,
  block: 10, reason: ProducerLate }`, link ~2097–2099 us, refill
  ~2055–2058 us.

These are qualification results, not harness failures: the probe reaches
its unchanged producer guard and terminal cleanup. No production guard,
waveform, check or timing parameter was changed.

## Not yet executed / limits

- SOAK (60 × >=5 s windows) was not run for any mode/mapping. Fixture is
  protocol-rejected under POLLED and was run only under IRQ.
- The probe tests one routed image phase, not a full 58-frame scan; fixture
  is a retained-event fixture, not proven asynchronous mid-DMA stimulus.
- No optical, analog, scope or logic-analyzer measurement; no powered
  refresh or fault injection in this probe. Single-core remains the only
  supported mode; STRESS/RENDER contention currently fails the
  logic-only producer deadline in both mappings.
- One recorded 4 MiB unit only. Independent Codex review and exact-head CI
  remain merge gates.

## Producer phase breakdown follow-up (diagnostics only)

A separate panel-off follow-up adds the diagnostics-only `PRODUCER` operation
and nine fresh-boot profiles (SINGLE Normal; IDLE/CPU/STRESS/RENDER ×
Evenodd/LowHigh) on top of `1fe19f4` in `b9d7fe5`; exact ELF SHA-256
`033b198d4e9111c4df9d2f893aa0382888401476043c6aaf76129568beb12a6e`.
See [producer/README.md](producer/README.md) for method, phase decompositions,
raw controls, instrumentation-overhead caveats, consecutive slow-block
sequences and raw logs. It is diagnostic attribution only and does not change
the qualification results above or the unchanged production guards.
