// SPDX-License-Identifier: Apache-2.0

use crate::{native16::PadCountValues, power::lifecycle::native16::NativeLogicProbe};
use esp_hal::{
    gpio::Level,
    pcnt::Unit,
    peripherals::{PCNT0_UNIT0, PCNT0_UNIT1, PCNT0_UNIT2, PCNT0_UNIT3, PCNT0_UNIT4},
};

pub struct NativePadCounters<'d> {
    pub(crate) cl: Unit<'d>,
    pub(crate) sph_low: Unit<'d>,
    pub(crate) le: Unit<'d>,
    pub(crate) d0_high: Unit<'d>,
    pub(crate) d1_high: Unit<'d>,
}

impl<'d> NativePadCounters<'d> {
    pub fn new(
        cl: PCNT0_UNIT0<'d>,
        sph_low: PCNT0_UNIT1<'d>,
        le: PCNT0_UNIT2<'d>,
        d0_high: PCNT0_UNIT3<'d>,
        d1_high: PCNT0_UNIT4<'d>,
    ) -> Self {
        let mut probe = Self {
            cl: Unit::new(cl),
            sph_low: Unit::new(sph_low),
            le: Unit::new(le),
            d0_high: Unit::new(d0_high),
            d1_high: Unit::new(d1_high),
        };
        probe.disconnect();
        probe
    }

    pub(crate) fn units(&self) -> [&Unit<'d>; 5] {
        [
            &self.cl,
            &self.sph_low,
            &self.le,
            &self.d0_high,
            &self.d1_high,
        ]
    }
}

impl NativeLogicProbe for NativePadCounters<'_> {
    fn begin(&mut self) {
        for unit in self.units() {
            unit.clear();
            unit.resume();
        }
    }

    fn resume_cl(&mut self) {
        self.cl.resume();
    }

    fn pause(&mut self) {
        for unit in [
            &self.sph_low,
            &self.le,
            &self.d0_high,
            &self.d1_high,
            &self.cl,
        ] {
            unit.pause();
        }
    }

    fn disconnect(&mut self) {
        for unit in self.units() {
            unit.pause();
            unit.channel0.set_edge_signal(Level::Low);
            unit.channel0.set_ctrl_signal(Level::Low);
        }
    }

    fn counts(&self) -> PadCountValues {
        PadCountValues {
            cl: self.cl.value(),
            sph_low: self.sph_low.value(),
            le: self.le.value(),
            d0_high: self.d0_high.value(),
            d1_high: self.d1_high.value(),
        }
    }
}
