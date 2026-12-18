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

pub(super) fn check(start: u64, now: u64) -> Result<(), DeadlineReason> {
    match now.checked_sub(start) {
        None => Err(DeadlineReason::ClockRegressed),
        Some(ms) if ms >= SCAN_BUDGET_MS => Err(DeadlineReason::Timeout),
        Some(_) => Ok(()),
    }
}

#[derive(Clone, Copy)]
enum Input<'a> {
    Gray(Frame<'a>),
    #[cfg(feature = "encoded-demo")]
    Encoded(crate::encoded::EncodedFrame<'a>),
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
        now_ms: impl FnMut() -> u64,
    ) -> RefreshResult<I::Error, T::Error> {
        self.refresh_observed(frame, delay, now_ms, |_| {})
    }

    /// Private observer; production refresh passes a statically dispatched
    /// no-op. No observer is exposed to applications during live power.
    pub(crate) fn refresh_observed<D: DelayNs>(
        &mut self,
        frame: Frame<'_>,
        delay: &mut D,
        now_ms: impl FnMut() -> u64,
        observe: impl FnMut(ProfileEvent),
    ) -> RefreshResult<I::Error, T::Error> {
        self.refresh_input(Input::Gray(frame), delay, now_ms, observe)
    }

    #[cfg(feature = "encoded-demo")]
    pub(crate) fn refresh_encoded_observed<D: DelayNs>(
        &mut self,
        frame: crate::encoded::EncodedFrame<'_>,
        delay: &mut D,
        now_ms: impl FnMut() -> u64,
        observe: impl FnMut(ProfileEvent),
    ) -> RefreshResult<I::Error, T::Error> {
        self.refresh_input(Input::Encoded(frame), delay, now_ms, observe)
    }

    fn refresh_input<D: DelayNs>(
        &mut self,
        input: Input<'_>,
        delay: &mut D,
        mut now_ms: impl FnMut() -> u64,
        mut observe: impl FnMut(ProfileEvent),
    ) -> RefreshResult<I::Error, T::Error> {
        observe(ProfileEvent::Begin);
        self.start(delay, &mut now_ms)
            .map_err(RefreshError::Start)?;
        let started = now_ms();
        observe(ProfileEvent::ScanBegin);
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
                FrameStep::Image(phase) => match input {
                    Input::Gray(frame) => Source::Image { frame, phase },
                    #[cfg(feature = "encoded-demo")]
                    Input::Encoded(frame) => {
                        if phase == crate::waveform::PHASES - 1 {
                            Source::Uniform(0)
                        } else {
                            Source::Encoded { frame, phase }
                        }
                    }
                },
            };
            observe(ProfileEvent::FrameBegin(matches!(
                step,
                FrameStep::Uniform(_)
            )));
            self.scan_frame(source, delay, &mut now_ms, &mut observe)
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
        observe(ProfileEvent::ScanEnd);
        self.finish(delay, now_ms).map_err(RefreshError::Finish)?;
        observe(ProfileEvent::Finished);
        Ok(())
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

#[cfg(any(test, feature = "demo"))]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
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

#[cfg(any(test, feature = "demo"))]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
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

#[cfg(any(test, feature = "demo"))]
pub(crate) struct ProfileCollector {
    profile: RefreshProfile,
    start: u64,
    scan_start: u64,
    phase_start: u64,
    spv_start: u64,
    last: u64,
    uniform: bool,
}

#[cfg(any(test, feature = "demo"))]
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
