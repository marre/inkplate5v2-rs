// SPDX-License-Identifier: Apache-2.0

//! Fixed board GPIO routing and direct CKV control.
//! No shared I2C or power operation is performed here.

use super::{DetachedScan, Pins, TransferState, registers};
use esp_hal::gpio::{Flex, OutputSignal};

const EXPLICIT_DATA: [OutputSignal; 8] = [
    OutputSignal::I2S1O_DATA_8,
    OutputSignal::I2S1O_DATA_9,
    OutputSignal::I2S1O_DATA_10,
    OutputSignal::I2S1O_DATA_11,
    OutputSignal::I2S1O_DATA_12,
    OutputSignal::I2S1O_DATA_13,
    OutputSignal::I2S1O_DATA_14,
    OutputSignal::I2S1O_DATA_15,
];

#[cfg(feature = "compact-native16")]
const NATIVE_DATA: [OutputSignal; 8] = EXPLICIT_DATA;

fn detach(pin: &mut Flex<'_>, route: OutputSignal) {
    // Disable the output before switching its matrix route. The GPIO
    // latch is preloaded low, and the pad stays high impedance afterwards.
    pin.set_output_enable(false);
    route.disconnect_from(pin);
    pin.set_low();
    pin.set_input_enable(false);
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum RouteError {
    InvalidState,
    Stop(registers::StopFailure),
    MatrixReadback,
}

impl Pins<'_> {
    fn route_explicit(&mut self) -> Result<(), RouteError> {
        // Install every route while its output driver remains disabled.
        for (pad, signal) in self.data.iter_mut().zip(EXPLICIT_DATA) {
            pad.set_low();
            registers::route_explicit_lane(pad, signal)?;
        }
        let lanes = [
            (&mut self.sph, OutputSignal::I2S1O_DATA_16),
            (&mut self.le, OutputSignal::I2S1O_DATA_17),
            (&mut self.ckv, OutputSignal::I2S1O_DATA_18),
            (&mut self.cl, OutputSignal::I2S1O_DATA_19),
        ];
        for (pad, signal) in lanes {
            pad.set_low();
            registers::route_explicit_lane(pad, signal)?;
        }
        for (pad, _) in self.data.iter_mut().zip(EXPLICIT_DATA) {
            pad.set_output_enable(true);
        }
        for (pad, _) in [
            (&mut self.sph, OutputSignal::I2S1O_DATA_16),
            (&mut self.le, OutputSignal::I2S1O_DATA_17),
            (&mut self.ckv, OutputSignal::I2S1O_DATA_18),
            (&mut self.cl, OutputSignal::I2S1O_DATA_19),
        ] {
            pad.set_output_enable(true);
        }
        Ok(())
    }

    fn detach_explicit(&mut self) {
        detach(&mut self.cl, OutputSignal::I2S1O_DATA_19);
        detach(&mut self.sph, OutputSignal::I2S1O_DATA_16);
        detach(&mut self.le, OutputSignal::I2S1O_DATA_17);
        detach(&mut self.ckv, OutputSignal::I2S1O_DATA_18);
        for (pad, signal) in self.data.iter_mut().zip(EXPLICIT_DATA) {
            detach(pad, signal);
        }
    }

    #[cfg(feature = "compact-native16")]
    fn route_native(&mut self) {
        for pad in [&mut self.le, &mut self.ckv] {
            pad.set_low();
            pad.set_output_enable(true);
        }
        for (pad, signal) in self.data.iter_mut().zip(NATIVE_DATA) {
            pad.set_low();
            signal.connect_to(pad);
            pad.set_output_enable(true);
        }
        self.sph.set_low();
        OutputSignal::I2S1O_DATA_16.connect_to(&self.sph);
        self.sph.set_output_enable(true);
        self.cl.set_low();
        OutputSignal::I2S1O_BCK.connect_to(&self.cl);
        self.cl.set_output_enable(true);
    }

    #[cfg(feature = "compact-native16")]
    fn detach_native(&mut self) {
        self.cl.set_low();
        OutputSignal::I2S1O_BCK.disconnect_from(&self.cl);
        self.cl.set_output_enable(false);
        self.cl.set_low();
        self.cl.set_input_enable(false);
        detach(&mut self.sph, OutputSignal::I2S1O_DATA_16);
        for (pad, signal) in self.data.iter_mut().zip(NATIVE_DATA) {
            detach(pad, signal);
        }
        for pad in [&mut self.ckv, &mut self.le] {
            pad.set_output_enable(false);
            pad.set_low();
            pad.set_input_enable(false);
        }
    }

    #[cfg(feature = "compact-native16")]
    pub(super) fn native_set_ckv_high(&mut self) {
        self.ckv.set_high();
    }

    #[cfg(feature = "compact-native16")]
    pub(super) fn native_latch_row(&mut self) {
        self.ckv.set_low();
        esp_hal::delay::Delay::new().delay_micros(1);
        self.le.set_high();
        esp_hal::delay::Delay::new().delay_micros(1);
        self.le.set_low();
        esp_hal::delay::Delay::new().delay_micros(1);
    }

    /// Switch the explicit CKV pin from I2S DATA18 (held low by the idle
    /// pre-roll) to the GPIO latch, preloaded low, while software OE stays
    /// enabled. Both sources are low across the matrix switch.
    pub(super) fn explicit_ckv_to_gpio_low(&mut self) -> Result<(), RouteError> {
        self.ckv.set_low();
        registers::switch_explicit_ckv(&mut self.ckv, false)
    }

    /// Switch CKV back from the GPIO latch (held high by the end of the
    /// vertical start) to I2S DATA18, which the pre-roll word holds high.
    pub(super) fn explicit_ckv_to_i2s_high(&mut self) -> Result<(), RouteError> {
        self.ckv.set_high();
        registers::switch_explicit_ckv(&mut self.ckv, true)
    }

    pub(super) fn explicit_ckv_direct_level(&mut self, high: bool) -> Result<(), RouteError> {
        if high {
            self.ckv.set_high();
            if !self.ckv.is_set_high() {
                return Err(RouteError::MatrixReadback);
            }
        } else {
            self.ckv.set_low();
            if !self.ckv.is_set_low() {
                return Err(RouteError::MatrixReadback);
            }
        }
        Ok(())
    }
}

