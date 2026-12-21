// SPDX-License-Identifier: Apache-2.0

//! Hardware-inert ownership of the fixed Inkplate 5 Gen 2 display resources.
//!
//! Collecting these tokens does not initialize GPIOs, I2C, I2S, DMA or the
//! panel. The BSP owns the static internal DMA arena and descriptors used by
//! the explicit engine; callers supply only the peripheral tokens.

use esp_hal::peripherals::{
    CPU_CTRL, DMA_I2S1, GPIO0, GPIO2, GPIO4, GPIO5, GPIO18, GPIO19, GPIO21, GPIO22, GPIO23, GPIO25,
    GPIO26, GPIO27, GPIO32, GPIO33, GPIO34, I2C0, I2S1, IO_MUX, RTC_TIMER, TIMG0,
};

/// Explicitly optional expander-INT interrupt tokens (JP6/GPIO34).
///
/// Omitting these leaves GPIO34 and the shared GPIO interrupt dispatcher with
/// the application; the board then selects the existing polled supervision
/// path before any power-up. Providing them transfers exclusive interrupt
/// ownership to the BSP for the PGOOD IRQ shadow.
pub struct PgoodInterruptResources<'d> {
    pub io_mux: IO_MUX<'d>,
    pub pin: GPIO34<'d>,
}

/// Exclusive tokens for the display and shared board I2C bus.
///
/// Unused peripherals, including PSRAM, radio and SD-related pins, remain with
/// the application. TIMG0 remains the HAL LACT timer and is not part of this
/// bundle. When the HAL cache-livelock workaround is active (PSRAM mapped and
/// the APP core running), the HAL owns TIMG1 watchdog stage 0 and level-4 CPU
/// interrupt 24; the application must not use the TIMG1 watchdog in that mode
/// and should select an independent reset supervisor such as the RTC WDT.
/// `CPU_CTRL`, `PSRAM` and `RTC_TIMER` are not part of this bundle. Field types
/// enforce the board wiring.
pub struct BoardResources<'d> {
    pub i2c: I2C0<'d>,
    pub sda: GPIO21<'d>,
    pub scl: GPIO22<'d>,
    pub i2s: I2S1<'d>,
    pub dma_channel: DMA_I2S1<'d>,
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
    /// Optional JP6/GPIO34 expander-INT tokens for the IRQ shadow. `None`
    /// selects the polled supervision path and leaves GPIO34 untouched.
    pub pgood_interrupt: Option<PgoodInterruptResources<'d>>,
}

// Compiled with the target library, never called by it. This checks the
// actual peripheral singleton types and partial moves against the pinned HAL
// without creating or powering a display. The returned application-owned
// resources (LACT timer, RTC watchdog/reset supervisor and core control) stay
// outside the BSP bundle.
#[allow(dead_code)]
fn ownership_compile_probe(
    p: esp_hal::peripherals::Peripherals,
) -> (
    BoardResources<'static>,
    TIMG0<'static>,
    RTC_TIMER<'static>,
    CPU_CTRL<'static>,
) {
    let resources = BoardResources {
        i2c: p.I2C0,
        sda: p.GPIO21,
        scl: p.GPIO22,
        i2s: p.I2S1,
        dma_channel: p.DMA_I2S1,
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
        pgood_interrupt: Some(PgoodInterruptResources {
            io_mux: p.IO_MUX,
            pin: p.GPIO34,
        }),
    };
    (resources, p.TIMG0, p.RTC_TIMER, p.CPU_CTRL)
}
