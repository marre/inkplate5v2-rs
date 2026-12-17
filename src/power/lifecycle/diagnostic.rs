// SPDX-License-Identifier: Apache-2.0

//! Fixed demo-only logic and separately armed bias diagnostics.

use super::{Cleanup, Controller, FrameScan, OperationError, ScanControl, State, logic};
#[cfg(any(test, feature = "native16-probe"))]
use crate::dma_timing::NativeRowPattern;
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

    fn data_matches(&self) -> bool {
        let d0 = if self.pattern & 1 != 0 { 320 } else { 0 };
        let d1 = if self.pattern & 2 != 0 { 320 } else { 0 };
        self.d0_high == d0 && self.d1_high == d1
    }
}

#[derive(Debug, Eq, PartialEq)]
pub struct TimingReport {
    pub samples: [TimingSample; ROWS],
}

pub(crate) trait DiagnosticScan: FrameScan {
    type Probe;

    fn attach_probe(&mut self, probe: &mut Self::Probe) -> Result<(), Self::Error>;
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
    #[cfg(any(test, feature = "native16-probe"))]
    NativeCounts {
        actual: NativeCounts,
        cleanup: Cleanup<I, T>,
    },
    #[cfg(any(test, feature = "native16-probe"))]
    NativeStage {
        primary: T,
        stop: Result<(), T>,
    },
    #[cfg(any(test, feature = "native16-probe"))]
    NativeSequenceCounts {
        plan: NativeRowsPlan,
        index: usize,
        actual: TimingSample,
        cleanup: Cleanup<I, T>,
    },
    #[cfg(any(test, feature = "native16-probe"))]
    NativeFinish {
        primary: T,
        cleanup: Cleanup<I, T>,
    },
    #[cfg(any(test, feature = "native16-probe"))]
    NativeSequenceRelease {
        plan: NativeRowsPlan,
        actual: ClockRelease,
        cleanup: Cleanup<I, T>,
    },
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

#[cfg(any(test, feature = "native16-probe"))]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeRowsPlan {
    TwoAsymmetric,
    ThirtyTwo,
    UniformFrame,
}

#[cfg(any(test, feature = "native16-probe"))]
impl NativeRowsPlan {
    pub(crate) const fn rows(self) -> usize {
        match self {
            Self::TwoAsymmetric => 2,
            Self::ThirtyTwo => 32,
            Self::UniformFrame => 720,
        }
    }

    pub(crate) fn step(self, index: usize) -> Option<NativeStep> {
        if index >= self.rows() {
            return None;
        }
        let (slot, pattern) = match self {
            Self::TwoAsymmetric => match index {
                0 => (0, NativeRowPattern::ProbeD0),
                1 => (1, NativeRowPattern::ProbeD1),
                _ => return None,
            },
            Self::ThirtyTwo => (0, NativeRowPattern::ProbeMixed),
            Self::UniformFrame => (0, NativeRowPattern::UniformAA),
        };
        Some(NativeStep {
            index,
            slot,
            pattern,
        })
    }
}

#[cfg(any(test, feature = "native16-probe"))]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeRowsStrategy {
    Baseline,
    ReuseDescriptor,
    SkipReset,
    ReuseAndSkipReset,
}

#[cfg(any(test, feature = "native16-probe"))]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct NativeSequence {
    pub(crate) plan: NativeRowsPlan,
    pub(crate) strategy: NativeRowsStrategy,
}

#[cfg(any(test, feature = "native16-probe"))]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct NativeStep {
    pub(crate) index: usize,
    pub(crate) slot: usize,
    pub(crate) pattern: NativeRowPattern,
}

#[cfg(any(test, feature = "native16-probe"))]
#[derive(Debug, Eq, PartialEq)]
pub struct NativeRowsReport {
    pub plan: NativeRowsPlan,
    pub strategy: NativeRowsStrategy,
    pub rows: usize,
    pub first: TimingSample,
    pub last: TimingSample,
    #[cfg(feature = "transport-profile")]
    pub profile: crate::NativeSequenceProfile,
}

#[cfg(any(test, feature = "native16-probe"))]
pub(crate) fn clock_release_matches(release: &ClockRelease) -> bool {
    !release.driven_high
        && release.cl_before_disconnect == EXPECTED.cl
        && !release.handover_high
        && release.cl_after_disconnect == EXPECTED.cl
        && release.cl_before_release == EXPECTED.cl
        && release.released_high
        && release.cl_after_release == EXPECTED.cl
}

#[cfg(any(test, feature = "native16-probe"))]
pub(crate) trait NativeSequenceScan: DiagnosticScan {
    type Storage;
    fn stage_native_sequence(
        &mut self,
        storage: Self::Storage,
        plan: NativeRowsPlan,
    ) -> Result<(), Self::Error>;
    fn native_begin(&mut self, probe: &mut Self::Probe) -> Result<(), Self::Error>;
    fn native_step(
        &mut self,
        probe: &mut Self::Probe,
        step: NativeStep,
        strategy: NativeRowsStrategy,
    ) -> Result<TimingSample, Self::Error>;
    fn native_finish(&mut self, probe: &mut Self::Probe) -> Result<ClockRelease, Self::Error>;
    #[cfg(feature = "transport-profile")]
    fn native_profile(&self) -> crate::NativeSequenceProfile;
}

