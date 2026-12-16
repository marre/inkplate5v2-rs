// SPDX-License-Identifier: Apache-2.0

//! Fixed demo-only logic and separately armed bias diagnostics.

use super::{Cleanup, Controller, FrameScan, OperationError, ScanControl, State, logic};
use crate::{
    refresh_plan::uniform_row, scan_profile::SOURCE_RELEASE_GUARD_PERIODS, scanline::DMA_ROW_BYTES,
};
use embedded_hal::{delay::DelayNs, i2c::I2c};

pub(crate) const ROWS: usize = 32;
const GUARD_PERIODS: [u32; 8] = [0, 1, 2, 3, 4, 6, 8, 12];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PadCounts {
    pub cl: i16,
    pub sph_low: i16,
    pub le: i16,
}

pub(crate) const EXPECTED: PadCounts = PadCounts {
    cl: 336,
    sph_low: 320,
    le: 1,
};

#[derive(Debug, Eq, PartialEq)]
pub struct LogicCheckReport {
    pub rows: usize,
    /// All successful rows had these exact counts.
    pub counts: PadCounts,
}

/// One logic-only observation. Guards are nominal source periods (62.5 ns
/// each), not measured delays or clock-synchronized edges.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TimingSample {
    pub pattern: u8,
    pub guard_periods: u32,
    pub counts: PadCounts,
    pub d0_high: i16,
    pub d1_high: i16,
}

impl TimingSample {
    const EMPTY: Self = Self {
        pattern: 0,
        guard_periods: 0,
        counts: PadCounts {
            cl: 0,
            sph_low: 0,
            le: 0,
        },
        d0_high: 0,
        d1_high: 0,
    };

    pub(crate) fn data_matches(&self) -> bool {
        let d0 = if self.pattern & 1 != 0 { 320 } else { 0 };
        let d1 = if self.pattern & 2 != 0 { 320 } else { 0 };
        self.d0_high == d0 && self.d1_high == d1
    }
}

#[derive(Debug, Eq, PartialEq)]
pub struct TimingReport {
    pub samples: [TimingSample; ROWS],
}

/// Logic-only characterization; counts are not powered acceptance.
#[cfg(feature = "uniform-fast-probe")]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct FastUniformReport {
    pub pattern: u8,
    pub rows: usize,
    pub cl_min: i16,
    pub cl_max: i16,
    /// Row counts for 336 through 351 clocks, then 352 or more.
    pub cl_histogram: [u16; 17],
    pub sph_low_min: i16,
    pub sph_low_max: i16,
    pub elapsed_us: u64,
}

#[cfg(feature = "uniform-fast-probe")]
impl FastUniformReport {
    pub(crate) fn record(&mut self, sample: TimingSample) -> bool {
        let counts = sample.counts;
        if sample.pattern != self.pattern
            || self.rows >= crate::HEIGHT
            || counts.cl < EXPECTED.cl
            || counts.le != EXPECTED.le
            || !(1..=counts.cl).contains(&counts.sph_low)
            || !sample.data_matches()
        {
            return false;
        }
        // The lower bound was checked above. Keep overflow observations
        // in a separate bin without changing the exact extrema.
        let excess = (counts.cl - EXPECTED.cl) as usize;
        let bin = excess.min(self.cl_histogram.len() - 1);
        self.cl_histogram[bin] += 1;
        if self.rows == 0 {
            self.cl_min = counts.cl;
            self.cl_max = counts.cl;
            self.sph_low_min = counts.sph_low;
            self.sph_low_max = counts.sph_low;
        } else {
            self.cl_min = self.cl_min.min(counts.cl);
            self.cl_max = self.cl_max.max(counts.cl);
            self.sph_low_min = self.sph_low_min.min(counts.sph_low);
            self.sph_low_max = self.sph_low_max.max(counts.sph_low);
        }
        self.rows += 1;
        true
    }
}

pub(crate) trait DiagnosticScan: FrameScan {
    type Probe;

    fn attach_probe(&mut self, probe: &mut Self::Probe) -> Result<(), Self::Error>;
    #[cfg(feature = "uniform-frame")]
    fn measured_uniform(
        &mut self,
        probe: &mut Self::Probe,
        row: &[u8; DMA_ROW_BYTES],
        start_ms: u64,
    ) -> Result<(), Self::Error>;
    #[cfg(feature = "uniform-fast-probe")]
    fn measured_fast_uniform(
        &mut self,
        trial: crate::FastTrial,
        probe: &mut Self::Probe,
        row: &[u8; DMA_ROW_BYTES],
        start_ms: u64,
    ) -> Result<FastUniformReport, Self::Error>;
    fn measured_row(
        &mut self,
        probe: &mut Self::Probe,
        row: &[u8; DMA_ROW_BYTES],
        guard_periods: u32,
        repeat: bool,
    ) -> Result<TimingSample, Self::Error>;
}

