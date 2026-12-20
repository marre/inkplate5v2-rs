# Inkplate 5 Gen 2 resource map

Scope: stock jumper configuration, hardware design V1.1.0 at [7450a321](https://github.com/SolderedElectronics/Soldered-Inkplate-5-Gen2-hardware-design/tree/7450a321c3beac884dd3053d08eb61ed80828e30/CAD/V1.1.0). Cross-checked vendor pin/jumper documentation, schematic net labels (MCU, CTRL & COMS, SD & RTC), MIT MicroPython board configuration and validated EPDPi baseline. This is a resource ownership inventory, not a full electrical schematic audit. Confirm actual PCB revision/jumpers before powered testing.

## ESP32 resources

| Resource | Function | v0.1 ownership |
| --- | --- | --- |
| I2S1 + DMA_I2S1 | Parallel source data transport | BSP |
| GPIO0 | Source clock, also boot strap/programming circuit | BSP during display operation; release physical drive on shutdown |
| GPIO2 | LE | BSP |
| GPIO32 / GPIO33 | CKV / SPH | BSP |
| GPIO4,5,18,19,23,25,26,27 | D0 through D7 respectively | BSP |
| I2C0, GPIO21/22 | SDA/SCL shared board bus, Qwiic | BSP, one owner; validated display configuration 400 kHz |
| GPIO12/13/14/15 | SD signals (default CS GPIO15, JP3) | Not consumed yet; reserved board wiring |
| GPIO34 | Expander interrupt (JP6 default) | Optional explicit token; selects normal IRQ path when supplied, otherwise polled/application |
| GPIO35 | Battery ADC | Not consumed yet |
| GPIO36 | Wake button | Not consumed yet |
| GPIO39 | RTC INT/CLKOUT (JP2) | Not consumed yet |
| UART0 / GPIO1,3 | Programming/serial | Application/bootloader |
| Radio, timers, remaining non-reserved peripheral tokens | Application | Not consumed by BSP |
| Flash/PSRAM-associated pins | Module internal | Never treat as general-purpose free pins |

Pins not consumed are not necessarily physically free. Document reserved connections; never configure other board pins incidentally. The BSP owns persistent static internal DMA arena (73,728 B), descriptor array (720 entries) and timing/LUT storage; the application supplies only the 460,800-byte PSRAM framebuffer. Unused resources remain with the application.

## Shared I2C and expander

PCAL6416A address 0x20; TPS65186 address 0x48. RTC is also on the bus (PCF85063A per hardware design; confirm address and exact revision before exposing RTC access). Qwiic is external access to the board bus. Verify timing compatibility for any additional device before changing the validated bus speed.

| Expander pin | Function | Policy |
| --- | --- | --- |
| P0.0 | OE | Display only |
| P0.1 | GMODE | Display only |
| P0.2 | SPV | Display only |
| P0.3 | PMIC WAKEUP | Display only |
| P0.4 | PMIC PWRUP | Display only |
| P0.5 | VCOM control | Display only; preserve calibration |
| P0.6 | Not used by validated display path | Preserve; confirm wiring before access |
| P0.7 | PGOOD input | Display input; owned pull-up qualification while PMIC awake |
| P1.0 | GPIO0 clock gate | Display only |
| P1.1 | Battery voltage divider enable (JP8) | Reserved, preserve |
| P1.2 | SD power switch (JP7) | Reserved, preserve |
| P1.3–P1.7 | Unconnected expansion GPIOs | Preserve, future API |

Centralize expander register reads/modifications with masks; never overwrite other peripherals' state even during failure cleanup. No independent clients with conflicting cached register values. A board-wide reset of expander settings is not equivalent to a safe display preflight. Existing validated driver preserves unrelated bits; test this behavior explicitly.

## Sources

- [Vendor GPIO table](https://docs.soldered.com/inkplate/5v2/hardware/free-gpio/) and [jumper settings](https://docs.soldered.com/inkplate/5v2/hardware/jumpers/).
- [Hardware design](https://docs.soldered.com/inkplate/5v2/hardware/design/): ED052TC4, 8 physical shades; stated operating range 0–50 °C is panel specification, not validation of our fixed waveform over that range.
- [MIT MicroPython board configuration](https://github.com/SolderedElectronics/Inkplate-micropython/blob/7496fca35f6ccce1acccb6efdf4bce5a15e42df9/firmware/usermods/inkplate/display/board_config.c).
- [Validated reference PR](https://github.com/marre/epdpi/pull/5), baseline 22a495983d5052c9d03289d4d4eb15dc0f379b89; pin and I2C settings in bring-up firmware; expander masks in power module.
- [esp-hal 1.2.0 classic ESP32 I2S parallel documentation](https://docs.espressif.com/projects/rust/esp-hal/1.2.0/esp32/esp_hal/i2s/parallel/index.html).

Open: verify P0.6 and RTC address against exact assembled board; verify alternate jumper configurations if supported later; review reset/brownout hardware behavior and actual low-power state. No SD/battery/RTC/expansion support implied by this map.

## Open-drain PWR_GOOD qualification

The TPS65186 PWR_GOOD output is open-drain ([TI datasheet SLVSB04A](https://www.ti.com/lit/ds/symlink/tps65186.pdf)). The V1.1.0 board investigation and successful earlier hardware regression identified the need for the PCAL6416A P0.7 internal pull-up while awake. [NXP PCAL6416A datasheet](https://www.nxp.com/docs/en/data-sheet/PCAL6416A.pdf), sections 7.4.7–7.4.8, defines pull enable 0x46 and select 0x48. The BSP verifies direction and control state, selects pull-up and enables only P0.7, with masked read-modify-write and full-byte readback. A qualified awake PMIC must still report low PGOOD and zero bias before startup; live bias and discharge checks reverify the pull setting. Retained awake state is qualified only after requesting shutdown. Before sleep, normalize the owned pull enable to disabled, retain the selection and unrelated bits, and retain any pull error in the shutdown report. A sleeping unqualified pin is not evidence of physical rail discharge; successful digital shutdown depends on the earlier qualified awake checks. A sleeping retained PMIC is not woken by recovery. Confirm actual PCB revision, electrical levels and shutdown on hardware. No vendor/GPL implementation copied.

## Expander INT / GPIO34 IRQ shadow

JP6 routes the PCAL6416A open-drain INT to GPIO34, with R48 (10 kΩ) to
3V3 on the V1.1.0 design. GPIO34 is classic-ESP32 input-only without an
internal pull; the board pull-up must be present. Callers explicitly pass
`Some(PgoodInterruptResources { io_mux, pin })` in `BoardResources` to
transfer GPIO34 and the shared GPIO interrupt dispatcher to the BSP and
select the supported simple IRQ-supervised cached-SPV scan path; `None`
leaves both with the application and selects the validated polled path.
Only P0.7 direction/polarity/latch/pull/mask are changed while armed, with
unrelated bits preserved and full-byte readback. One shared GPIO handler is
installed when the optional tokens are supplied, so the application must
not use other GPIO interrupt handlers concurrently in that configuration.
The archived IRQ shadow is diagnostics-only (`initialize_shadow_irq`/
`INIT SHADOW`) for comparison evidence. The IRQ path is an event-recording
aid, not a hardware interlock; see [PGOOD supervision](pgood-supervision.md)
and the #65/#66 archive records. Actual PCB revision, installed pull
resistance, jumper continuity, rise time and fault latency remain unverified;
accepted deferred expander-POR/IRQ-loss/non-PGOOD detection bounds are
documented there. The operator visually accepted exact tested source
`590b88d`; final consolidated `3e5b475` was staged/powered-verified
separately with no new visual observation.

## Diagnostics P1.7 fixture stimulus

The diagnostics-only P1.7/GPB_7 safe fixture uses an unconnected expansion
input on the expansion header with only its weak pull-select/pull-enable and
interrupt-mask bits to toggle the shared INT line; it requires Idle, supplied
IRQ tokens, full masks and an unarmed supervisor, preserves all
unrelated bits, verifies full restoration and always ends Faulted with
cleanup. It never enables panel bias/OE/GMODE/SPV. It is not a production
monitoring mode, is unavailable in polled mode or outside Idle, and does not
validate an application's use of P1.7. Stock-board no-known-attachment was
reported for #65; the fixture response on this unit is recorded in
[fixture/A-B evidence](evidence/pgood-fixture-ab/README.md).