impl DetachedScan<'_> {
    /// The caller suppresses OE/GMODE first. Stop DMA and detach every pad
    /// even if the stop cannot be confirmed. Detachment alone never proves
    /// that DMA memory can be reused.
    pub(crate) fn quiesce(&mut self) -> Result<(), RouteError> {
        self.state = TransferState::Faulted;
        let stopped = self.stop();
        if self.explicit_routed {
            self.pins.detach_explicit();
        }
        #[cfg(feature = "compact-native16")]
        if self.native_routed {
            self.pins.detach_native();
        }
        self.explicit_routed = false;
        #[cfg(feature = "compact-native16")]
        {
            self.native_routed = false;
        }
        self.ckv_direct = false;
        stopped.map_err(RouteError::Stop)
    }

    /// Route all twelve explicit word lanes only after the controller has
    /// verified logic/clock-gate activation and while bias/OE remain off.
    pub(crate) fn route_explicit_idle(&mut self) -> Result<(), RouteError> {
        if self.state != TransferState::Ready || self.explicit_routed || self.dma_pending {
            return Err(RouteError::InvalidState);
        }
        self.state = TransferState::Faulted;
        self.stop().map_err(RouteError::Stop)?;
        // Cleanup must detach the explicit lanes even on partial setup.
        self.explicit_routed = true;
        self.ckv_direct = false;
        self.pins.route_explicit()?;
        self.state = TransferState::Ready;
        Ok(())
    }

    #[cfg(feature = "compact-native16")]
    pub(crate) fn route_native_idle(&mut self) -> Result<(), RouteError> {
        if self.state != TransferState::Ready
            || self.explicit_routed
            || self.native_routed
            || self.dma_pending
            || self.native_clock.is_none()
        {
            return Err(RouteError::InvalidState);
        }
        self.state = TransferState::Faulted;
        self.stop().map_err(RouteError::Stop)?;
        self.native_routed = true;
        self.pins.route_native();
        self.state = TransferState::Ready;
        Ok(())
    }
}
