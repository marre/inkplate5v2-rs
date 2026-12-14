// SPDX-License-Identifier: Apache-2.0

//! Demo-only pad pulse counters. No pin stealing, no output routing.

use super::ScanSlot;
use crate::{
    power::lifecycle::{
        FrameScan,
        diagnostic::{DiagnosticScan, PadCounts},
    },
    scanline::DMA_ROW_BYTES,
};
use esp_hal::{
    gpio::Level,
    pcnt::{
        Unit,
        channel::{CtrlMode, EdgeMode},
    },
    peripherals::{PCNT0_UNIT0, PCNT0_UNIT1, PCNT0_UNIT2},
};

/// Owns three otherwise unused pulse-counter units for the demo only.
/// The application retains the remaining units.
pub struct PadCounters<'d> {
    cl: Unit<'d>,
    sph_low: Unit<'d>,
    le: Unit<'d>,
}

impl<'d> PadCounters<'d> {
    pub fn new(cl: PCNT0_UNIT0<'d>, sph_low: PCNT0_UNIT1<'d>, le: PCNT0_UNIT2<'d>) -> Self {
        let counters = Self {
            cl: Unit::new(cl),
            sph_low: Unit::new(sph_low),
            le: Unit::new(le),
        };
        counters.disconnect();
        counters
    }

    fn units(&self) -> [&Unit<'d>; 3] {
        [&self.cl, &self.sph_low, &self.le]
    }

    pub(crate) fn disconnect(&self) {
        for unit in self.units() {
            unit.pause();
            unit.channel0.set_edge_signal(Level::Low);
            unit.channel0.set_ctrl_signal(Level::Low);
        }
    }

    fn begin_row(&self) {
        for unit in self.units() {
            unit.clear();
            unit.resume();
        }
    }

    fn end_row(&self) -> PadCounts {
        for unit in self.units() {
            unit.pause();
        }
        PadCounts {
            cl: self.cl.value(),
            sph_low: self.sph_low.value(),
            le: self.le.value(),
        }
    }
}

impl<'d> DiagnosticScan for ScanSlot<'d> {
    type Probe = PadCounters<'d>;

    fn attach_probe(&mut self, probe: &mut Self::Probe) -> Result<(), Self::Error> {
        let scan = self.active()?;
        // peripheral_input() is the HAL's frozen read-only GPIO route.
        // It enables the input buffer without changing the existing output.
        probe
            .cl
            .channel0
            .set_edge_signal(scan.pins.cl.peripheral_input());
        probe
            .sph_low
            .channel0
            .set_edge_signal(scan.pins.cl.peripheral_input());
        probe
            .sph_low
            .channel0
            .set_ctrl_signal(scan.pins.sph.peripheral_input());
        probe
            .le
            .channel0
            .set_edge_signal(scan.pins.le.peripheral_input());
        for unit in probe.units() {
            unit.channel0
                .set_input_mode(EdgeMode::Hold, EdgeMode::Increment);
            unit.channel0.set_ctrl_mode(CtrlMode::Keep, CtrlMode::Keep);
        }
        probe
            .sph_low
            .channel0
            .set_ctrl_mode(CtrlMode::Keep, CtrlMode::Disable);
        Ok(())
    }

    fn measured_row(
        &mut self,
        probe: &mut Self::Probe,
        row: &[u8; DMA_ROW_BYTES],
    ) -> Result<PadCounts, Self::Error> {
        probe.begin_row();
        let result = self.send_row(row);
        // send_row includes transmitter idle and all latch guards.
        // Pause even on error, retaining the original transport failure.
        let counts = probe.end_row();
        result.map(|()| counts)
    }
}
