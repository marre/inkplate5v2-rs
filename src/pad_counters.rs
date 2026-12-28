// SPDX-License-Identifier: Apache-2.0

//! Diagnostics-only owned PCNT counters for exact logic-only pad counts.
//! No pin ownership is stolen and no output routing is changed; only the
//! HAL's frozen read-only peripheral input route is used.

use crate::{
    explicit_frame::{PadBlockCounts, cadence::summarize_refills},
    power::lifecycle::optical::LogicPadProbe,
};
use esp_hal::{
    gpio::{Level, interconnect::InputSignal},
    pcnt::{
        Unit,
        channel::{CtrlMode, EdgeMode},
    },
    peripherals::{PCNT0_UNIT0, PCNT0_UNIT1, PCNT0_UNIT2, PCNT0_UNIT3, PCNT0_UNIT4},
};

/// Accumulated exact pad counts for the counted logic-only session.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct PadCountReport {
    pub blocks: u32,
    pub rows: u64,
    pub cl: u64,
    pub sph_low: u64,
    pub le: u64,
    pub d0_high: u64,
    pub d1_high: u64,
    pub expected_cl: u64,
    pub expected_sph_low: u64,
    pub expected_le: u64,
    pub expected_d0_high: u64,
    pub expected_d1_high: u64,
    pub mismatches: u32,
    pub refill_samples: u32,
    pub refill_min_us: u64,
    pub refill_mean_us: u64,
    pub refill_p50_us: u64,
    pub refill_p95_us: u64,
    pub refill_p99_us: u64,
    pub refill_max_us: u64,
}

/// Owns five otherwise unused PCNT units for the diagnostics example only.
pub struct PadCounters<'d> {
    cl: Unit<'d>,
    sph_low: Unit<'d>,
    le: Unit<'d>,
    d0_high: Unit<'d>,
    d1_high: Unit<'d>,
    started: bool,
    previous: RawCounts,
    actual_blocks: [PadBlockCounts; 30],
    expected_blocks: [PadBlockCounts; 30],
    block_count: u32,
    mismatches: u32,
    refill_us: [u16; 261],
    refill_count: u16,
}

#[derive(Clone, Copy, Default)]
struct RawCounts {
    cl: u16,
    sph_low: u16,
    le: u16,
    d0_high: u16,
    d1_high: u16,
}

impl<'d> PadCounters<'d> {
    pub fn new(
        cl: PCNT0_UNIT0<'d>,
        sph_low: PCNT0_UNIT1<'d>,
        le: PCNT0_UNIT2<'d>,
        d0_high: PCNT0_UNIT3<'d>,
        d1_high: PCNT0_UNIT4<'d>,
    ) -> Self {
        let counters = Self {
            cl: Unit::new(cl),
            sph_low: Unit::new(sph_low),
            le: Unit::new(le),
            d0_high: Unit::new(d0_high),
            d1_high: Unit::new(d1_high),
            started: false,
            previous: RawCounts::default(),
            actual_blocks: [PadBlockCounts::default(); 30],
            expected_blocks: [PadBlockCounts::default(); 30],
            block_count: 0,
            mismatches: 0,
            refill_us: [0; 261],
            refill_count: 0,
        };
        counters.disconnect();
        counters
    }

    fn units(&self) -> [&Unit<'d>; 5] {
        [
            &self.cl,
            &self.sph_low,
            &self.le,
            &self.d0_high,
            &self.d1_high,
        ]
    }

    pub fn disconnect(&self) {
        for unit in self.units() {
            unit.pause();
            unit.channel0.set_edge_signal(Level::Low);
            unit.channel0.set_ctrl_signal(Level::Low);
        }
    }

    pub fn report(&self) -> PadCountReport {
        let mut report = PadCountReport {
            blocks: self.block_count,
            mismatches: self.mismatches,
            ..PadCountReport::default()
        };
        for (actual, expected) in self
            .actual_blocks
            .iter()
            .zip(self.expected_blocks.iter())
            .take(self.block_count as usize)
        {
            report.rows = report.rows.saturating_add(u64::from(expected.rows));
            report.cl = report.cl.saturating_add(u64::from(actual.cl));
            report.sph_low = report.sph_low.saturating_add(u64::from(actual.sph_low));
            report.le = report.le.saturating_add(u64::from(actual.le));
            report.d0_high = report.d0_high.saturating_add(u64::from(actual.d0_high));
            report.d1_high = report.d1_high.saturating_add(u64::from(actual.d1_high));
            report.expected_cl = report.expected_cl.saturating_add(u64::from(expected.cl));
            report.expected_sph_low = report
                .expected_sph_low
                .saturating_add(u64::from(expected.sph_low));
            report.expected_le = report.expected_le.saturating_add(u64::from(expected.le));
            report.expected_d0_high = report
                .expected_d0_high
                .saturating_add(u64::from(expected.d0_high));
            report.expected_d1_high = report
                .expected_d1_high
                .saturating_add(u64::from(expected.d1_high));
        }
        report.refill_samples = u32::from(self.refill_count);
        if self.refill_count != 0 {
            let mut samples = self.refill_us;
            let stats = summarize_refills(&mut samples[..usize::from(self.refill_count)]);
            report.refill_min_us = stats.min_us;
            report.refill_mean_us = stats.mean_us;
            report.refill_p50_us = stats.p50_us;
            report.refill_p95_us = stats.p95_us;
            report.refill_p99_us = stats.p99_us;
            report.refill_max_us = stats.max_us;
        }
        report
    }

