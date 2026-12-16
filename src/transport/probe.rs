// SPDX-License-Identifier: Apache-2.0

//! Demo-only pad pulse counters. No pin stealing, no output routing.

use super::{ScanError, ScanSlot};
use crate::{
    power::lifecycle::diagnostic::{DiagnosticScan, PadCounts, TimingSample},
    scanline::DMA_ROW_BYTES,
};
use esp_hal::{
    gpio::Level,
    pcnt::{
        Unit,
        channel::{CtrlMode, EdgeMode},
    },
    peripherals::{PCNT0_UNIT0, PCNT0_UNIT1, PCNT0_UNIT2, PCNT0_UNIT3, PCNT0_UNIT4},
    time::Instant,
};

/// CPU-observed elapsed row time, including the production latch operation.
#[derive(Clone, Copy, Debug, Default)]
pub struct RowTiming {
    pub count: usize,
    pub total_us: u64,
    pub min_us: u64,
    pub max_us: u64,
}

impl RowTiming {
    fn record(&mut self, us: u64) {
        self.min_us = if self.count == 0 {
            us
        } else {
            self.min_us.min(us)
        };
        self.max_us = self.max_us.max(us);
        self.total_us += us;
        self.count += 1;
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct LogicTransportProfile {
    pub staged: RowTiming,
    pub repeated: RowTiming,
}

/// Owns five otherwise unused pulse-counter units for the demo only.
/// The application retains the remaining units.
pub struct PadCounters<'d> {
    cl: Unit<'d>,
    sph_low: Unit<'d>,
    le: Unit<'d>,
    d0_high: Unit<'d>,
    d1_high: Unit<'d>,
    profile: LogicTransportProfile,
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
            profile: LogicTransportProfile::default(),
        };
        counters.disconnect();
        counters
    }

    /// Only interpret after a successful strict logic check.
    pub fn transport_profile(&self) -> LogicTransportProfile {
        self.profile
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

    fn end_row(&self, pattern: u8, guard_periods: u32) -> TimingSample {
        for unit in self.units() {
            unit.pause();
        }
        TimingSample {
            pattern,
            guard_periods,
            counts: PadCounts {
                cl: self.cl.value(),
                sph_low: self.sph_low.value(),
                le: self.le.value(),
            },
            d0_high: self.d0_high.value(),
            d1_high: self.d1_high.value(),
        }
    }
}

impl<'d> DiagnosticScan for ScanSlot<'d> {
    type Probe = PadCounters<'d>;

    fn attach_probe(&mut self, probe: &mut Self::Probe) -> Result<(), Self::Error> {
        let scan = self.active()?;
        probe.profile = LogicTransportProfile::default();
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
        probe
            .d0_high
            .channel0
            .set_edge_signal(scan.pins.cl.peripheral_input());
        probe
            .d0_high
            .channel0
            .set_ctrl_signal(scan.pins.data[0].peripheral_input());
        probe
            .d1_high
            .channel0
            .set_edge_signal(scan.pins.cl.peripheral_input());
        probe
            .d1_high
            .channel0
            .set_ctrl_signal(scan.pins.data[1].peripheral_input());
        for unit in probe.units() {
            unit.channel0
                .set_input_mode(EdgeMode::Hold, EdgeMode::Increment);
            unit.channel0.set_ctrl_mode(CtrlMode::Keep, CtrlMode::Keep);
            unit.channel1.set_input_mode(EdgeMode::Hold, EdgeMode::Hold);
        }
        for unit in [&probe.d0_high, &probe.d1_high] {
            unit.channel0
                .set_ctrl_mode(CtrlMode::Disable, CtrlMode::Keep);
        }
        probe
            .sph_low
            .channel0
            .set_ctrl_mode(CtrlMode::Keep, CtrlMode::Disable);
        Ok(())
    }

    #[cfg(feature = "uniform-frame")]
    fn measured_uniform(
        &mut self,
        probe: &mut Self::Probe,
        row: &[u8; DMA_ROW_BYTES],
        start_ms: u64,
    ) -> Result<(), Self::Error> {
        use super::registers::TransferError;
        use crate::power::lifecycle::diagnostic::EXPECTED;
        use crate::scan_profile::SOURCE_RELEASE_GUARD_PERIODS;

        let scan = self.active()?;
        scan.stage(row).map_err(ScanError::Stage)?;
        let result = scan.send_uniform_rows(
            start_ms,
            Some(&mut |index, after| {
                if after {
                    let sample = probe.end_row(row[0], SOURCE_RELEASE_GUARD_PERIODS);
                    if sample.counts != EXPECTED || !sample.data_matches() {
                        return Err(TransferError::UniformCounts { index, sample });
                    }
                } else {
                    probe.begin_row();
                }
                Ok(())
            }),
        );
        for unit in probe.units() {
            unit.pause();
        }
        result.map_err(ScanError::Transfer)
    }

    #[cfg(feature = "uniform-fast-probe")]
    fn measured_fast_uniform(
        &mut self,
        trial: crate::FastTrial,
        probe: &mut Self::Probe,
        row: &[u8; DMA_ROW_BYTES],
        start_ms: u64,
    ) -> Result<crate::power::lifecycle::diagnostic::FastUniformReport, Self::Error> {
        use super::registers::TransferError;
        use crate::power::lifecycle::diagnostic::FastUniformReport;

        let mut report = FastUniformReport {
            pattern: row[0],
            ..Default::default()
        };
        let scan = self.active()?;
        scan.stage(row).map_err(ScanError::Stage)?;
        let start = Instant::now();
        let result = scan.send_fast_uniform_rows(trial, start_ms, |index, after| {
            if after {
                let sample = probe.end_row(row[0], trial.timing().0);
                if !report.record(sample) {
                    return Err(TransferError::UniformCounts { index, sample });
                }
            } else {
                probe.begin_row();
            }
            Ok(())
        });
        report.elapsed_us = start.elapsed().as_micros();
        for unit in probe.units() {
            unit.pause();
        }
        result.map_err(ScanError::Transfer)?;
        Ok(report)
    }

    fn measured_row(
        &mut self,
        probe: &mut Self::Probe,
        row: &[u8; DMA_ROW_BYTES],
        guard_periods: u32,
        repeat: bool,
    ) -> Result<TimingSample, Self::Error> {
        let scan = self.active()?;
        probe.begin_row();
        let start = Instant::now();
        let result = if repeat {
            scan.send_repeated().map_err(ScanError::Transfer)
        } else {
            scan.stage(row).map_err(ScanError::Stage).and_then(|()| {
                scan.send_staged_with_guard(guard_periods)
                    .map_err(ScanError::Transfer)
            })
        };
        let elapsed = start.elapsed().as_micros();
        if result.is_ok() {
            if repeat {
                probe.profile.repeated.record(elapsed);
            } else {
                probe.profile.staged.record(elapsed);
            }
        }
        // Pause even on error, retaining the original transport failure.
        let sample = probe.end_row(row[0], guard_periods);
        result.map(|()| sample)
    }
}
