# Consolidated integration evidence

Exact validated source: `a7e70e3` (`integration/merge-ready-bsp`).

## Builds

- Diagnostics ELF (`--features diagnostics`): `/tmp/inkplate-a7e70e3/demo-diag`,
  SHA-256 `c8abecdb9d12d5d294af6ac70f267c79874f840d9c738c36aa7b830940d2db15`,
  app/part 163,664 / 4,128,768 bytes (3.96%); `.text` 98,053 B, `.rwtext`
  9,340 B, `.rodata` 7,100 B, `.data` 1,732 B, `.bss` 89,940 B, `.stack`
  region 104,936 B.
- Ordinary demo ELF (`--features demo`): `/tmp/inkplate-a7e70e3/demo`,
  SHA-256 `65903e4e0ed5c29d4e843ab0d66434acb34164a8050def85fb74cbcf875238e9`,
  app/part 150,736 / 4,128,768 bytes (3.65%); `.text` 85,121 B, `.rwtext`
  9,340 B, `.rodata` 6,092 B, `.data` 1,608 B, `.bss` 89,940 B, `.stack`
  region 105,060 B.
- Archived lock: `/tmp/inkplate-a7e70e3/Cargo.lock`, SHA-256
  `dfc1ea574a14384e0f3f0f3e222c94f8dc1e5e4c0d1851850429794eae7ada63`.
- Toolchain/device: rustc `+esp` 1.100.0-nightly (860c29730 2026-11-16),
  rustc `+stable` 1.100.1, espflash 4.7.0, pinned esp-hal
  `7d89defe15b838fd0171f168c84c5d684748b65a`, PAC `24c4ff8`; ESP32 v3.1,
  40 MHz crystal, 4 MB flash, `/dev/ttyUSB0`.
- Host checks: fmt, Clippy (default and diagnostics features), 113 library +
  8 integration tests (121 total per feature run), ESP32 library check and
  both release demo builds.

## Diagnostics ELF regression

[Full normalized log](a7e70e3-diagnostics-logic-powered40.log). Each logic
command and the powered sequence each started from a fresh reset boot. Boot
reported `Initialize: Ok(()); state=Idle`, `PSRAM capacity: 4194304 bytes`,
`PSRAM mode: Normal (single core only); HAL request F80mS40m`, and both
460,800-byte PSRAM probe masks with `APP=false`.

- `ARM LOGIC NORMAL`: `Ok`, Faulted; masks `idle=0x02`, `begin=0x02`,
  `vertical=0x0a`, `handover=0x0a`, `rows=0x02`, `second_begin=0x02`;
  30 blocks; max refill 1609 us, min margin 251 us, max late 1 us,
  max handoff 176 us; 677,510 us. Terminal Faulted.
- `ARM LOGIC INVERT`: `Ok`, Faulted; same masks; max refill 1609 us,
  min margin 252 us, max late 1 us, max handoff 176 us; 677,509 us.
  Terminal Faulted.

Powered sequence on one boot with no reset between commands; `STATUS`
reported Idle before and after each; no fault or reset:

| Command | Serial result | Profile total / power-up / scan / shutdown (us) | Cycle metrics |
| --- | --- | --- | --- |
| `ARM PROFILED NORMAL` | Ok 2,513,064 us, Idle, verified shutdown | 2,512,976 / 85,462 / 1,727,816 / 699,698 | 58 frames, 319 blocks, elapsed 1,727,813 us, max refill 1,597 us, max late 1 us, min margin 248 us, max handoff 180 us, uniform 22,080–24,908 us, image 71,021–73,356 us |
| `ARM PROFILED INVERT` | Ok 2,513,044 us, Idle, verified shutdown | 2,512,957 / 85,425 / 1,727,834 / 699,698 | 58/319, elapsed 1,727,831 us, max refill 1,597 us, max late 1 us, min margin 248 us, max handoff 180 us, uniform 22,080–24,908 us, image 71,021–73,374 us |
| `ARM PROFILED NORMAL` (repeat) | Ok 2,513,046 us, Idle, verified shutdown | 2,512,959 / 85,427 / 1,727,834 / 699,698 | 58/319, elapsed 1,727,831 us, max refill 1,597 us, max late 1 us, min margin 248 us, max handoff 180 us, uniform 22,080–24,908 us, image 71,021–73,374 us |

