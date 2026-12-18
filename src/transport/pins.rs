// SPDX-License-Identifier: Apache-2.0

//! Fixed board GPIO routing and direct row-control operations.
//! No shared I2C or power operation is performed here.

use super::{DetachedScan, Pins, TransferState, registers};
use crate::timing;
use esp_hal::{
    delay::Delay,
    gpio::{Flex, OutputSignal},
};

const DATA: [OutputSignal; 8] = [
    OutputSignal::I2S1O_DATA_0,
    OutputSignal::I2S1O_DATA_1,
    OutputSignal::I2S1O_DATA_2,
    OutputSignal::I2S1O_DATA_3,
    OutputSignal::I2S1O_DATA_4,
    OutputSignal::I2S1O_DATA_5,
    OutputSignal::I2S1O_DATA_6,
    OutputSignal::I2S1O_DATA_7,
];

#[cfg(feature = "explicit-uniform-logic")]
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

fn detach(pin: &mut Flex<'_>, route: OutputSignal) {
    // Disable the output before switching its matrix route. The GPIO
    // latch is preloaded low, and the pad stays high impedance afterwards.
    pin.set_output_enable(false);
    route.disconnect_from(pin);
    pin.set_low();
    pin.set_input_enable(false);
}

fn idle(pin: &mut Flex<'_>) {
    pin.set_low();
    pin.set_output_enable(true);
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum RouteError {
    InvalidState,
    Stop(registers::StopFailure),
    #[cfg(feature = "explicit-uniform-logic")]
    MatrixReadback,
    #[cfg(feature = "explicit-uniform-logic")]
    ClockRelease(crate::explicit_frame::uniform::ClockRelease),
}

impl Pins<'_> {
    fn route(&mut self) {
        // All direct signals initially low. Attach clock/data only after
        // the transmitter is verified stopped; enable the driver last.
        idle(&mut self.le);
        idle(&mut self.ckv);
        idle(&mut self.sph);
        for (pad, signal) in self.data.iter_mut().zip(DATA) {
            pad.set_low();
            signal.connect_to(pad);
            pad.set_output_enable(true);
        }
        self.cl.set_low();
        OutputSignal::I2S1O_BCK.connect_to(&self.cl);
        self.cl.set_output_enable(true);
    }

    fn detach_all(&mut self) {
        detach(&mut self.cl, OutputSignal::I2S1O_BCK);
        for (pad, signal) in self.data.iter_mut().zip(DATA) {
            detach(pad, signal);
        }
        for pad in [&mut self.le, &mut self.ckv, &mut self.sph] {
            pad.set_output_enable(false);
            pad.set_low();
            pad.set_input_enable(false);
        }
    }

    #[cfg(feature = "explicit-uniform-logic")]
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

    #[cfg(feature = "explicit-uniform-logic")]
    fn detach_explicit(&mut self) {
        detach(&mut self.cl, OutputSignal::I2S1O_DATA_19);
        self.detach_explicit_signals();
    }

    #[cfg(feature = "explicit-uniform-logic")]
    fn detach_explicit_signals(&mut self) {
        detach(&mut self.sph, OutputSignal::I2S1O_DATA_16);
        detach(&mut self.le, OutputSignal::I2S1O_DATA_17);
        detach(&mut self.ckv, OutputSignal::I2S1O_DATA_18);
        for (pad, signal) in self.data.iter_mut().zip(EXPLICIT_DATA) {
            detach(pad, signal);
        }
    }

    #[inline(always)]
    pub(super) fn begin_row(&mut self) {
        self.sph.set_low();
        self.ckv.set_high();
    }

    #[inline(always)]
    pub(super) fn release_source_start(&mut self) {
        self.sph.set_high();
    }

    /// Switch the explicit CKV pin from I2S DATA18 (held low by the idle
    /// pre-roll) to the GPIO latch, preloaded low, while software OE stays
    /// enabled. Both sources are low across the matrix switch.
    #[cfg(feature = "explicit-optical-demo")]
    pub(super) fn explicit_ckv_to_gpio_low(&mut self) -> Result<(), RouteError> {
        self.ckv.set_low();
        registers::switch_explicit_ckv(&mut self.ckv, false)
    }

    /// Switch CKV back from the GPIO latch (held high by the end of the
    /// vertical start) to I2S DATA18, which the pre-roll word holds high.
    #[cfg(feature = "explicit-optical-demo")]
    pub(super) fn explicit_ckv_to_i2s_high(&mut self) -> Result<(), RouteError> {
        self.ckv.set_high();
        registers::switch_explicit_ckv(&mut self.ckv, true)
    }

    #[cfg(feature = "explicit-optical-demo")]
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

    #[cfg_attr(feature = "iram-transport", esp_hal::ram)]
    pub(super) fn latch_row(&mut self) {
        self.ckv.set_low();
        let delay = Delay::new();
        delay.delay_micros(1);
        self.le.set_high();
        delay.delay_micros(1);
        self.le.set_low();
        delay.delay_micros(1);
    }
}

