// SPDX-License-Identifier: Apache-2.0

//! Shared refresh error, scan deadline and diagnostic timing profile types.

use super::{Cleanup, OperationError};
use crate::refresh_plan::FrameStep;

// Conservative scan budget for the full grayscale refresh. Power-up, each
// frame and cleanup retain their own bounded operations.
const SCAN_BUDGET_MS: u64 = 15_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum DeadlineReason {
    Timeout,
    ClockRegressed,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct TransactionProfile {
    pub total: u32,
    pub power_up: u32,
    pub arm: u32,
    pub arm_us: u64,
    pub rail_before: u32,
    pub setup: u32,
    pub spv: u32,
    pub rows: u32,
    pub settle: u32,
    pub rail_after: u32,
    pub disarm: u32,
    pub disarm_us: u64,
    pub shutdown: u32,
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

impl<I, T> RefreshError<I, T> {
    /// Whether the terminal cleanup report contains verified digital shutdown
    /// evidence. A scan completion or reset alone is not evidence.
    pub(crate) fn containment_verified(&self) -> bool {
        fn operation_verified<I, T>(error: &OperationError<I, T>) -> bool {
            match error {
                OperationError::Shutdown(cleanup)
                | OperationError::Transport { cleanup, .. }
                | OperationError::Bias { cleanup, .. }
                | OperationError::Supervision { cleanup, .. } => cleanup.verified(),
                OperationError::Logic(super::super::logic::EnableError::AfterWake {
                    cleanup,
                    ..
                }) => cleanup
                    .as_ref()
                    .is_ok_and(super::super::recovery::RecoveryReport::digital_shutdown_verified),
                OperationError::Logic(_) | OperationError::InvalidState(_) => false,
            }
        }
        match self {
            Self::Start(error) | Self::Finish(error) => operation_verified(error),
            Self::Frame { primary, .. } => operation_verified(primary),
            Self::Deadline { cleanup, .. } => cleanup.verified(),
        }
    }
}

pub(super) fn check(start: u64, now: u64) -> Result<(), DeadlineReason> {
    match now.checked_sub(start) {
        None => Err(DeadlineReason::ClockRegressed),
        Some(ms) if ms >= SCAN_BUDGET_MS => Err(DeadlineReason::Timeout),
        Some(_) => Ok(()),
    }
}

/// Private frame-boundary events. No per-row timestamp or serial output.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ProfileEvent {
    Begin,
    ScanBegin,
    FrameBegin(bool),
    RailBeforeDone,
    SpvStart,
    SpvEnd,
    RowsStart,
    RowsEnd,
    BodyDone,
    FrameDone,
    ScanEnd,
    Finished,
}

#[cfg(any(test, feature = "diagnostics"))]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct FrameProfile {
    pub frames: usize,
    pub rail_before_us: u64,
    pub setup_us: u64,
    /// Included in setup_us, not an additional phase.
    pub spv_us: u64,
    pub rows_us: u64,
    pub settle_us: u64,
    pub rail_after_us: u64,
}

#[cfg(any(test, feature = "diagnostics"))]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct RefreshProfile {
    pub total_us: u64,
    pub power_up_us: u64,
    pub scan_us: u64,
    pub shutdown_us: u64,
    pub uniform: FrameProfile,
    pub image: FrameProfile,
    /// False on a regressing diagnostic clock. Not a safety result.
    pub valid: bool,
}

#[cfg(any(test, feature = "diagnostics"))]
pub(crate) struct ProfileCollector {
    profile: RefreshProfile,
    start: u64,
    scan_start: u64,
    phase_start: u64,
    spv_start: u64,
    last: u64,
    uniform: bool,
}

#[cfg(any(test, feature = "diagnostics"))]
impl ProfileCollector {
    pub(crate) fn new() -> Self {
        Self {
            profile: RefreshProfile {
                valid: true,
                ..RefreshProfile::default()
            },
            start: 0,
            scan_start: 0,
            phase_start: 0,
            spv_start: 0,
            last: 0,
            uniform: false,
        }
    }

    pub(crate) fn record(&mut self, event: ProfileEvent, now: u64) {
        if now < self.last {
            self.profile.valid = false;
        }
        self.last = now;
        let elapsed = now.saturating_sub(self.phase_start);
        let group = if self.uniform {
            &mut self.profile.uniform
        } else {
            &mut self.profile.image
        };
        match event {
            ProfileEvent::Begin => self.start = now,
            ProfileEvent::ScanBegin => {
                self.profile.power_up_us = now.saturating_sub(self.start);
                self.scan_start = now;
            }
            ProfileEvent::FrameBegin(uniform) => {
                self.uniform = uniform;
                self.phase_start = now;
            }
            ProfileEvent::RailBeforeDone => {
                group.rail_before_us = group.rail_before_us.saturating_add(elapsed);
                self.phase_start = now;
            }
            ProfileEvent::SpvStart => self.spv_start = now,
            ProfileEvent::SpvEnd => {
                group.spv_us = group
                    .spv_us
                    .saturating_add(now.saturating_sub(self.spv_start));
            }
            ProfileEvent::RowsStart => {
                group.setup_us = group.setup_us.saturating_add(elapsed);
                self.phase_start = now;
            }
            ProfileEvent::RowsEnd => {
                group.rows_us = group.rows_us.saturating_add(elapsed);
                self.phase_start = now;
            }
            ProfileEvent::BodyDone => {
                group.settle_us = group.settle_us.saturating_add(elapsed);
                self.phase_start = now;
            }
            ProfileEvent::FrameDone => {
                group.rail_after_us = group.rail_after_us.saturating_add(elapsed);
                group.frames += 1;
            }
            ProfileEvent::ScanEnd => {
                self.profile.scan_us = now.saturating_sub(self.scan_start);
                self.phase_start = now;
            }
            ProfileEvent::Finished => {
                self.profile.shutdown_us = elapsed;
                self.profile.total_us = now.saturating_sub(self.start);
            }
        }
    }

    pub(crate) fn finish(self) -> RefreshProfile {
        self.profile
    }
}