Normal profile groups (us): uniform rail_before 2,407, setup 97,949 (SPV
subset 80,742), rows 852,257, settle 12,043, rail_after 120,587; image
rail_before 0, setup 41,739 (SPV 16,002), rows 572,448, settle 2,614,
rail_after 24,885. `rail_before` is nonzero only on frame 0; later frames
share the preceding frame's fresh post-frame check, counted in `rail_after`.

## Ordinary demo ELF regression

[Full normalized log](a7e70e3-demo-ordinary40.log). One fresh boot, no
reset between commands, `STATUS` Idle before and after:

- `ARM REFRESH NORMAL`: `Refresh: Ok(()); 2,509,276 us; state=Idle`, verified
  digital shutdown.
- `ARM REFRESH INVERT`: `Refresh: Ok(()); 2,509,221 us; state=Idle`, verified
  digital shutdown.

These are digital and CPU-observed results, not physical pulse/rail
measurements or optical qualification. Operator visual confirmation of these
final outputs remains pending. See [HISTORY.md](../../../HISTORY.md) and the
[explicit optical result](../explicit-optical-poc/RESULT.md).

## Review fixes and producer hardening (2026-12-20)

Post-validation Codex findings were addressed in `cea7751`
(`initialize()` owner preservation and completion-wait progress
monitoring). That source passed fmt, Clippy (default + diagnostics), 121
tests per feature run and both ESP32 release builds; its exact ELFs were
diagnostics `c675eb7ced0a3a7a8a1e73e7b07bd0e72c625de7356c801549a1a4c022d357b4`
and ordinary
`85593605a1436bf21facb230b1045bd91757cd08519d16826104a980d5d1863c`. Once the
board was available, its exact-ELF logic check failed deterministically on
`ARM LOGIC NORMAL`/`INVERT` at frame 0, block 0 with `CycleRefill`
`ProducerLate` (`refill_us=1860`, `link_us=1948/1949`), while `df29cc5`
passed at 1780/1781 us. The producer `fill` wrapper had moved in flash
layout and competed with PSRAM frame reads in the shared external-memory
cache; block 0 also inherited dirty cache lines from the caller's framebuffer
writes. No device result is claimed for `cea7751`.

`a7e70e3` keeps the paced fill wrapper in IRAM alongside the word kernel,
prefills the second DMA slot during first image phase (`Image(0)`)
preparation, and skips that phase's block-0 refill while retaining progress
and early-EOF observation. Exact-ELF logic checks above passed with max
refill 1609 us and 251/252 us margin; the three powered refreshes passed with
max refill 1597 us and 248 us margin (previous `df29cc5` margin was 40 us).
Full refresh increased ~5.9 ms over `df29cc5`: profile image setup increased
~1.8 ms from the one-time first-phase slot prefill, with the remainder in
uniform setup/row/settle group variance.

## Prior validated base df29cc5

The previous consolidated source `df29cc5` passed two fresh-boot logic checks
and three same-boot powered refreshes at 2,507,167 / 2,507,144 / 2,507,144 us
(scan 1,721.9 ms, max refill 1,683/1,701 us, min margin 160/141 us, max late
1 us, max handoff 177 us), plus ordinary-demo normal/invert at 2,508,190 /
2,508,147 us. Its diagnostics ELF was
`5ab826c5f4ce5094e41d38211ba7ac0e6e026966a14426dfb0692154a5c4079d`, ordinary
ELF `1a9650c789baf142a2add1e877f00e23641604042c51ed49c1203b23cdef9f9d`, and
lock `dfc1ea574a14384e0f3f0f3e222c94f8dc1e5e4c0d1851850429794eae7ada63`.
Logs: [diagnostics](df29cc5-diagnostics-logic-powered40.log) and
[ordinary](df29cc5-demo-ordinary40.log).
