# Classic ESP32 engineering guidelines

Scope: Inkplate 5 Gen 2, ESP32-WROVER-E (classic dual-core Xtensa ESP32), ED052TC4, stock board wiring. Read the [board resource map](board-resources.md), [API contract](api.md), [panel timing](panel-timing.md), [I2S transport](i2s-transport.md) and [testing gates](testing.md). This guide is not hardware validation or authorization to energize a panel.

## Primary references

| Reference | Use |
| --- | --- |
| [ESP32 technical documents](https://www.espressif.com/en/products/socs/esp32/documentation) | Classic ESP32 datasheet and TRM: I2S controller, DMA, GPIO matrix, clock/reset and memory map |
| [Module documentation](https://www.espressif.com/en/support/download/documents/modules) | ESP32-WROVER-E datasheet, reserved pins, flash/PSRAM variants and electrical limits |
| [ESP32 hardware design guidelines](https://docs.espressif.com/projects/esp-hardware-design-guidelines/en/latest/esp32/schematic-checklist.html) | Boot straps, reset, electrical constraints |
| [ESP32 silicon errata](https://docs.espressif.com/projects/esp-chip-errata/en/latest/esp32/02-errata-summary/index.html) | Revision-specific limitations and workarounds |
| [External RAM](https://docs.espressif.com/projects/esp-idf/en/stable/esp32/api-guides/external-ram.html), [interrupts](https://docs.espressif.com/projects/esp-idf/en/stable/esp32/api-reference/system/intr_alloc.html) | Hardware limitations and cache/interrupt interaction |
| [Rust on ESP](https://docs.espressif.com/projects/rust/book/) | Toolchain and embedded Rust setup |
| [Pinned esp-hal](https://github.com/esp-rs/esp-hal/tree/7d89defe15b838fd0171f168c84c5d684748b65a) | Actual HAL API, GPIO routing, clock guards and DMA behavior |
| [Inkplate 5V2 hardware design](https://docs.soldered.com/inkplate/5v2/hardware/design/) | Board wiring; exact reference revision in board resource map |

Use the schematic and module documentation for wiring, the classic ESP32 TRM and errata for hardware semantics, and the pinned HAL plus resolved PAC/toolchain for software behavior. Record applicable document revisions, sections/registers and evidence; evolving links are not immutable evidence. ESP-IDF documents hardware limitations but its software conventions are not requirements for this Rust BSP. Do not extrapolate S2/S3/C-series DMA, GPIO, cache or clock behavior. Follow the provenance policy; the EPDPi baseline supplies comparison evidence, not implementation code.

## Peripheral access and clocking

- Keep direct register access within the private owned I2S transport. Prefer HAL/PAC fields over raw addresses; preserve HAL clock guards and exclusive ownership. Document clock sources, divisors, delay assumptions and readback. The requested 16 MHz sample clock is a board profile, not a measured pad frequency.
- Document changed register fields, reserved bits, reset values, access width, side effects and ordering. Use appropriate set/clear and write-one-to-clear semantics; do not blindly read-modify-write status or command registers. Justify whole-register writes. Volatile access alone does not establish synchronization or peripheral completion.
- Preserve distinct finite-list DMA completion and transmitter idle checks, bounded fault paths and timing guards. Do not rely on OUT_LINK bit 31 (reserved in the classic ESP32 TRM v5.9, register 22.13); retain DMA ownership after an uncertain abort (see docs/i2s-transport.md). The existing direct sender does not read FIFO data registers with the CPU; FIFO status/configuration is distinct.
- For changed MMIO access primitives, PAC, compiler or ordering code, inspect actual bus mapping and emitted Xtensa code. Verify required MEMW ordering for CPU-3.16; transfer-boundary fences do not demonstrate ordering of every MMIO access. Do not insert blanket barriers or global interrupt masking without evidence.

## Memory and application coexistence

- Stage rows and descriptors in aligned DMA-capable internal memory using HAL buffers. Classic ESP32 PSRAM is not directly usable for these DMA buffers/descriptors. The borrowed framebuffer may reside in PSRAM. Validate descriptor addresses, lengths and ownership; a timeout does not establish quiescence or authorize reuse.
- Flash/cache-disabling operations can make PSRAM and flash-resident code/data unavailable. The BSP does not promise cache-off operation. Applications must serialize refresh and recovery with flash writes/erases, OTA, cache-disabling operations and controlled sleep/reset requests across cores/tasks. An IRAM annotation alone does not make the entire reachable code/data path cache-safe.
- Rust ownership does not automatically serialize shared SoC resources across cores. Local interrupt masking is not a multicore lock. Use appropriate HAL synchronization for actually shared state, short bounded critical sections, and no whole-refresh interrupt masking. Do not seize application-owned timers, radio, interrupts or watchdogs.
- Validate latency and timeouts with representative Wi-Fi, interrupt and multicore load. Application watchdog settings must allow bounded refresh/recovery while supervising hangs. A watchdog reset is not proof of panel shutdown.

## GPIO, reset and sleep

Use the board map, not a generic ESP32 pinout. GPIO0, GPIO2 and GPIO5 are boot straps used by the scan path. Keep outputs detached until preflight permits routing, respect the GPIO0 clock gate and release physical drive on shutdown. Do not add pulls, pad holds or routing that disrupt boot/recovery. GPIO34–39 are input-only; respect module flash and PSRAM connections (including GPIO16/17 as applicable). Preserve unrelated expander pins and reserved board wiring.

CPU reset, brownout, watchdog and deep-sleep wake do not prove external PMIC or expander reset. Inspect retained state before initializing scan pads; PGOOD alone is not safe-rail evidence. Application owns sleep entry and must coordinate it with verified shutdown. Do not claim support for light-sleep or clock changes during scan until validated.

## Relevant errata

Focused screening against Espressif's HTML errata summary, 2026-12-14; not a complete audit. The physical unit's eFuse silicon revision is not yet recorded here. Identify and record it during non-powered bring-up.

| Erratum | Applicability and disposition |
| --- | --- |
| [CPU-3.16](https://docs.espressif.com/projects/esp-chip-errata/en/latest/esp32/03-errata-description/esp32/cpu-limited-access-to-address-spaces.html), [CPU-3.18](https://docs.espressif.com/projects/esp-chip-errata/en/latest/esp32/03-errata-description/esp32/cpu-limitations-when-accessing-peripherals.html) | All listed revisions: DPORT/AHB access limitations, speculative accesses and FIFO read timing. Audit actual PAC address mapping and emitted MEMW; full generated-code audit remains open. Do not assume Rust fences solve all access restrictions. |
| [CPU-3.21](https://docs.espressif.com/projects/esp-chip-errata/en/latest/esp32/03-errata-description/esp32/cpu-subsequent-access-halted-when-get-interrupted.html) | All listed revisions: interrupting certain CPU FIFO reads can stall peripheral accesses. Current I2S sender has no CPU FIFO-data reads. Preserve DMA approach; if introducing affected reads, review Espressif's narrow interrupt exclusion workaround. |
| [GPIO-3.6](https://docs.espressif.com/projects/esp-chip-errata/en/latest/esp32/03-errata-description/esp32/gpio-control-of-gpio-resistors-via-registers.html) | All listed revisions: RTC-capable pad pulls require RTC GPIO controls. Pinned HAL [GPIO configuration](https://github.com/esp-rs/esp-hal/blob/7d89defe15b838fd0171f168c84c5d684748b65a/esp-hal/src/gpio/mod.rs#L1894-L1901) calls [prepare_pin_pull / errata36](https://github.com/esp-rs/esp-hal/blob/7d89defe15b838fd0171f168c84c5d684748b65a/esp-hal/src/gpio/low_level/v1.rs#L25-L69), using applicable low-power pulls. Preserve HAL configuration; physical validation still required. |
| CPU-3.3, CPU-3.10, CPU-3.2, CPU-3.9 (see summary) | Older silicon revisions: peripheral access and PSRAM issues. Determine actual revision before declaring inapplicability; confirm applicable bus/compiler workaround if supporting affected revisions. Do not apply GCC-specific flags blindly to Rust. |
| [WDT-3.15](https://docs.espressif.com/projects/esp-chip-errata/en/latest/esp32/03-errata-description/esp32/watchdog-issue-caused-by-live-lock.html) | Listed for v3.0/v3.1: dual-core external-memory cache contention. Avoid lengthy critical sections; verify runtime/toolchain mitigation and test realistic multicore/PSRAM load. Do not install a BSP-owned workaround timer or disable watchdogs speculatively. Mitigation status open. |
| GPIO-3.11, RTC-126 (see summary) | All listed revisions: GPIO36/39 transient and RTC access after light-sleep. Assess when implementing wake/RTC support; preserve resource ownership. |

## Validation evidence

Follow staged hardware gates. Record silicon revision, actual CPU/peripheral clocks, HAL/PAC/toolchain resolution, DMA buffer region and applicable erratum audit result. Resolve safety-relevant MMIO and memory-ordering uncertainties before powered validation. Before claiming general application coexistence, record representative interrupt/Wi-Fi/multicore test results and document flash/cache/sleep exclusion. A documented open question is not a verified workaround. Do not modify the driver or add HAL patches solely because this screening lists an erratum.
