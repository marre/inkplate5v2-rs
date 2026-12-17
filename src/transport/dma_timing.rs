// SPDX-License-Identifier: Apache-2.0

//! Target compile seam for a future detached 16-bit transport.
//! No caller, DMA transfer or real GPIO routing in this commit.

use esp_hal::{
    Blocking,
    gpio::NoPin,
    i2s::parallel::{I2sParallel, TxSixteenBits},
    peripherals::{DMA_I2S1, I2S1},
    time::Rate,
};

/// Compile-check the pinned HAL's typed ownership interface. A future
/// caller must first verify standby and park all board pads. The HAL
/// request is not assumed to be the physical sample or source-clock rate.
/// Never construct this alongside the existing I2S1 owner.
#[allow(dead_code)]
fn detached_parallel<'d>(
    i2s: I2S1<'d>,
    channel: DMA_I2S1<'d>,
    requested_rate: Rate,
) -> I2sParallel<'d, Blocking> {
    I2sParallel::new(
        i2s,
        channel,
        requested_rate,
        TxSixteenBits::new(
            NoPin, NoPin, NoPin, NoPin, NoPin, NoPin, NoPin, NoPin, NoPin, NoPin, NoPin, NoPin,
            NoPin, NoPin, NoPin, NoPin,
        ),
        NoPin,
    )
}
