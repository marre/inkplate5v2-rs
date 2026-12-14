// SPDX-License-Identifier: Apache-2.0

//! Fixed demo-only logic test. No bias or OE activation path.

use super::{Cleanup, Controller, FrameScan, OperationError, State, logic};
use crate::{refresh_plan::uniform_row, scanline::DMA_ROW_BYTES};
use embedded_hal::{delay::DelayNs, i2c::I2c};

pub(crate) const ROWS: usize = 32;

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

pub(crate) trait DiagnosticScan: FrameScan {
    type Probe;

    fn attach_probe(&mut self, probe: &mut Self::Probe) -> Result<(), Self::Error>;
    fn measured_row(
        &mut self,
        probe: &mut Self::Probe,
        row: &[u8; DMA_ROW_BYTES],
    ) -> Result<PadCounts, Self::Error>;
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
    Shutdown(Cleanup<I, T>),
}

type CheckResult<I, T> = Result<LogicCheckReport, Error<I, T>>;

impl<I: I2c, T: DiagnosticScan> Controller<I, T> {
    /// Exercise actual DMA, GPIO and row-latch operations with logic power
    /// only. This is not a full frame and never requests panel bias.
    /// Successful digital checks do not prove physical waveform timing.
    pub(crate) fn logic_check<D: DelayNs>(
        &mut self,
        probe: &mut T::Probe,
        delay: &mut D,
        mut now_ms: impl FnMut() -> u64,
    ) -> CheckResult<I::Error, T::Error> {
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
        let mut counts = EXPECTED;
        for index in 0..ROWS {
            if let Err(primary) = logic::verify_refresh_logic(&mut self.bus) {
                return Err(Error::Logic {
                    primary,
                    cleanup: self.cleanup(delay, now_ms),
                });
            }
            uniform_row([0xaa, 0x55, 0, 0xff][index % 4], &mut row);
            counts = match self.scan.measured_row(probe, &row) {
                Ok(actual) => actual,
                Err(primary) => {
                    return Err(Error::Row {
                        index,
                        primary,
                        cleanup: self.cleanup(delay, now_ms),
                    });
                }
            };
            if counts != EXPECTED {
                return Err(Error::Counts {
                    index,
                    actual: counts,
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
        self.state = State::Idle;
        Ok(LogicCheckReport { rows: ROWS, counts })
    }
}