#[derive(Debug)]
pub(crate) enum Error<I, T> {
    Start(OperationError<I, T>),
    Logic {
        primary: logic::Error<I>,
        cleanup: Cleanup<I, T>,
    },
    Row {
        index: usize,
        primary: T,
        cleanup: Cleanup<I, T>,
    },
    Counts {
        index: usize,
        actual: PadCounts,
        cleanup: Cleanup<I, T>,
    },
    DataCounts {
        index: usize,
        actual: TimingSample,
        cleanup: Cleanup<I, T>,
    },
    Shutdown(Cleanup<I, T>),
}

type CheckResult<I, T> = Result<LogicCheckReport, Error<I, T>>;
type TimingResult<I, T> = Result<TimingReport, Error<I, T>>;

impl<I: I2c, T: DiagnosticScan> Controller<I, T> {
    /// Exercise actual DMA, GPIO and row-latch operations with logic power
    /// only. This is not a full frame and never requests panel bias.
    /// Successful digital checks do not prove physical waveform timing.
    pub(crate) fn logic_check<D: DelayNs>(
        &mut self,
        probe: &mut T::Probe,
        delay: &mut D,
        now_ms: impl FnMut() -> u64,
    ) -> CheckResult<I::Error, T::Error> {
        let report = self.logic_run(probe, delay, now_ms, false)?;
        Ok(LogicCheckReport {
            rows: ROWS,
            counts: report.samples[ROWS - 1].counts,
        })
    }

    /// A separately armed, bounded sweep. Never qualifies the powered demo.
    /// Even successful digital shutdown leaves this session fault-latched.
    pub(crate) fn timing_check<D: DelayNs>(
        &mut self,
        probe: &mut T::Probe,
        delay: &mut D,
        now_ms: impl FnMut() -> u64,
    ) -> TimingResult<I::Error, T::Error> {
        self.logic_run(probe, delay, now_ms, true)
    }

    /// No bias, OE or vertical start. Even success remains fault-latched.
    #[cfg(feature = "uniform-fast-probe")]
    pub(crate) fn uniform_fast_check<D: DelayNs>(
        &mut self,
        trial: crate::FastTrial,
        probe: &mut T::Probe,
        delay: &mut D,
        mut now_ms: impl FnMut() -> u64,
    ) -> Result<[FastUniformReport; 4], Error<I::Error, T::Error>> {
        if self.state != State::Idle {
            return Err(Error::Start(OperationError::InvalidState(self.state)));
        }
        self.state = State::Faulted;
        logic::enable_for_refresh(&mut self.bus, delay, &mut now_ms)
            .map_err(|error| Error::Start(OperationError::Logic(error)))?;
        if let Err(primary) = self.scan.establish_idle() {
            return Err(Error::Start(OperationError::Transport {
                primary,
                cleanup: self.cleanup(delay, now_ms),
            }));
        }
        if let Err(primary) = self.scan.attach_probe(probe) {
            return Err(Error::Start(OperationError::Transport {
                primary,
                cleanup: self.cleanup(delay, now_ms),
            }));
        }
        let mut row = [0; DMA_ROW_BYTES];
        let mut reports = [FastUniformReport::default(); 4];
        for (index, (report, pattern)) in reports.iter_mut().zip([0xaa, 0x55, 0, 0xff]).enumerate()
        {
            if let Err(primary) = logic::verify_refresh_logic(&mut self.bus) {
                return Err(Error::Logic {
                    primary,
                    cleanup: self.cleanup(delay, now_ms),
                });
            }
            uniform_row(pattern, &mut row);
            *report = match self
                .scan
                .measured_fast_uniform(trial, probe, &row, now_ms())
            {
                Ok(report) => report,
                Err(primary) => {
                    return Err(Error::Row {
                        index: index * crate::HEIGHT,
                        primary,
                        cleanup: self.cleanup(delay, now_ms),
                    });
                }
            };
        }
        if let Err(primary) = logic::verify_refresh_logic(&mut self.bus) {
            return Err(Error::Logic {
                primary,
                cleanup: self.cleanup(delay, now_ms),
            });
        }
        let cleanup = self.cleanup(delay, now_ms);
        if !cleanup.verified() {
            return Err(Error::Shutdown(cleanup));
        }
        Ok(reports)
    }

