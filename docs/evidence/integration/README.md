# Consolidated integration evidence

Final consolidated source: `df29cc596e3af1fdefa3c453857133149e0c3183` (`integration/merge-ready-bsp`).

## Builds

- Diagnostics ELF (`explicit-optical-demo`-equivalent behavior, built with
  `--features diagnostics`): `/tmp/inkplate-df29cc5/demo-diag`, SHA-256
  `5ab826c5f4ce5094e41d38211ba7ac0e6e026966a14426dfb0692154a5c4079d`,
  app/part 164,400 / 4,128,768 bytes (3.98%); `.text` 98,785 B, `.rwtext`
  9,216 B, `.data` 1,732 B, `.bss` 89,940 B, `.stack` region 104,936 B.
- Ordinary demo ELF (`--features demo`): `/tmp/inkplate-df29cc5/demo`, SHA-256
  `1a9650c789baf142a2add1e877f00e23641604042c51ed49c1203b23cdef9f9d`,
  app/part 151,584 / 4,128,768 bytes (3.67%).
- Archived lock: `/tmp/inkplate-df29cc5/Cargo.lock`, SHA-256
  `dfc1ea574a14384e0f3f0f3e222c94f8dc1e5e4c0d1851850429794eae7ada63`.
- Toolchain/device: rustc `+esp` 1.100.0-nightly (860c29730 2026-11-16),
  rustc `+stable` 1.100.1, espflash 4.7.0, pinned esp-hal
  `7d89defe15b838fd0171f168c84c5d684748b65a`, PAC `24c4ff8`; ESP32 v3.1,
  40 MHz crystal, 4 MB flash, `/dev/ttyUSB0`.
- Host checks: fmt, Clippy (default and diagnostics features), 112 library +
  8 integration tests (120 total per feature run), ESP32 library check and
  both release demo builds.

## Diagnostics ELF regression

[Full normalized log](df29cc5-diagnostics-logic-powered40.log). Each logic
command and the powered sequence each started from a fresh reset boot. Boot
reported `Initialize: Ok(()); state=Idle`, `PSRAM capacity: 4194304 bytes`,
`PSRAM mode: Normal (single core only); HAL request F80mS40m`, and both
460,800-byte PSRAM probe masks with `APP=false`.

- `ARM LOGIC NORMAL`: `Ok`, Faulted; masks `idle=0x02`, `begin=0x02`,
  `vertical=0x0a`, `handover=0x0a`, `rows=0x02`, `second_begin=0x02`;
  30 blocks; max refill 1781 us, min margin 40 us, max late 1 us, max handoff
  172 us; 675,543 us. Terminal Faulted.
- `ARM LOGIC INVERT`: `Ok`, Faulted; same masks; max refill 1780 us, min
  margin 40 us, max late 1 us, max handoff 173 us; 675,548 us. Terminal
  Faulted.

Powered sequence on one boot with no reset between commands; `STATUS`
reported Idle before and after each; no fault or reset:

| Command | Serial result | Profile total / power-up / scan / shutdown (us) | Cycle metrics |
| --- | --- | --- | --- |
| `ARM PROFILED NORMAL` | Ok 2,507,167 us, Idle, verified shutdown | 2,507,079 / 85,442 / 1,721,945 / 699,692 | 58 frames, 319 blocks, elapsed 1,721,941 us, max refill 1,683 us, max late 1 us, min margin 160 us, max handoff 177 us, uniform 21,997–24,837 us, image 71,033–71,396 us |
| `ARM PROFILED INVERT` | Ok 2,507,144 us, Idle, verified shutdown | 2,507,056 / 85,403 / 1,721,961 / 699,692 | 58/319, elapsed 1,721,957 us, max refill 1,701 us, max late 1 us, min margin 141 us, max handoff 177 us, uniform 21,997–24,836 us, image 71,033–71,398 us |
| `ARM PROFILED NORMAL` (repeat) | Ok 2,507,144 us, Idle, verified shutdown | 2,507,056 / 85,402 / 1,721,962 / 699,692 | 58/319, elapsed 1,721,958 us, max refill 1,701 us, max late 1 us, min margin 141 us, max handoff 177 us, uniform 21,997–24,837 us, image 71,033–71,398 us |

Normal profile groups: uniform rail_before 2,400, setup 94,595 (SPV subset
79,913), rows 851,841, settle 11,672, rail_after 120,762; image rail_before
0, setup 39,978 (SPV 15,895), rows 572,359, settle 2,570, rail_after 24,901.
`rail_before` is nonzero only on frame 0; later frames share the preceding
frame's fresh post-frame check, counted in `rail_after`.

## Ordinary demo ELF regression

[Full normalized log](df29cc5-demo-ordinary40.log). One fresh boot, no
reset between commands, `STATUS` Idle before and after:

- `ARM REFRESH NORMAL`: `Refresh: Ok(()); 2,508,190 us; state=Idle`, verified
  digital shutdown.
- `ARM REFRESH INVERT`: `Refresh: Ok(()); 2,508,147 us; state=Idle`, verified
  digital shutdown.

These are digital and CPU-observed results, not physical pulse/rail
measurements or optical qualification. Operator visual confirmation of these
final outputs remains pending. See [HISTORY.md](../../../HISTORY.md) and the
[explicit optical result](../explicit-optical-poc/RESULT.md).


## Review-fix source cea7751 (hardware revalidation pending)

The hardware evidence above is on `df29cc5` (ELF `5ab826c5…` / `1a9650c7…`).
A follow-up commit `cea7751f461e402d8c15a6489ca2c6ec1da577ff` addresses two
Codex findings without changing the waveform, frame plan or timing guards:

- `initialize()` now rejects non-Pending state before taking `self.owned`,
  preserving the existing controller/I2C/scan owner on InvalidState.
- Image-block progress monitoring remains active through the completion
  wait for every block including the final block; unchanged descriptor
  pointer with total EOF clear raises `CycleTiming` `Stall` into cleanup.

Host checks pass: fmt, Clippy (default + diagnostics), 113 library + 8
integration tests (121 per feature run). Release ESP32 builds passed:
diagnostics ELF `/tmp/inkplate-cea7751/demo-diag` SHA-256
`c675eb7ced0a3a7a8a1e73e7b07bd0e72c625de7356c801549a1a4c022d357b4`
(`.text` 98,025 B, `.rwtext` 9,216 B, `.data` 1,732 B, `.bss` 89,940 B,
`.stack` region 104,936 B); ordinary ELF `/tmp/inkplate-cea7751/demo`
SHA-256
`85593605a1436bf21facb230b1045bd91757cd08519d16826104a980d5d1863c`;
lock SHA-256 unchanged `dfc1ea57…`.

Two flashing attempts for exact-ELF device revalidation failed at
`Connecting...`/`Failed to connect to the device` on `/dev/ttyUSB0` before
any command was sent (board likely unpowered/unreachable). Therefore no
device results are claimed for `cea7751`; exact-head hardware revalidation
remains blocked on board availability.