#[cfg(all(feature = "transport-profile", any(test, feature = "native16-probe")))]
fn measure_i2c<T>(
    profile: &mut crate::NativeSequenceProfile,
    now_us: &mut impl FnMut() -> u64,
    verify: impl FnOnce() -> T,
) -> T {
    let start = now_us();
    let result = verify();
    match now_us().checked_sub(start) {
        Some(us) => profile.record_i2c(us),
        None => profile.invalidate(),
    }
    result
}

#[cfg(any(test, feature = "native16-probe"))]
impl<I: I2c, T: NativeSequenceScan> Controller<I, T> {
    pub(crate) fn native_rows_check<D: DelayNs>(
        &mut self,
        probe: &mut T::Probe,
        storage: T::Storage,
        plan: NativeRowsPlan,
        delay: &mut D,
        now_ms: impl FnMut() -> u64,
        now_us: impl FnMut() -> u64,
    ) -> Result<NativeRowsReport, Error<I::Error, T::Error>> {
        self.native_rows_check_strategy(
            probe,
            storage,
            NativeSequence {
                plan,
                strategy: NativeRowsStrategy::Baseline,
            },
            delay,
            now_ms,
            now_us,
        )
    }

    pub(crate) fn native_rows_check_strategy<D: DelayNs>(
        &mut self,
        probe: &mut T::Probe,
        storage: T::Storage,
        sequence: NativeSequence,
        delay: &mut D,
        mut now_ms: impl FnMut() -> u64,
        mut now_us: impl FnMut() -> u64,
    ) -> Result<NativeRowsReport, Error<I::Error, T::Error>> {
        let NativeSequence { plan, strategy } = sequence;
        if self.state != State::Idle {
            return Err(Error::Start(OperationError::InvalidState(self.state)));
        }
        self.state = State::Faulted;
        if let Err(primary) = self.scan.stage_native_sequence(storage, plan) {
            return Err(Error::NativeStage {
                primary,
                stop: self.scan.quiesce(),
            });
        }
        #[cfg(feature = "transport-profile")]
        let mut i2c_profile = crate::NativeSequenceProfile::default();
        #[cfg(not(feature = "transport-profile"))]
        let _ = &mut now_us;
        logic::enable_for_refresh(&mut self.bus, delay, &mut now_ms)
            .map_err(|error| Error::Start(OperationError::Logic(error)))?;
        #[cfg(feature = "transport-profile")]
        let verify = measure_i2c(&mut i2c_profile, &mut now_us, || {
            logic::verify_refresh_logic(&mut self.bus)
        });
        #[cfg(not(feature = "transport-profile"))]
        let verify = logic::verify_refresh_logic(&mut self.bus);
        if let Err(primary) = verify {
            return Err(Error::Logic {
                primary,
                cleanup: self.cleanup(delay, now_ms),
            });
        }
        if let Err(primary) = self.scan.native_begin(probe) {
            return Err(Error::Start(OperationError::Transport {
                primary,
                cleanup: self.cleanup(delay, now_ms),
            }));
        }
        let mut first = None;
        let mut last = None;
        for index in 0..plan.rows() {
            if index != 0 {
                #[cfg(feature = "transport-profile")]
                let verify = measure_i2c(&mut i2c_profile, &mut now_us, || {
                    logic::verify_refresh_logic(&mut self.bus)
                });
                #[cfg(not(feature = "transport-profile"))]
                let verify = logic::verify_refresh_logic(&mut self.bus);
                if let Err(primary) = verify {
                    return Err(Error::Logic {
                        primary,
                        cleanup: self.cleanup(delay, now_ms),
                    });
                }
            }
            let step = plan.step(index).expect("fixed native plan");
            let sample = match self.scan.native_step(probe, step, strategy) {
                Ok(sample) => sample,
                Err(primary) => {
                    return Err(Error::Row {
                        index,
                        primary,
                        cleanup: self.cleanup(delay, now_ms),
                    });
                }
            };
            let expected = step.pattern.expected_high();
            if sample.counts != EXPECTED
                || sample.d0_high != expected.0
                || sample.d1_high != expected.1
            {
                return Err(Error::NativeSequenceCounts {
                    plan,
                    index,
                    actual: sample,
                    cleanup: self.cleanup(delay, now_ms),
                });
            }
            if first.is_none() {
                first = Some(sample);
            }
            last = Some(sample);
        }
        let release = match self.scan.native_finish(probe) {
            Ok(release) => release,
            Err(primary) => {
                return Err(Error::NativeFinish {
                    primary,
                    cleanup: self.cleanup(delay, now_ms),
                });
            }
        };
        if !clock_release_matches(&release) {
            return Err(Error::NativeSequenceRelease {
                plan,
                actual: release,
                cleanup: self.cleanup(delay, now_ms),
            });
        }
        #[cfg(feature = "transport-profile")]
        let verify = measure_i2c(&mut i2c_profile, &mut now_us, || {
            logic::verify_refresh_logic(&mut self.bus)
        });
        #[cfg(not(feature = "transport-profile"))]
        let verify = logic::verify_refresh_logic(&mut self.bus);
        if let Err(primary) = verify {
            return Err(Error::Logic {
                primary,
                cleanup: self.cleanup(delay, now_ms),
            });
        }
        let cleanup = self.cleanup(delay, now_ms);
        if !cleanup.verified() {
            return Err(Error::Shutdown(cleanup));
        }
        let first = first.expect("fixed native plan has rows");
        let last = last.expect("fixed native plan has rows");
        #[cfg(feature = "transport-profile")]
        let profile = {
            let mut profile = self.scan.native_profile();
            profile.i2c_checks = i2c_profile.i2c_checks;
            profile.i2c_us = i2c_profile.i2c_us;
            profile.valid &= i2c_profile.valid;
            profile
        };
        #[cfg(feature = "transport-profile")]
        let report = NativeRowsReport {
            plan,
            strategy,
            rows: plan.rows(),
            first,
            last,
            profile,
        };
        #[cfg(not(feature = "transport-profile"))]
        let report = NativeRowsReport {
            plan,
            strategy,
            rows: plan.rows(),
            first,
            last,
        };
        Ok(report)
    }
}

