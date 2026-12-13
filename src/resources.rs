// SPDX-License-Identifier: Apache-2.0

//! Hardware-inert ownership of the fixed Inkplate 5 Gen 2 display resources.
//!
//! Collecting and validating these tokens does not initialize GPIOs, I2C,
//! I2S or the panel. It is not proof of an electrically safe off state.

use core::fmt;

use esp_hal::{
    dma::DmaTxBuf,
    peripherals::{
        DMA_I2S1, GPIO0, GPIO2, GPIO4, GPIO5, GPIO18, GPIO19, GPIO21, GPIO22, GPIO23, GPIO25,
        GPIO26, GPIO27, GPIO32, GPIO33, I2C0, I2S1,
    },
};

use crate::WIDTH;

/// One row of two-bit drive codes and the 16 trailing source clocks.
pub const DMA_ROW_BYTES: usize = WIDTH / 4 + 16;

/// Exclusive tokens for the display and shared board I2C bus.
///
/// Unused peripherals, including PSRAM, the radio, timers and SD-related
/// pins, remain with the application. Field types enforce the board wiring.
pub struct BoardResources<'d> {
    pub i2c: I2C0<'d>,
    pub sda: GPIO21<'d>,
    pub scl: GPIO22<'d>,
    pub i2s: I2S1<'d>,
    pub dma_channel: DMA_I2S1<'d>,
    pub dma_buffer: DmaTxBuf,
    pub cl: GPIO0<'d>,
    pub le: GPIO2<'d>,
    pub ckv: GPIO32<'d>,
    pub sph: GPIO33<'d>,
    pub d0: GPIO4<'d>,
    pub d1: GPIO5<'d>,
    pub d2: GPIO18<'d>,
    pub d3: GPIO19<'d>,
    pub d4: GPIO23<'d>,
    pub d5: GPIO25<'d>,
    pub d6: GPIO26<'d>,
    pub d7: GPIO27<'d>,
}

impl BoardResources<'_> {
    /// Checks buffer capacity without accessing hardware or consuming tokens.
    ///
    /// The HAL validates the DMA memory when constructing its buffer. This
    /// check only establishes that one padded panel row fits. The future
    /// initialization path must separately check retained panel power state.
    pub fn validate(&self) -> Result<(), DmaCapacityError> {
        let actual = self.dma_buffer.capacity();
        if actual < DMA_ROW_BYTES {
            Err(DmaCapacityError { actual })
        } else {
            Ok(())
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DmaCapacityError {
    pub actual: usize,
}

impl fmt::Display for DmaCapacityError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "need at least {DMA_ROW_BYTES} DMA bytes, got {}",
            self.actual
        )
    }
}

impl core::error::Error for DmaCapacityError {}

// Compiled with the target library, never called by it. This checks the
// actual peripheral singleton types, partial moves and DMA handoff against
// the pinned HAL without creating or powering a display.
#[allow(dead_code)]
fn ownership_compile_probe(
    p: esp_hal::peripherals::Peripherals,
    dma_buffer: DmaTxBuf,
) -> (
    BoardResources<'static>,
    esp_hal::peripherals::TIMG0<'static>,
) {
    let resources = BoardResources {
        i2c: p.I2C0,
        sda: p.GPIO21,
        scl: p.GPIO22,
        i2s: p.I2S1,
        dma_channel: p.DMA_I2S1,
        dma_buffer,
        cl: p.GPIO0,
        le: p.GPIO2,
        ckv: p.GPIO32,
        sph: p.GPIO33,
        d0: p.GPIO4,
        d1: p.GPIO5,
        d2: p.GPIO18,
        d3: p.GPIO19,
        d4: p.GPIO23,
        d5: p.GPIO25,
        d6: p.GPIO26,
        d7: p.GPIO27,
    };
    (resources, p.TIMG0)
}
