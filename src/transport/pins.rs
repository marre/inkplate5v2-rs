// SPDX-License-Identifier: Apache-2.0

//! Fixed board GPIO routing and direct row-control operations.
//! No shared I2C or power operation is performed here.

use super::{DetachedScan, Pins, Routing, TransferState, registers};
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

    #[inline(always)]
    pub(super) fn begin_row(&mut self) {
        self.sph.set_low();
        self.ckv.set_high();
    }

    #[inline(always)]
    pub(super) fn release_source_start(&mut self) {
        self.sph.set_high();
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
        if cfg!(feature = "explicit32-dma") {
            // The explicit-rate detached benchmark build must never drive
            // panel pads with the raised clock profile.
            return Err(RouteError::InvalidState);
        }
        if self.state != TransferState::Ready || self.route != Routing::Detached {
            return Err(RouteError::InvalidState);
        }
        self.state = TransferState::Faulted;
        self.stop().map_err(RouteError::Stop)?;
        self.pins.route();
        #[cfg(feature = "transport-profile")]
        {
            self.row_profile = crate::TransportBreakdown::default();
        }
        self.route = Routing::Standard;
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
        match self.route {
            #[cfg(feature = "native16-probe")]
            Routing::Native => self.pins.detach_native_all(),
            #[cfg(not(feature = "native16-probe"))]
            Routing::Native => self.pins.detach_all(),
            Routing::Detached | Routing::Standard => self.pins.detach_all(),
        }
        self.route = Routing::Detached;
        stopped.map_err(RouteError::Stop)?;
        if matches!(
            prior,
            TransferState::Ready | TransferState::Staged | TransferState::Completed
        ) {
            self.state = TransferState::Ready;
        }
        Ok(())
    }

    /// Direct portion of vertical timing. SPV belongs to the power/I2C
    /// owner, so its steps must be dispatched by the future frame engine.
    pub(crate) fn direct_step(&mut self, step: timing::Step) -> Result<(), RouteError> {
        if !matches!(self.state, TransferState::Ready | TransferState::Completed)
            || self.route != Routing::Standard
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

// Classic ESP32 I2S1 parallel 16-bit mode starts at signal 8
// (pinned HAL parallel.rs, data_out_signal). Logical bit 8 is SPH.
#[cfg(feature = "native16-probe")]
const NATIVE_DATA: [OutputSignal; 8] = [
    OutputSignal::I2S1O_DATA_8,
    OutputSignal::I2S1O_DATA_9,
    OutputSignal::I2S1O_DATA_10,
    OutputSignal::I2S1O_DATA_11,
    OutputSignal::I2S1O_DATA_12,
    OutputSignal::I2S1O_DATA_13,
    OutputSignal::I2S1O_DATA_14,
    OutputSignal::I2S1O_DATA_15,
];

#[cfg(feature = "native16-probe")]
impl Pins<'_> {
    pub(super) fn route_native(&mut self) {
        idle(&mut self.le);
        idle(&mut self.ckv);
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
    /// Cleanup path for a native route without a probe. Keep GPIO0 driven
    /// low across the selector handover, then release the pad, and detach
    /// every native data, SPH, CKV and LE route. Counters are not involved.
    pub(super) fn detach_native_all(&mut self) {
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
    pub(super) fn detach_native(
        &mut self,
        probe: &super::probe::PadCounters<'_>,
        release: &mut crate::power::lifecycle::diagnostic::ClockRelease,
    ) {
        // HAL routing sets OEN_SEL=0 (peripheral OE) and I2S1O_BCK's
        // peripheral OE is tied high, so clearing GPIO_ENABLE does not
        // release the pad while BCK remains selected. Keep GPIO_ENABLE set
        // and the GPIO latch low across the selector switch so the pad stays
        // driven low instead of tri-stating to the board pull-up.
        release.driven_high = self.cl.is_high();
        release.cl_before_disconnect = probe.clock_count();
        self.cl.set_low();
        OutputSignal::I2S1O_BCK.disconnect_from(&self.cl);
        release.handover_high = self.cl.is_high();
        release.cl_after_disconnect = probe.clock_count();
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
    pub(super) fn release_native_clock(
        &mut self,
        probe: &super::probe::PadCounters<'_>,
        release: &mut crate::power::lifecycle::diagnostic::ClockRelease,
    ) {
        // Counters must already be paused: tri-stating GPIO0 lets the external
        // 1 kOhm pull-up raise CL, which the counter would otherwise record as
        // an extra clock. Sample the released level with the input still on.
        release.cl_before_release = probe.clock_count();
        self.cl.set_output_enable(false);
        Delay::new().delay_micros(2);
        release.released_high = self.cl.is_high();
        release.cl_after_release = probe.clock_count();
        self.cl.set_low();
        self.cl.set_input_enable(false);
    }
}
