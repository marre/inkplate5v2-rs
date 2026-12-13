# Panel timing and provenance

This original Apache-2.0 timing representation specifies the fixed ED052TC4 control sequence. It is not a hardware transport or a license to energize the panel.

Sources:

- Official MIT [Inkplate MicroPython epd_control.c](https://github.com/SolderedElectronics/Inkplate-micropython/blob/7496fca35f6ccce1acccb6efdf4bce5a15e42df9/firmware/usermods/inkplate/display/epd_control.c#L10): vertical-start edges, nominal 7/10/8/10/18/18 us high intervals, four explicit 1 us low guards. The source documents the issue caused by relying on incidental overhead for nominal zero-duration delays.
- [EPDPi hardware baseline](https://github.com/marre/epdpi/pull/5): observed successful monochrome and grayscale output after explicit CKV low guards; three 1 us latch guards, 230 us inter-pass settle, and DMA EOF distinct from transmitter idle retained as functional regression requirements. No GPL source imported.
- ED052TC4 timing requirements: the existing board investigation identifies minimum CKV pulse widths of 0.5 us and LE high time of 300 ns. Confirm the original panel specification and actual pad timing before release.

## Integration contract

Only a verified powered controller may execute scan timing. The transport must own direct pins and I2S exclusively; SPV is on the shared PCAL6416A bus. Frame start returns SPV and CKV high. The row starts with SPH low and CKV high. At DMA EOF release SPH, then wait for transmitter idle with an independent bounded deadline before lowering CKV and latching LE. Do not reuse the DMA buffer while the peripheral can still read it. Frame settle follows the final row.

Use synchronous busy waits, not a yielding timer, for sub-millisecond guards. The 75 us total programmed vertical-start delays exclude I2C transfers, GPIO overhead and interrupts. The 1 us latch guards and 230 us frame settle likewise describe requested durations only. Real edges, pad counts and optical quality must be compared on the board; host tests cannot establish physical timing.

No source from the GPL EPDPi fork was copied. The timing data is based on the separately MIT-licensed vendor source and previously validated functional timing requirements. The timing module remains private and unconnected to the hardware.