#[cfg(any(test, feature = "native16-probe"))]
#[derive(Debug, Default)]
pub(crate) struct ClockRelease {
    pub(crate) driven_high: bool,
    pub(crate) cl_before_disconnect: i16,
    pub(crate) handover_high: bool,
    pub(crate) cl_after_disconnect: i16,
    pub(crate) cl_before_release: i16,
    pub(crate) released_high: bool,
    pub(crate) cl_after_release: i16,
}

#[cfg(any(test, feature = "native16-probe"))]
#[derive(Debug)]
pub(crate) struct NativeCounts {
    pub(crate) cl_before_tx: i16,
    pub(crate) cl_after_settle: i16,
    pub(crate) cl_after_latch: i16,
    pub(crate) release: ClockRelease,
    pub(crate) final_sample: TimingSample,
}

#[cfg(any(test, feature = "native16-probe"))]
pub(crate) trait NativeScan: DiagnosticScan {
    type Storage;
    fn stage_native(&mut self, storage: Self::Storage) -> Result<(), Self::Error>;
    /// One scoped route and transfer. Always disconnect before returning.
    fn native_row(&mut self, probe: &mut Self::Probe) -> Result<NativeCounts, Self::Error>;
}

#[cfg(any(test, feature = "native16-probe"))]
impl<I: I2c, T: NativeScan> Controller<I, T> {
    pub(crate) fn native_check<D: DelayNs>(
        &mut self,
        probe: &mut T::Probe,
        storage: T::Storage,
        delay: &mut D,
        mut now_ms: impl FnMut() -> u64,
    ) -> Result<TimingSample, Error<I::Error, T::Error>> {
        if self.state != State::Idle {
            return Err(Error::Start(OperationError::InvalidState(self.state)));
        }
        self.state = State::Faulted;
        // Change the stopped profile and build the finite list while detached.
        if let Err(primary) = self.scan.stage_native(storage) {
            // No power write has occurred. Keep the sleeping PMIC untouched.
            return Err(Error::NativeStage {
                primary,
                stop: self.scan.quiesce(),
            });
        }
        logic::enable_for_refresh(&mut self.bus, delay, &mut now_ms)
            .map_err(|error| Error::Start(OperationError::Logic(error)))?;
        if let Err(primary) = logic::verify_refresh_logic(&mut self.bus) {
            return Err(Error::Logic {
                primary,
                cleanup: self.cleanup(delay, now_ms),
            });
        }
        let actual = match self.scan.native_row(probe) {
            Ok(s) => s,
            Err(primary) => {
                return Err(Error::Row {
                    index: 0,
                    primary,
                    cleanup: self.cleanup(delay, now_ms),
                });
            }
        };
        let sample = actual.final_sample;
        if actual.cl_before_tx != 0
            || actual.cl_after_settle != EXPECTED.cl
            || actual.cl_after_latch != EXPECTED.cl
            || !clock_release_matches(&actual.release)
            || sample.counts != EXPECTED
            || sample.d0_high != 96
            || sample.d1_high != 160
        {
            return Err(Error::NativeCounts {
                actual,
                cleanup: self.cleanup(delay, now_ms),
            });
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
        Ok(sample)
    }
}
