// SPDX-License-Identifier: Apache-2.0

//! Shared refresh operation state machine.
//!
//! The blocking refresh and the async worker both poll this single
//! implementation. Power-up ramp and shutdown/fault cleanup return qualified
//! wait requests; the 58-frame scan and its timing-critical operations remain
//! synchronous and are never split at await points.

use core::mem;

use super::super::{
    bias,
    expander::SpvPlan,
    logic, recovery,
    resume::Step,
    supervision::{IrqLine, MonitorFault, MonitorPhase, SupervisionError},
};
use super::{
    Cleanup, CleanupPrelude, Controller, OperationError, ScanControl, State,
    optical::ExplicitOpticalScan,
    refresh::{DeadlineReason, ProfileEvent, RefreshError},
};
use crate::{
    Frame,
    explicit_frame::cadence::CycleReport,
    refresh_plan::{FULL_FRAMES, FrameStep, full_step},
    timing::{self, Step as TimingStep},
};
use embedded_hal::{delay::DelayNs, i2c::I2c};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OperationPhase {
    PowerUp,
    BiasRamp,
    Scan,
    ScanComplete,
    Shutdown,
    FaultCleanup,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OperationNotice {
    Phase(OperationPhase),
    ScanComplete,
}

pub(crate) enum OperationPrimary<Ie, Te> {
    InvalidState(State),
    Logic(logic::EnableError<Ie>),
    Transport(Te),
    Bias(bias::Error<Ie>),
    Supervision(SupervisionError<Ie>),
}

impl<Ie, Te> OperationPrimary<Ie, Te> {
    fn with_cleanup(self, cleanup: Cleanup<Ie, Te>) -> OperationError<Ie, Te> {
        match self {
            Self::InvalidState(state) => OperationError::InvalidState(state),
            Self::Logic(error) => OperationError::Logic(error),
            Self::Transport(primary) => OperationError::Transport { primary, cleanup },
            Self::Bias(primary) => OperationError::Bias { primary, cleanup },
            Self::Supervision(primary) => OperationError::Supervision { primary, cleanup },
        }
    }
}

pub(crate) enum FailureSlot<Ie, Te> {
    Start(OperationPrimary<Ie, Te>),
    Frame {
        index: usize,
        step: FrameStep,
        primary: OperationPrimary<Ie, Te>,
    },
    Deadline {
        completed: usize,
        reason: DeadlineReason,
    },
    Finish(OperationPrimary<Ie, Te>),
}

impl<Ie, Te> FailureSlot<Ie, Te> {
    fn into_refresh_error(self, cleanup: Cleanup<Ie, Te>) -> RefreshError<Ie, Te> {
        match self {
            Self::Start(primary) => RefreshError::Start(primary.with_cleanup(cleanup)),
            Self::Frame {
                index,
                step,
                primary,
            } => RefreshError::Frame {
                index,
                step,
                primary: primary.with_cleanup(cleanup),
            },
            Self::Deadline { completed, reason } => RefreshError::Deadline {
                completed,
                reason,
                cleanup,
            },
            Self::Finish(primary) => RefreshError::Finish(primary.with_cleanup(cleanup)),
        }
    }
}

#[allow(clippy::large_enum_variant)]
// Stack/worker state only; the crate is allocation-free so variants are not boxed.
enum RefreshStage<Ie, Te> {
    Begin,
    Ramp {
        machine: bias::RampMachine,
    },
    ArmEnable,
    Scan {
        started: u64,
        session_us: u64,
    },
    Cleanup {
        failure: Option<FailureSlot<Ie, Te>>,
        cycle: Option<CycleReport>,
        prelude: Option<CleanupPrelude<Ie, Te>>,
        recovery: recovery::RecoveryMachine<Ie>,
        shutdown_tx_start: u32,
    },
    Finished,
}

/// Allocation-free shared refresh operation state machine.
pub(crate) struct RefreshMachine<Ie, Te> {
    stage: RefreshStage<Ie, Te>,
    power_up_tx_start: u32,
    refresh_tx_start: u32,
    phase: Option<OperationPhase>,
}

impl<Ie, Te> RefreshMachine<Ie, Te> {
    pub(crate) fn new() -> Self {
        Self {
            stage: RefreshStage::Begin,
            power_up_tx_start: 0,
            refresh_tx_start: 0,
            phase: None,
        }
    }

    fn notice_phase(&mut self, notice: &mut impl FnMut(OperationNotice), phase: OperationPhase) {
        if self.phase != Some(phase) {
            self.phase = Some(phase);
            notice(OperationNotice::Phase(phase));
        }
    }

    fn enter_cleanup<I, T, L>(
        &mut self,
        controller: &mut Controller<I, T, L>,
        failure: Option<FailureSlot<Ie, Te>>,
        cycle: Option<CycleReport>,
        now_us: &mut impl FnMut() -> u64,
        notice: &mut impl FnMut(OperationNotice),
    ) where
        I: I2c<Error = Ie>,
        T: ExplicitOpticalScan + ScanControl<Error = Te>,
        L: IrqLine,
    {
        let shutdown_tx_start = controller.bus.transactions();
        let prelude = controller.begin_cleanup(now_us);
        self.notice_phase(
            notice,
            if failure.is_some() {
                OperationPhase::FaultCleanup
            } else {
                OperationPhase::Shutdown
            },
        );
        self.stage = RefreshStage::Cleanup {
            failure,
            cycle,
            prelude: Some(prelude),
            recovery: recovery::RecoveryMachine::new(),
            shutdown_tx_start,
        };
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn poll<I, T, L>(
        &mut self,
        controller: &mut Controller<I, T, L>,
        frame: Frame<'_>,
        delay: &mut impl DelayNs,
        now_ms: &mut impl FnMut() -> u64,
        now_us: &mut impl FnMut() -> u64,
        observe: &mut impl FnMut(ProfileEvent),
        notice: &mut impl FnMut(OperationNotice),
    ) -> Step<Result<CycleReport, RefreshError<Ie, Te>>>
    where
        I: I2c<Error = Ie>,
        T: ExplicitOpticalScan + ScanControl<Error = Te>,
        L: IrqLine,
    {
        loop {
            match mem::replace(&mut self.stage, RefreshStage::Finished) {
                RefreshStage::Begin => {
                    if controller.state != State::Idle {
                        return Step::Done(Err(RefreshError::Start(OperationError::InvalidState(
                            controller.state,
                        ))));
                    }
                    self.notice_phase(notice, OperationPhase::PowerUp);
                    controller.state = State::Faulted;
                    self.refresh_tx_start = controller.bus.transactions();
                    self.power_up_tx_start = controller.bus.transactions();
                    if let Err(error) =
                        logic::enable_for_refresh(&mut controller.bus, delay, &mut *now_ms)
                    {
                        return Step::Done(Err(RefreshError::Start(OperationError::Logic(error))));
                    }
                    let result = (|| -> Result<(), OperationPrimary<Ie, Te>> {
                        logic::verify_refresh_logic(&mut controller.bus)
                            .map_err(|error| OperationPrimary::Bias(bias::Error::Logic(error)))?;
                        controller
                            .scan
                            .optical_configure()
                            .map_err(OperationPrimary::Transport)?;
                        controller
                            .scan
                            .optical_route_idle()
                            .map_err(OperationPrimary::Transport)?;
                        logic::verify_refresh_logic(&mut controller.bus)
                            .map_err(|error| OperationPrimary::Bias(bias::Error::Logic(error)))?;
                        controller
                            .scan
                            .optical_begin_session()
                            .map_err(OperationPrimary::Transport)?;
                        Ok(())
                    })();
                    match result {
                        Ok(()) => {
                            self.stage = RefreshStage::Ramp {
                                machine: bias::RampMachine::new(),
                            };
                        }
                        Err(primary) => {
                            self.enter_cleanup(
                                controller,
                                Some(FailureSlot::Start(primary)),
                                None,
                                now_us,
                                notice,
                            );
                        }
                    }
                }
                RefreshStage::Ramp { mut machine } => {
                    self.notice_phase(notice, OperationPhase::BiasRamp);
                    match machine.poll(&mut controller.bus, now_ms) {
                        Step::Wait(wait) => {
                            self.stage = RefreshStage::Ramp { machine };
                            return Step::Wait(wait);
                        }
                        Step::Done(Ok(())) => {
                            self.stage = RefreshStage::ArmEnable;
                        }
                        Step::Done(Err(primary)) => {
                            self.enter_cleanup(
                                controller,
                                Some(FailureSlot::Start(OperationPrimary::Bias(primary))),
                                None,
                                now_us,
                                notice,
                            );
                        }
                    }
                }
                RefreshStage::ArmEnable => {
                    self.notice_phase(notice, OperationPhase::PowerUp);
                    let result = (|| -> Result<(), OperationPrimary<Ie, Te>> {
                        let arm_tx_start = controller.bus.transactions();
                        let arm_start = now_us();
                        let arm_result = controller.arm_supervision();
                        let arm_us = now_us().saturating_sub(arm_start);
                        controller.transactions.arm =
                            controller.bus.transactions().saturating_sub(arm_tx_start);
                        controller.transactions.arm_us = arm_us;
                        if let Some(Err(primary)) = arm_result {
                            return Err(OperationPrimary::Supervision(primary));
                        }
                        let output_result = {
                            let Controller {
                                bus, supervision, ..
                            } = controller;
                            match supervision.inner_mut() {
                                Some(supervisor) => bias::enable_output_armed(bus, supervisor),
                                None => bias::enable_output(bus),
                            }
                        };
                        if let Err(primary) = output_result {
                            return Err(OperationPrimary::Bias(primary));
                        }
                        controller.transactions.power_up = controller
                            .bus
                            .transactions()
                            .saturating_sub(self.power_up_tx_start);
                        controller.bus.mark_verified();
                        controller.spv_plan = SpvPlan::from_verified(&controller.bus);
                        controller.state = State::On;
                        Ok(())
                    })();
                    match result {
                        Ok(()) => {
                            let started = now_ms();
                            let session_us = now_us();
                            observe(ProfileEvent::ScanBegin);
                            self.notice_phase(notice, OperationPhase::Scan);
                            self.stage = RefreshStage::Scan {
                                started,
                                session_us,
                            };
                        }
                        Err(primary) => {
                            self.enter_cleanup(
                                controller,
                                Some(FailureSlot::Start(primary)),
                                None,
                                now_us,
                                notice,
                            );
                        }
                    }
                }
                RefreshStage::Scan {
                    started,
                    session_us,
                } => {
                    self.notice_phase(notice, OperationPhase::Scan);
                    match Self::scan_session(
                        controller, frame, started, session_us, now_ms, now_us, observe, notice,
                    ) {
                        Ok(cycle) => {
                            self.enter_cleanup(controller, None, Some(cycle), now_us, notice);
                        }
                        Err(failure) => {
                            self.enter_cleanup(controller, Some(failure), None, now_us, notice);
                        }
                    }
                }
                RefreshStage::Cleanup {
                    failure,
                    cycle,
                    mut prelude,
                    mut recovery,
                    shutdown_tx_start,
                } => {
                    let result = recovery.poll(&mut controller.bus, now_ms);
                    match result {
                        Step::Wait(wait) => {
                            self.stage = RefreshStage::Cleanup {
                                failure,
                                cycle,
                                prelude,
                                recovery,
                                shutdown_tx_start,
                            };
                            return Step::Wait(wait);
                        }
                        Step::Done(power) => {
                            let Some(prelude) = prelude.take() else {
                                return Step::Done(Err(RefreshError::Finish(
                                    OperationError::InvalidState(controller.state),
                                )));
                            };
                            let cleanup = prelude.finish(power);
                            controller.transactions.shutdown = controller
                                .bus
                                .transactions()
                                .saturating_sub(shutdown_tx_start);
                            controller.transactions.disarm = cleanup.disarm_tx;
                            controller.transactions.disarm_us = cleanup.disarm_us;
                            if let Some(failure) = failure {
                                return Step::Done(Err(failure.into_refresh_error(cleanup)));
                            }
                            if !cleanup.verified() {
                                return Step::Done(Err(RefreshError::Finish(
                                    OperationError::Shutdown(cleanup),
                                )));
                            }
                            if !cleanup.monitor.events_clean() {
                                let evidence = cleanup.monitor.first_event.unwrap_or_default();
                                return Step::Done(Err(RefreshError::Finish(
                                    OperationError::Supervision {
                                        primary: SupervisionError::Monitor(
                                            MonitorFault::UnexpectedEvent(evidence),
                                        ),
                                        cleanup,
                                    },
                                )));
                            }
                            if let Err(primary) = controller.scan.optical_end_session() {
                                return Step::Done(Err(RefreshError::Finish(
                                    OperationError::Transport { primary, cleanup },
                                )));
                            }
                            controller.transactions.total = controller
                                .bus
                                .transactions()
                                .saturating_sub(self.refresh_tx_start);
                            controller.state = State::Idle;
                            let Some(cycle) = cycle else {
                                return Step::Done(Err(RefreshError::Finish(
                                    OperationError::InvalidState(controller.state),
                                )));
                            };
                            return Step::Done(Ok(cycle));
                        }
                    }
                }
                RefreshStage::Finished => {
                    return Step::Done(Err(RefreshError::Start(OperationError::InvalidState(
                        controller.state,
                    ))));
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn scan_session<I, T, L>(
        controller: &mut Controller<I, T, L>,
        frame: Frame<'_>,
        started: u64,
        session_us: u64,
        now_ms: &mut impl FnMut() -> u64,
        now_us: &mut impl FnMut() -> u64,
        observe: &mut impl FnMut(ProfileEvent),
        notice: &mut impl FnMut(OperationNotice),
    ) -> Result<CycleReport, FailureSlot<Ie, Te>>
    where
        I: I2c<Error = Ie>,
        T: ExplicitOpticalScan + ScanControl<Error = Te>,
        L: IrqLine,
    {
        let mut cycle = CycleReport {
            min_margin_us: u64::MAX,
            uniform_range_us: [u64::MAX, 0],
            image_range_us: [u64::MAX, 0],
            ..Default::default()
        };
        let mut rail_before_tx = 0u32;
        let mut setup_tx = 0u32;
        let mut spv_tx = 0u32;
        let mut rows_tx = 0u32;
        let mut settle_tx = 0u32;
        let mut rail_after_tx = 0u32;
        let simple_scan = controller.supervision.simple_scan();
        for index in 0..FULL_FRAMES {
            if let Err(reason) = super::refresh::check(started, now_ms()) {
                return Err(FailureSlot::Deadline {
                    completed: index,
                    reason,
                });
            }
            let step = full_step(index).expect("fixed refresh plan");
            let image = matches!(step, FrameStep::Image(_));
            observe(ProfileEvent::FrameBegin(!image));
            let frame_us_start = now_us();
            controller.state = State::Faulted;
            let frame_tx_start = controller.bus.transactions();
            if index == 0 && !simple_scan {
                if let Err(primary) = controller.verify_output_current() {
                    return Err(FailureSlot::Frame {
                        index,
                        step,
                        primary: OperationPrimary::Bias(primary),
                    });
                }
                rail_before_tx = rail_before_tx
                    .saturating_add(controller.bus.transactions().saturating_sub(frame_tx_start));
                observe(ProfileEvent::RailBeforeDone);
            }
            let setup_tx_start = controller.bus.transactions();
            if let Err(primary) = controller.scan.optical_begin_frame() {
                return Err(FailureSlot::Frame {
                    index,
                    step,
                    primary: OperationPrimary::Transport(primary),
                });
            }
            if let Err(primary) = controller.scan.optical_prepare_frame(frame, step) {
                return Err(FailureSlot::Frame {
                    index,
                    step,
                    primary: OperationPrimary::Transport(primary),
                });
            }
            for &vertical in timing::FRAME_START {
                if let TimingStep::Spv(high) = vertical {
                    observe(ProfileEvent::SpvStart);
                    let spv_tx_start = controller.bus.transactions();
                    let result = controller.set_scan_spv_current(high);
                    spv_tx = spv_tx
                        .saturating_add(controller.bus.transactions().saturating_sub(spv_tx_start));
                    observe(ProfileEvent::SpvEnd);
                    if let Err(primary) = result {
                        return Err(FailureSlot::Frame {
                            index,
                            step,
                            primary: OperationPrimary::Bias(primary),
                        });
                    }
                } else if let Err(primary) = controller.scan.optical_direct_step(vertical) {
                    return Err(FailureSlot::Frame {
                        index,
                        step,
                        primary: OperationPrimary::Transport(primary),
                    });
                }
            }
            if let Err(primary) = controller.scan.optical_end_vertical() {
                return Err(FailureSlot::Frame {
                    index,
                    step,
                    primary: OperationPrimary::Transport(primary),
                });
            }
            observe(ProfileEvent::RowsStart);
            setup_tx = setup_tx
                .saturating_add(controller.bus.transactions().saturating_sub(setup_tx_start));
            let rows_tx_start = controller.bus.transactions();
            let rows_result = {
                let Controller {
                    scan, supervision, ..
                } = controller;
                let mut checkpoint = || {
                    supervision
                        .inner_mut()
                        .is_some_and(|s| s.line_check(MonitorPhase::Transport).is_some())
                };
                scan.optical_run_rows(frame, step, index, &mut cycle, &mut checkpoint, None)
            };
            if let Err(primary) = rows_result {
                return Err(FailureSlot::Frame {
                    index,
                    step,
                    primary: OperationPrimary::Transport(primary),
                });
            }
            observe(ProfileEvent::RowsEnd);
            rows_tx =
                rows_tx.saturating_add(controller.bus.transactions().saturating_sub(rows_tx_start));
            let settle_tx_start = controller.bus.transactions();
            for &settle in timing::FRAME_SETTLE {
                if let Err(primary) = controller.scan.optical_direct_step(settle) {
                    return Err(FailureSlot::Frame {
                        index,
                        step,
                        primary: OperationPrimary::Transport(primary),
                    });
                }
            }
            observe(ProfileEvent::BodyDone);
            settle_tx = settle_tx.saturating_add(
                controller
                    .bus
                    .transactions()
                    .saturating_sub(settle_tx_start),
            );
            let rail_after_tx_start = controller.bus.transactions();
            if !simple_scan && let Err(primary) = controller.verify_output_current() {
                return Err(FailureSlot::Frame {
                    index,
                    step,
                    primary: OperationPrimary::Bias(primary),
                });
            }
            controller.state = State::On;
            let frame_us = now_us().saturating_sub(frame_us_start);
            let range = if image {
                &mut cycle.image_range_us
            } else {
                &mut cycle.uniform_range_us
            };
            range[0] = range[0].min(frame_us);
            range[1] = range[1].max(frame_us);
            cycle.frames += 1;
            observe(ProfileEvent::FrameDone);
            if !simple_scan {
                rail_after_tx = rail_after_tx.saturating_add(
                    controller
                        .bus
                        .transactions()
                        .saturating_sub(rail_after_tx_start),
                );
            }
        }
        if let Err(reason) = super::refresh::check(started, now_ms()) {
            return Err(FailureSlot::Deadline {
                completed: FULL_FRAMES,
                reason,
            });
        }
        controller.transactions.rail_before = rail_before_tx;
        controller.transactions.setup = setup_tx;
        controller.transactions.spv = spv_tx;
        controller.transactions.rows = rows_tx;
        controller.transactions.settle = settle_tx;
        controller.transactions.rail_after = rail_after_tx;
        cycle.elapsed_us = now_us().saturating_sub(session_us);
        observe(ProfileEvent::ScanEnd);
        notice(OperationNotice::ScanComplete);

        if controller.state != State::On {
            return Err(FailureSlot::Finish(OperationPrimary::InvalidState(
                controller.state,
            )));
        }
        if controller.supervision.simple_scan() {
            let final_audit_tx_start = controller.bus.transactions();
            if let Err(primary) = controller.verify_output_current() {
                return Err(FailureSlot::Finish(OperationPrimary::Bias(primary)));
            }
            controller.transactions.rail_after = controller
                .bus
                .transactions()
                .saturating_sub(final_audit_tx_start);
        }
        let final_event = controller
            .supervision
            .inner_mut()
            .and_then(|supervisor| supervisor.line_check(MonitorPhase::FinalCheck));
        if let Some(evidence) = final_event {
            return Err(FailureSlot::Finish(OperationPrimary::Supervision(
                SupervisionError::Monitor(MonitorFault::UnexpectedEvent(evidence)),
            )));
        }
        Ok(cycle)
    }
}
