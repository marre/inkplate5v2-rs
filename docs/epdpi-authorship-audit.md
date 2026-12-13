# EPDPi extraction authorship audit

Baseline: [22a495983d5052c9d03289d4d4eb15dc0f379b89](https://github.com/marre/epdpi/tree/22a495983d5052c9d03289d4d4eb15dc0f379b89), merged PR #5. Method: GitHub path-scoped commit histories at that revision (up to 100 results per path; none reached that limit), current source attribution comments, and initial addition commit metadata for the board bus, power and timing modules. Counts are commits touching each path, not unique contributions or line ownership. Path history does not prove copyright title, independent creation, or absence of copied material. No legal clearance is asserted.

## Production code

| Path | Commit authors (Markus / upstream) | Initial commit | Disposition |
| --- | ---: | --- | --- |
| epdpi-esp/src/inkplate5v2_power.rs | 52 / 0 | be6c17a1ecdb4a651579f570ab459e0c6ad87207 | Strong reuse candidate; audit vendor sequencing and confirm rights |
| epdpi-esp/src/inkplate5v2_bus.rs | 83 / 0 | 5a312e2f39c41870cc25fbb188980711110cc375 | Strong reuse candidate; remove dependency on inherited public bus trait, review vendor-derived portions |
| epdpi-esp/src/inkplate5v2_timing.rs | 10 / 0 | 340d3aec397736900644e1917b44ac9e3aa5fee1 | Original guards and tests candidates; sequence explicitly references vendor code |
| epdpi/src/panels/ed052tc4.rs | 1 / 0 | c0600c8cbc67b4ba27983d93085fabf3ec00a3fc | Do not copy generic implementation; use official MIT waveform, independently document cleaning and final frame |
| epdpi/src/waveform.rs | 5 / 8 | 2394e1ca6e48e65bf6758945a4a82b010d055388 | Mixed; implement a dedicated encoder, audit original optimization patches 6d98f1f431 and 78c8f4128b for separability |
| epdpi/src/driver.rs | 8 / 7 | 2394e1ca6e48e65bf6758945a4a82b010d055388 | New full-refresh orchestration |
| epdpi/src/traits.rs | 3 / 4 | 2394e1ca6e48e65bf6758945a4a82b010d055388 | Drop generic panel/transport API |
| epdpi/src/error.rs | 1 / 1 | 2394e1ca6e48e65bf6758945a4a82b010d055388 | New errors |
| epdpi/src/graphics/framebuffer.rs | 0 / 3 | ba63945c6b14a88da2a4e11ff9490e427562d35b | New borrowed framebuffer |
| epdpi/src/graphics/rect.rs | 0 / 1 | ba63945c6b14a88da2a4e11ff9490e427562d35b | Omit |
| epdpi/src/graphics/rotation.rs | 0 / 2 | 98c5c78b93803b6cf6f92d9e57096e9c05d8b2be | Omit initially |
| epdpi/src/dither.rs | 0 / 1 | 8b96f750595f8b648d23f1655373e9155bcf3265 | Omit initially |
| epdpi/src/bus.rs | 0 / 2 | 2394e1ca6e48e65bf6758945a4a82b010d055388 | New private interface |

Initial board-module commits explicitly add new files; upstream author in the mixed paths is Mariusz Jurgielewicz. Unrelated upstream M5/LilyGo/ESP32-S3 code is out of scope. I2S audit is in provenance.md.

## Board-specific details

- Power: original Rust controller, state/fault management, deadlines, readback, failure handling and test harness are strong reuse candidates. The initial 644-line addition and current 1,513-line file reference Soldered's einkOn/einkOff, TPS65186 and expander behavior. Reconcile attributed sequences with datasheets and compatible references before import. Preserve factory VCOM and all safety checks.
- Bus: initial 365-line addition, now 1,333 lines. Board composition, pin ownership, fault handling, profiling and diagnostic authorization are candidates. Replace inherited EpdParallelBus coupling; check vendor row layout and repeated-frame dependencies. Do not copy upstream trait definition.
- Timing: initial addition 215 lines including tests. Explicitly based on Arduino vertical/row timing. Four CKV low guards and latch guards were validated by our experiments (not measured physical pulse widths). MIT MicroPython epd_control.c independently documents the same one-microsecond CKV issue on Inkplate6FLICK; use as a compatible reference, not proof of our panel's timing.
- Panel: MIT table is already imported by the waveform PR. Verify cleaning and final skip requirements against compatible source and hardware results separately.
- Encoder: original optimization patches are not automatically permission to relicense the whole mixed GPL module. Use a fresh board-specific encoder with independently authored lookup ideas and tests.

## Tests and diagnostics

| Path | Commit authors (Markus / upstream) | Recommendation |
| --- | ---: | --- |
| epdpi-esp/src/inkplate5v2_power/tests.rs | 2 / 0 | Candidate, originated in earlier board module |
| epdpi-esp/src/inkplate5v2_bus/tests.rs | 7 / 0 | Candidate, originated in earlier board module |
| epdpi-esp/src/inkplate5v2_timing/tests.rs | 1 / 0 | Candidate, originated in earlier board module |
| epdpi-esp/tests/inkplate5v2_pipeline_tests.rs | 4 / 0 | Candidate; remove inherited harness dependencies |
| epdpi-esp/tests/i2s_parallel_tests.rs | 5 / 0 | Candidate |
| epdpi/tests/ed052tc4_tests.rs | 4 / 0 | Candidate; audit waveform vectors |
| firmware/inkplate5v2-bringup/src/main.rs | 70 / 0 | Candidate; extract only useful diagnostic paths |
| firmware/inkplate5v2-bringup/src/epdpi_example.rs | 16 / 0 | Candidate; adapt to new API |
| firmware/inkplate5v2-bringup/src/bin/inkplate5v2-encoder-bench.rs | 5 / 0 | Candidate; audit mixed-code encoder variants |
| epdpi/tests/waveform_tests.rs | 3 / 5 | Mixed, write new tests or extract separable owned additions |
| epdpi/tests/driver_tests.rs | 3 / 5 | Mixed, write new tests |
| epdpi/tests/framebuffer_tests.rs | 0 / 4 | New tests |

The three module test files were split from the earlier modules in bad97e360fd795279c2e49765dc54807fb6b30ce; their short path history alone is not the whole authorship history. Test fixtures, images, vendor reference firmware and all additional files not listed are not cleared by this audit.

## Compatible references

Official Soldered MicroPython revision [7496fca35f6ccce1acccb6efdf4bce5a15e42df9](https://github.com/SolderedElectronics/Inkplate-micropython/tree/7496fca35f6ccce1acccb6efdf4bce5a15e42df9), repository MIT license:
- firmware/usermods/inkplate/display/epd_control.c: gate/source timing, explicit 1 us CKV guards.
- firmware/usermods/inkplate/display/epd_i2s.c: register and DMA reference; different TX-stop policy from our validated transport.
- shared/drivers/tps65186.py and shared/drivers/pcal6416a.py: PMIC and expander reference.
- firmware/usermods/inkplate/display/board_config.c: imported waveform.

These are candidate references, not a blanket clearance of all third-party provenance. The MicroPython I2S code itself references Arduino behavior. Where code is derived from these MIT files, preserve applicable notices and record exact source and adaptations.

## Gate before importing

Confirm the contributor owns and authorizes Apache-2.0 licensing of the separable original work; check initial patches, subsequent modifications and vendor/upstream dependencies at function level. Record the resulting decision for each imported file or function. No wholesale GPL file import on author metadata alone. Keep compatible third-party material under its existing terms. Preserve the proven sequence and tests, remove framework coupling only after equivalence checks. No electrical/optical validation or code migration is performed by this audit.
