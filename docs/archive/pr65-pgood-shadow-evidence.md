
> Archived from PR #65 (`experiment/dma-panel-timing` branch, head `f4a9347e`,
> original path `docs/testing.md` sections added after line 120) when
> #65/#66 were carried forward under issue #87. These are historical operator
> reports on one unit; they are digital observations only and do not
> establish fault latency or electrical qualification.

## Detached 16-bit DMA benchmark (#65)

[Two runs on c85fcb9](dma-panel-timing.md#detached-device-results) completed 5760 finite transfers across four schedules per run. Both ended in the expected terminal Faulted state and returned to Idle after reset and initialization. Physical timing and powered operation remain unverified for this path.

### Standard logic and bias regression on the combined firmware

On 2026-12-17 Codex ran the operator-authorized checks on the same board
and [c85fcb9 firmware](dma-panel-timing.md#detached-device-results).
After successful initialization, ARM LOGIC CHECK passed all 32 rows in
694073 us. PCNT reported CL 336, SPH-low 320 and LE 1 with matching data
counts. The 16 staged rows took 1563 us total (87–258 us each), the 16
repeated rows 1322 us (81–84 us each). Firmware reported verified digital
shutdown and Idle without bias. This exercises the ordinary 8-bit path.

After confirming Idle, ARM BIAS CHECK passed in 773825 us. UART reported
verified bias indicators and digital shutdown, Idle, no OE request and no
scan. This is separate from the GPIO34 shadow experiment. No physical
edge timing, rail voltages or optical results were recorded.

### Passive GPIO34 observation

On 2026-12-17 Codex used a temporary diagnostic derived from c85fcb9
with the same combined build flags and board as above. ELF SHA-256
`8fcb388cb1d263e14ae17031e52123add7257ff9e43ec5456e24e374e3b67781`.
After successful initialization in Idle, the demo borrowed GPIO34 as a
HAL input with default configuration. UART reported high on 10000/10000
reads spaced by a programmed 100 us delay. No panel logic or bias request.
The original c85fcb9 ELF was restored and initialization returned Idle.

The [V1.1.0 MCU sheet](https://github.com/SolderedElectronics/Soldered-Inkplate-5-Gen2-hardware-design/blob/7450a321c3beac884dd3053d08eb61ed80828e30/CAD/V1.1.0/MCU.kicad_sch)
shows R48 (10 kΩ) from INTB to 3V3 and JP6 selecting the GPIO34 path.
The idle level agrees with that design. It cannot establish installed
resistance, jumper continuity or response to a known interrupt. No
controlled input transition was available on the owned PGOOD input
in verified standby. The active test below resolves the digital connectivity question.

### Functional GPIO34 check and PGOOD shadow

On 2026-12-17 the operator reported a stock board with no known GPB_7
attachment. Codex used a temporary standalone diagnostic based on the
same combined build, ELF SHA-256
`9d72f77db96582a9ec4fbe1c2a1e5e32b364f40e237be558cd45a4bf580d883e`.
Two host tests covered effective write failures, stuck-high GPIO34 and
rejection of an output pin. After checked Idle, the diagnostic temporarily
reserved GPB_7 as an input with no panel logic or bias request. It required
both interrupt masks initially full and the pin unlatched, non-inverted
and pull disabled. Only its pull selection, pull enable and interrupt mask
bits changed. See [PCAL6416A Rev 7.1](https://www.nxp.com/docs/en/data-sheet/PCAL6416A.pdf)
sections 7.4 and 7.8. No expansion pin is reserved by the PR firmware.

Four alternating weak pull changes each produced low GPIO34, status
0x80 on port 1, the expected input level and return to high with clear
status after reading port 1. All five cleanup checks passed, including
readback of the three restored registers, prepared controls and high INT.
This demonstrates interrupt delivery and pull-up function on this unit.
Resistance, voltage and rise time remain unmeasured.

After restoring the original c85fcb9 ELF, a fresh ARM LOGIC CHECK passed
32/32 rows (336/320/1, 694073 us), verified digital shutdown and Idle.
The separately authorized ARM PGOOD CHECK returned Ok with cumulative
falling edges 0 before ramp, 1 biased, 1 before shutdown and 2 after
shutdown. INT was high without pending IRQ at all four observations.
Ramp took 71780 us and shutdown 702159 us. Across eight samples, full
audit took 2446–2479 us, PMIC reads 513–536 us and expander checks
1015–1028 us. UART reported the intended terminal Faulted state after
verified cleanup and mask restoration. Reset and initialization returned
Idle. No OE, scan or refresh during the shadow test. No physical rail
measurements, fault injection or interrupt latency evidence. Retain all
live checks. A successful run cannot rule out missed events.
