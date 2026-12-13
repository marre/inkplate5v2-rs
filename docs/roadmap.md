# Roadmap

The working comparison baseline is [EPDPi fork PR #5](https://github.com/marre/epdpi/pull/5), merged at 22a495983d5052c9d03289d4d4eb15dc0f379b89. Its profiled 400 kHz revision reported approximately 2.92 s for full refresh and operator-confirmed native and inverse test charts. Those results are not validation of this project.

1. Establish license, source provenance, BSP architecture, resource map and API contract. Compile-check typed board-resource ownership, DMA memory and constructor recovery semantics before integrating hardware.
2. Implement immutable Frame and mutable borrowed Framebuffer and graphics adapter with host tests.
3. Use the imported MIT waveform and implement a pure encoder. Check all shade/phase combinations and byte layout against independent specifications and authorized test vectors.
4. Confirm ownership and Apache-2.0 authorization of separable original code, audit vendor-derived parts against compatible references and selectively extract board power/timing with mocked sequencing, deadlines, fault recovery and failure injection. Review hardware documentation before any powered operation.
5. Implement classic ESP32 I2S1 DMA transport with stock esp-hal and private direct I2S register handling, preserving HAL clock ownership. Upstream changes are explicitly outside the critical path; revisit after functional hardware validation. Validate packing, counts, timing and stop behavior using logic-only tests.
6. Compose full refresh and clear, test success/failure sequences on host; perform staged hardware validation with operator authorization.
7. Compare native/inverse grayscale chart, repeat refresh, digital shutdown, measured timings and available physical measurements. Record exact tested revision and limitations before release.

Test Wi-Fi/interrupt/watchdog coexistence and repeated boots/deep-sleep wake; investigate actual physical shutdown and temperature range separately. No partial updates, optimization or additional boards until the full-refresh baseline is stable. Publishing is disabled in Cargo until provenance and hardware validation gates pass.
