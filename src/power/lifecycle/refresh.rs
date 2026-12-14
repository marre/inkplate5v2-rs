// SPDX-License-Identifier: Apache-2.0

//! Blocking full refresh under one exclusively owned power cycle.

use super::{Cleanup, Controller, FrameScan, OperationError};
use crate::{
    Frame,
    frame_scan::Source,
    refresh_plan::{FULL_FRAMES, FrameStep, full_step},
};
use embedded_hal::{delay::DelayNs, i2c::I2c};

// Conservative scan budget for the initial single-row implementation.
// Power-up, each frame, and cleanup have their own bounded operations.
const SCAN_BUDGET_MS: u64 = 15_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum DeadlineReason {
    Timeout,
    ClockRegressed,
}

#[derive(Debug)]
pub(crate) enum RefreshError<I, T> {
    Start(OperationError<I, T>),
    Frame {
        index: usize,
        step: FrameStep,
        primary: OperationError<I, T>,
    },
    Deadline {
        completed: usize,
        reason: DeadlineReason,
        cleanup: Cleanup<I, T>,
    },
    Finish(OperationError<I, T>),
}

type RefreshResult<I, T> = Result<(), RefreshError<I, T>>;

fn check(start: u64, now: u64) -> Result<(), DeadlineReason> {
    match now.checked_sub(start) {
        None => Err(DeadlineReason::ClockRegressed),
        Some(ms) if ms >= SCAN_BUDGET_MS => Err(DeadlineReason::Timeout),
        Some(_) => Ok(()),
    }
}

impl<I: I2c, T: FrameScan> Controller<I, T> {
    /// Clean, draw all grayscale phases, park, then verify shutdown.
    /// The caller owns the source frame, which remains immutable throughout.
    /// A failed frame already attempted cleanup; never repeat it or restart
    /// the partially updated panel automatically.
    pub(crate) fn refresh<D: DelayNs>(
        &mut self,
        frame: Frame<'_>,
        delay: &mut D,
        mut now_ms: impl FnMut() -> u64,
    ) -> RefreshResult<I::Error, T::Error> {
        self.start(delay, &mut now_ms)
            .map_err(RefreshError::Start)?;
        let started = now_ms();
        for index in 0..FULL_FRAMES {
            if let Err(reason) = check(started, now_ms()) {
                return Err(RefreshError::Deadline {
                    completed: index,
                    reason,
                    cleanup: self.cleanup(delay, now_ms),
                });
            }
            // The fixed plan is total for 0..FULL_FRAMES, as host-tested.
            let step = full_step(index).expect("fixed refresh plan");
            let source = match step {
                FrameStep::Uniform(byte) => Source::Uniform(byte),
                FrameStep::Image(phase) => Source::Image { frame, phase },
            };
            self.scan_frame(source, delay, &mut now_ms)
                .map_err(|primary| RefreshError::Frame {
                    index,
                    step,
                    primary,
                })?;
        }
        if let Err(reason) = check(started, now_ms()) {
            return Err(RefreshError::Deadline {
                completed: FULL_FRAMES,
                reason,
                cleanup: self.cleanup(delay, now_ms),
            });
        }
        self.finish(delay, now_ms).map_err(RefreshError::Finish)
    }
}