    fn logic_run<D: DelayNs>(
        &mut self,
        probe: &mut T::Probe,
        delay: &mut D,
        mut now_ms: impl FnMut() -> u64,
        sweep: bool,
    ) -> TimingResult<I::Error, T::Error> {
        if self.state != State::Idle {
            return Err(Error::Start(OperationError::InvalidState(self.state)));
        }
        self.state = State::Faulted;
        logic::enable_for_refresh(&mut self.bus, delay, &mut now_ms)
            .map_err(|error| Error::Start(OperationError::Logic(error)))?;
        if let Err(primary) = self.scan.establish_idle() {
            return Err(Error::Start(OperationError::Transport {
                primary,
                cleanup: self.cleanup(delay, now_ms),
            }));
        }
        if let Err(primary) = self.scan.attach_probe(probe) {
            return Err(Error::Start(OperationError::Transport {
                primary,
                cleanup: self.cleanup(delay, now_ms),
            }));
        }
        let mut row = [0; DMA_ROW_BYTES];
        let mut samples = [TimingSample::EMPTY; ROWS];
        for (index, sample) in samples.iter_mut().enumerate() {
            if let Err(primary) = logic::verify_refresh_logic(&mut self.bus) {
                return Err(Error::Logic {
                    primary,
                    cleanup: self.cleanup(delay, now_ms),
                });
            }
            // Keep the sweep unchanged. The strict check exercises both
            // freshly staged and repeated transfers for each pattern.
            let pattern_index = if sweep { index } else { index / 2 };
            let repeat = !sweep && index % 2 == 1;
            uniform_row([0xaa, 0x55, 0, 0xff][pattern_index % 4], &mut row);
            let guard = if sweep {
                GUARD_PERIODS[index / 4]
            } else {
                SOURCE_RELEASE_GUARD_PERIODS
            };
            *sample = match self.scan.measured_row(probe, &row, guard, repeat) {
                Ok(actual) => actual,
                Err(primary) => {
                    return Err(Error::Row {
                        index,
                        primary,
                        cleanup: self.cleanup(delay, now_ms),
                    });
                }
            };
            let counts = sample.counts;
            // Only the swept SPH count may vary. Reject physically
            // impossible counts, clock/latch faults and data mismatches.
            if counts.cl != EXPECTED.cl
                || counts.le != EXPECTED.le
                || !(0..=EXPECTED.cl).contains(&counts.sph_low)
                || (!sweep && counts.sph_low != EXPECTED.sph_low)
            {
                return Err(Error::Counts {
                    index,
                    actual: counts,
                    cleanup: self.cleanup(delay, now_ms),
                });
            }
            if !sample.data_matches() {
                return Err(Error::DataCounts {
                    index,
                    actual: *sample,
                    cleanup: self.cleanup(delay, now_ms),
                });
            }
        }
        #[cfg(feature = "uniform-frame")]
        if !sweep {
            // Exercise the identical 720-row sender for each pattern,
            // without vertical scan start, bias or OE. Each row is counted.
            for (group, pattern) in [0xaa, 0x55, 0, 0xff].into_iter().enumerate() {
                if let Err(primary) = logic::verify_refresh_logic(&mut self.bus) {
                    return Err(Error::Logic {
                        primary,
                        cleanup: self.cleanup(delay, now_ms),
                    });
                }
                uniform_row(pattern, &mut row);
                if let Err(primary) = self.scan.measured_uniform(probe, &row, now_ms()) {
                    return Err(Error::Row {
                        index: ROWS + group * crate::HEIGHT,
                        primary,
                        cleanup: self.cleanup(delay, now_ms),
                    });
                }
            }
        }
        if let Err(primary) = logic::verify_refresh_logic(&mut self.bus) {
            return Err(Error::Logic {
                primary,
                cleanup: self.cleanup(delay, now_ms),
            });
        }
        let cleanup = self.cleanup(delay, now_ms);
        if !cleanup.verified() {
            return Err(Error::Shutdown(cleanup));
        }
        if !sweep {
            self.state = State::Idle;
        }
        Ok(TimingReport { samples })
    }
}

impl<I: I2c, T: ScanControl> Controller<I, T> {
    /// One explicitly authorized bias ramp with OE low. No frame operations
    /// are available through this boundary. Do not retain live rails for
    /// operator input; immediately perform the ordinary checked shutdown.
    pub(crate) fn bias_check<D: DelayNs>(
        &mut self,
        delay: &mut D,
        mut now_ms: impl FnMut() -> u64,
    ) -> Result<(), OperationError<I::Error, T::Error>> {
        self.prepare_bias(delay, &mut now_ms)?;
        let cleanup = self.cleanup(delay, now_ms);
        if !cleanup.verified() {
            return Err(OperationError::Shutdown(cleanup));
        }
        self.state = State::Idle;
        Ok(())
    }
}