impl DetachedScan<'_> {
    /// Called only after the power owner has verified panel logic and
    /// clock gate, while OE and bias request remain low.
    pub(crate) fn route_powered_idle(&mut self) -> Result<(), RouteError> {
        if cfg!(feature = "explicit-frame-demo")
            || self.state != TransferState::Ready
            || self.routed
            || self.explicit_routed
        {
            return Err(RouteError::InvalidState);
        }
        self.state = TransferState::Faulted;
        self.stop().map_err(RouteError::Stop)?;
        self.pins.route();
        #[cfg(feature = "transport-profile")]
        {
            self.row_profile = crate::TransportBreakdown::default();
        }
        self.routed = true;
        self.state = TransferState::Ready;
        Ok(())
    }

    /// The caller suppresses OE/GMODE first. Detach every pad even if the
    /// stop cannot be confirmed. A failed transfer remains faulted, and
    /// detachment alone never proves that DMA memory can be reused.
    pub(crate) fn quiesce(&mut self) -> Result<(), RouteError> {
        let prior = self.state;
        self.state = TransferState::Faulted;
        let stopped = self.stop();
        match self.explicit_routed {
            #[cfg(feature = "explicit-uniform-logic")]
            true => self.pins.detach_explicit(),
            _ => self.pins.detach_all(),
        }
        self.routed = false;
        self.explicit_routed = false;
        #[cfg(feature = "explicit-optical-demo")]
        {
            self.ckv_direct = false;
        }
        stopped.map_err(RouteError::Stop)?;
        if !cfg!(feature = "explicit-uniform-logic")
            && matches!(
                prior,
                TransferState::Ready | TransferState::Staged | TransferState::Completed
            )
        {
            self.state = TransferState::Ready;
        }
        Ok(())
    }

    /// Successful uniform chain only. The logic controller has already
    /// attempted suppression. Never hold the clock driven on a stop error.
    #[cfg(feature = "explicit-uniform-logic")]
    pub(crate) fn quiesce_uniform(
        &mut self,
        probe: &super::probe::PadCounters<'_>,
    ) -> Result<(), RouteError> {
        use crate::explicit_frame::uniform::ClockRelease;

        if !self.explicit_routed || self.routed {
            self.quiesce()?;
            return Err(RouteError::InvalidState);
        }
        self.state = TransferState::Faulted;
        if let Err(error) = self.stop() {
            self.pins.detach_explicit();
            self.explicit_routed = false;
            return Err(RouteError::Stop(error));
        }

        // Software OE remains asserted across DATA19 -> GPIO. Preload
        // the low latch before changing OUT_SEL. Keep counting until
        // all other signals are detached and the driven pad has settled.
        let cl = &mut self.pins.cl;
        let driven_high = cl.is_high();
        cl.set_low();
        OutputSignal::I2S1O_DATA_19.disconnect_from(cl);
        self.pins.detach_explicit_signals();
        let cl = &mut self.pins.cl;
        let delay = Delay::new();
        delay.delay_micros(2);
        let handover_high = cl.is_high();
        let before_pause = probe.uniform_counts().cl;
        probe.pause_uniform_capture();
        cl.set_output_enable(false);
        delay.delay_micros(2);
        let released_high = cl.is_high();
        let after_release = probe.uniform_counts().cl;
        cl.set_input_enable(false);
        self.explicit_routed = false;
        let release = ClockRelease {
            driven_high,
            handover_high,
            released_high,
            before_pause,
            after_release,
        };
        if !release.valid() {
            return Err(RouteError::ClockRelease(release));
        }
        Ok(())
    }

    /// Route all twelve explicit word lanes only after the controller has
    /// verified logic/clock-gate activation and while bias/OE remain off.
    #[cfg(feature = "explicit-uniform-logic")]
    pub(crate) fn route_explicit_idle(&mut self) -> Result<(), RouteError> {
        if self.state != TransferState::Ready
            || self.routed
            || self.explicit_routed
            || self.dma_pending
        {
            return Err(RouteError::InvalidState);
        }
        self.state = TransferState::Faulted;
        self.stop().map_err(RouteError::Stop)?;
        // Cleanup must detach the explicit lanes even on partial setup.
        self.explicit_routed = true;
        #[cfg(feature = "explicit-optical-demo")]
        {
            self.ckv_direct = false;
        }
        self.pins.route_explicit()?;
        self.state = TransferState::Ready;
        Ok(())
    }

    /// Direct portion of vertical timing. SPV belongs to the power/I2C
    /// owner, so its steps must be dispatched by the future frame engine.
    pub(crate) fn direct_step(&mut self, step: timing::Step) -> Result<(), RouteError> {
        if !matches!(self.state, TransferState::Ready | TransferState::Completed)
            || !self.routed
            || self.explicit_routed
        {
            return Err(RouteError::InvalidState);
        }
        match step {
            timing::Step::Ckv(high) => set(&mut self.pins.ckv, high),
            timing::Step::Sph(high) => set(&mut self.pins.sph, high),
            timing::Step::Le(high) => set(&mut self.pins.le, high),
            timing::Step::WaitUs(us) => Delay::new().delay_micros(us),
            timing::Step::Spv(_) => return Err(RouteError::InvalidState),
        }
        Ok(())
    }
}

fn set(pin: &mut Flex<'_>, high: bool) {
    if high {
        pin.set_high();
    } else {
        pin.set_low();
    }
}