    pub(crate) fn attach_inputs(
        &self,
        cl: InputSignal<'d>,
        sph: InputSignal<'d>,
        le: InputSignal<'d>,
        d0: InputSignal<'d>,
        d1: InputSignal<'d>,
    ) {
        probe_channel(&self.cl, cl.clone(), None);
        probe_channel(&self.sph_low, cl.clone(), Some(sph));
        probe_channel(&self.le, le, None);
        probe_channel(&self.d0_high, cl.clone(), Some(d0));
        probe_channel(&self.d1_high, cl, Some(d1));
        for unit in self.units() {
            unit.channel0
                .set_input_mode(EdgeMode::Hold, EdgeMode::Increment);
            unit.channel0.set_ctrl_mode(CtrlMode::Keep, CtrlMode::Keep);
            unit.channel1.set_input_mode(EdgeMode::Hold, EdgeMode::Hold);
        }
        for unit in [&self.d0_high, &self.d1_high] {
            unit.channel0
                .set_ctrl_mode(CtrlMode::Disable, CtrlMode::Keep);
        }
        self.sph_low
            .channel0
            .set_ctrl_mode(CtrlMode::Keep, CtrlMode::Disable);
    }

    #[cfg_attr(target_arch = "xtensa", esp_hal::ram)]
    fn read_raw(&self) -> RawCounts {
        let value = |unit: &Unit<'_>| unit.value() as u16;
        RawCounts {
            cl: value(&self.cl),
            sph_low: value(&self.sph_low),
            le: value(&self.le),
            d0_high: value(&self.d0_high),
            d1_high: value(&self.d1_high),
        }
    }
}

fn probe_channel<'d>(unit: &Unit<'d>, edge: InputSignal<'d>, ctrl: Option<InputSignal<'d>>) {
    unit.channel0.set_edge_signal(edge);
    if let Some(ctrl) = ctrl {
        unit.channel0.set_ctrl_signal(ctrl);
    } else {
        unit.channel0.set_ctrl_signal(Level::Low);
    }
}

impl LogicPadProbe for PadCounters<'_> {
    #[cfg_attr(target_arch = "xtensa", esp_hal::ram)]
    fn begin_block(&mut self) {
        if !self.started {
            for unit in self.units() {
                unit.resume();
            }
            self.started = true;
        }
    }

    #[cfg_attr(target_arch = "xtensa", esp_hal::ram)]
    fn end_block(&mut self, expected: PadBlockCounts) -> bool {
        let raw = self.read_raw();
        let previous = self.previous;
        self.previous = raw;
        let actual = PadBlockCounts {
            rows: expected.rows,
            cl: u32::from(raw.cl.wrapping_sub(previous.cl)),
            sph_low: u32::from(raw.sph_low.wrapping_sub(previous.sph_low)),
            le: u32::from(raw.le.wrapping_sub(previous.le)),
            d0_high: u32::from(raw.d0_high.wrapping_sub(previous.d0_high)),
            d1_high: u32::from(raw.d1_high.wrapping_sub(previous.d1_high)),
        };
        let matched = actual.cl == expected.cl
            && actual.sph_low == expected.sph_low
            && actual.le == expected.le
            && actual.d0_high == expected.d0_high
            && actual.d1_high == expected.d1_high;
        if let (Some(actual_slot), Some(expected_slot)) = (
            self.actual_blocks.get_mut(self.block_count as usize),
            self.expected_blocks.get_mut(self.block_count as usize),
        ) {
            *actual_slot = actual;
            *expected_slot = expected;
            self.block_count = self.block_count.saturating_add(1);
        }
        if !matched {
            self.mismatches = self.mismatches.saturating_add(1);
        }
        matched
    }

    #[cfg_attr(target_arch = "xtensa", esp_hal::ram)]
    fn record_refill(&mut self, us: u64) {
        let count = usize::from(self.refill_count);
        if let Some(slot) = self.refill_us.get_mut(count) {
            *slot = u16::try_from(us).unwrap_or(u16::MAX);
            self.refill_count = self.refill_count.saturating_add(1);
        }
    }
}
