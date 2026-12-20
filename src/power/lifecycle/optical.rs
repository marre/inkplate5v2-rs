// SPDX-License-Identifier: Apache-2.0

//! Powered explicit optical refresh orchestration.
//!
//! Reuses the existing logic activation, checked bias ramp, shared SPV plan
//! and ordered shutdown. With IRQ resources the normal supported path writes
//! one verified cached SPV value per transition with bounded IRQ checkpoints,
//! no intermediate frame audits and one final full audit; omitting IRQ
//! resources retains the validated polled path with its frame-boundary checks
//! and six-transaction SPV transitions. The explicit scan engine supplies
//! vertical CKV, row streams and frame boundary handover; no legacy transport
//! behavior is changed.

use super::super::supervision::{IrqLine, MonitorFault, MonitorPhase, SupervisionError};
#[cfg(any(test, feature = "diagnostics"))]
use super::Cleanup;
use super::{
    Controller, OperationError, ScanControl, State, bias, logic,
    refresh::{ProfileEvent, RefreshError, check},
};
use crate::{
    Frame,
    explicit_frame::cadence::CycleReport,
    refresh_plan::{FULL_FRAMES, FrameStep, full_step},
    timing::{self, Step},
};
use embedded_hal::{delay::DelayNs, i2c::I2c};

#[cfg(any(test, feature = "diagnostics"))]
#[derive(Debug, Default)]
pub struct ExplicitRefreshReport {
    pub profile: super::refresh::RefreshProfile,
    pub cycle: CycleReport,
    pub supervision: super::super::supervision::SupervisionReport,
    pub transactions: super::refresh::TransactionProfile,
}

#[cfg(any(test, feature = "diagnostics"))]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ExplicitLogicReport {
    pub idle_pads: u8,
    pub begin_pads: u8,
    pub vertical_pads: u8,
    pub handover_pads: u8,
    pub rows_pads: u8,
    pub second_begin_pads: u8,
    pub blocks: usize,
    pub max_refill_us: u64,
    pub min_margin_us: u64,
    pub max_late_us: u64,
    pub max_handoff_us: u64,
}

#[cfg(any(test, feature = "diagnostics"))]
#[derive(Debug)]
pub(crate) enum ExplicitLogicError<I, T> {
    Start(OperationError<I, T>),
    Transport {
        primary: T,
        cleanup: Cleanup<I, T>,
    },
    Logic {
        primary: logic::Error<I>,
        cleanup: Cleanup<I, T>,
    },
    Pads {
        stage: u8,
        expected: u8,
        actual: u8,
        cleanup: Cleanup<I, T>,
    },
    Shutdown(Cleanup<I, T>),
}

#[cfg(any(test, feature = "diagnostics"))]
#[derive(Debug)]
pub(crate) enum ExplicitPgoodFixtureError<I, T> {
    Start(OperationError<I, T>),
    Fixture(super::super::fixture::FixtureError<I>),
    Logic(ExplicitLogicError<I, T>),
    Transport { primary: T, cleanup: Cleanup<I, T> },
    Unavailable,
    Busy,
    NoAbort(Cleanup<I, T>),
}

pub(crate) trait ExplicitOpticalScan: ScanControl {
    /// Apply the explicit 16-bit local profile while all pads are detached.
    fn optical_configure(&mut self) -> Result<(), Self::Error>;
    /// Route all twelve explicit word lanes at idle levels while OE/bias are off.
    fn optical_route_idle(&mut self) -> Result<(), Self::Error>;
    /// Claim the session DMA storage and establish the idle word.
    fn optical_begin_session(&mut self) -> Result<(), Self::Error>;
    /// Prepare a frame's data/descriptors and switch CKV to checked GPIO low.
    fn optical_begin_frame(&mut self) -> Result<(), Self::Error>;
    fn optical_prepare_frame(
        &mut self,
        frame: Frame<'_>,
        step: FrameStep,
    ) -> Result<(), Self::Error>;
    /// Execute a vertical-start direct or settle step. Ckv is only accepted
    /// while the CKV pin is in its checked GPIO mode.
    fn optical_direct_step(&mut self, step: Step) -> Result<(), Self::Error>;
    /// Hand CKV from checked GPIO high to I2S DATA18 already holding high.
    fn optical_end_vertical(&mut self) -> Result<(), Self::Error>;
    /// Run the prepared uniform chain or paced image block schedule. Calls
    /// `supervision` at bounded transport checkpoints; `true` means an
    /// unexpected supervision event was recorded and new work must stop.
    fn optical_run_rows(
        &mut self,
        frame: Frame<'_>,
        step: FrameStep,
        frame_index: usize,
        cycle: &mut CycleReport,
        supervision: &mut dyn FnMut() -> bool,
    ) -> Result<(), Self::Error>;
    /// Sample the routed CL/SPH/LE/CKV/D0/D1 pad levels without driving a
    /// new value. Bit order: 0=CL,1=SPH,2=LE,3=CKV,4=D0,5=D1.
    #[cfg(any(test, feature = "diagnostics"))]
    fn optical_sample_pads(&mut self) -> Result<u8, Self::Error>;
    /// End the active explicit session after verified shutdown and confirmed
    /// stop/detach, restoring the transport to the Idle preparation state for
    /// reuse of the persistent session storage on another refresh.
    fn optical_end_session(&mut self) -> Result<(), Self::Error>;
}

impl<I: I2c, T: ExplicitOpticalScan, L: IrqLine> Controller<I, T, L> {
    fn verify_output_current(&mut self) -> Result<(), bias::Error<I::Error>> {
        let result = {
            let Self {
                bus, supervision, ..
            } = self;
            match supervision.inner_mut() {
                Some(supervisor) => bias::verify_output_armed(bus, supervisor),
                None => bias::verify_output(bus),
            }
        };
        if result.is_ok() {
            self.bus.mark_verified();
            self.spv_plan = super::super::expander::SpvPlan::from_verified(&self.bus);
        } else {
            self.spv_plan = None;
        }
        result
    }

    fn set_scan_spv_current(&mut self, high: bool) -> Result<(), bias::Error<I::Error>> {
        if self.spv_plan.is_none() {
            return Err(bias::Error::ControlMismatch);
        }
        if self.supervision.simple_scan() {
            let value = match self.spv_plan.as_ref() {
                Some(plan) => plan.value(high),
                None => return Err(bias::Error::ControlMismatch),
            };
            let pre_event = self
                .supervision
                .inner_mut()
                .and_then(|supervisor| supervisor.line_check(MonitorPhase::SpvPre));
            if let Some(evidence) = pre_event {
                self.spv_plan = None;
                self.bus.mark_uncertain();
                return Err(bias::Error::Supervision(SupervisionError::Monitor(
                    MonitorFault::UnexpectedEvent(evidence),
                )));
            }
            let write_result = self.bus.write(crate::power::EXPANDER_ADDRESS, &[2, value]);
            let post_event = self
                .supervision
                .inner_mut()
                .and_then(|supervisor| supervisor.line_check(MonitorPhase::SpvPost));
            if let Err(error) = write_result {
                self.spv_plan = None;
                self.bus.mark_uncertain();
                return Err(bias::Error::Bus(error));
            }
            if let Some(evidence) = post_event {
                self.spv_plan = None;
                self.bus.mark_uncertain();
                return Err(bias::Error::Supervision(SupervisionError::Monitor(
                    MonitorFault::UnexpectedEvent(evidence),
                )));
            }
            return Ok(());
        }
        let result = {
            let Self {
                bus, supervision, ..
            } = self;
            match supervision.inner_mut() {
                Some(supervisor) => bias::set_scan_spv_armed(bus, supervisor, high),
                None => bias::set_scan_spv(bus, high),
            }
        };
        if result.is_err() {
            self.spv_plan = None;
            self.bus.mark_uncertain();
        }
        result
    }

    fn arm_supervision(&mut self) -> Option<Result<(), SupervisionError<I::Error>>> {
        let Self {
            bus, supervision, ..
        } = self;
        supervision
            .inner_mut()
            .map(|supervisor| supervisor.arm(bus).map(|_| ()))
    }

    fn explicit_start<D: DelayNs>(
        &mut self,
        delay: &mut D,
        now_ms: &mut impl FnMut() -> u64,
        now_us: &mut impl FnMut() -> u64,
    ) -> Result<(), OperationError<I::Error, T::Error>> {
        if self.state != State::Idle {
            return Err(OperationError::InvalidState(self.state));
        }
        self.state = State::Faulted;
        let power_up_tx_start = self.bus.transactions();
        logic::enable_for_refresh(&mut self.bus, delay, &mut *now_ms)
            .map_err(OperationError::Logic)?;
        if let Err(primary) = logic::verify_refresh_logic(&mut self.bus) {
            let cleanup = self.cleanup(delay, &mut *now_ms, &mut *now_us);
            return Err(OperationError::Bias {
                primary: bias::Error::Logic(primary),
                cleanup,
            });
        }
        if let Err(primary) = self.scan.optical_configure() {
            let cleanup = self.cleanup(delay, &mut *now_ms, &mut *now_us);
            return Err(OperationError::Transport { primary, cleanup });
        }
        if let Err(primary) = self.scan.optical_route_idle() {
            let cleanup = self.cleanup(delay, &mut *now_ms, &mut *now_us);
            return Err(OperationError::Transport { primary, cleanup });
        }
        if let Err(primary) = logic::verify_refresh_logic(&mut self.bus) {
            let cleanup = self.cleanup(delay, &mut *now_ms, &mut *now_us);
            return Err(OperationError::Bias {
                primary: bias::Error::Logic(primary),
                cleanup,
            });
        }
        if let Err(primary) = self.scan.optical_begin_session() {
            let cleanup = self.cleanup(delay, &mut *now_ms, &mut *now_us);
            return Err(OperationError::Transport { primary, cleanup });
        }
        if let Err(primary) = bias::ramp(&mut self.bus, delay, &mut *now_ms) {
            let cleanup = self.cleanup(delay, &mut *now_ms, &mut *now_us);
            return Err(OperationError::Bias { primary, cleanup });
        }
        let arm_tx_start = self.bus.transactions();
        let arm_start = now_us();
        let arm_result = self.arm_supervision();
        let arm_us = now_us().saturating_sub(arm_start);
        self.transactions.arm = self.bus.transactions().saturating_sub(arm_tx_start);
        self.transactions.arm_us = arm_us;
        if let Some(Err(primary)) = arm_result {
            let cleanup = self.cleanup(delay, &mut *now_ms, &mut *now_us);
            return Err(OperationError::Supervision { primary, cleanup });
        }
        let output_result = {
            let Self {
                bus, supervision, ..
            } = self;
            match supervision.inner_mut() {
                Some(supervisor) => bias::enable_output_armed(bus, supervisor),
                None => bias::enable_output(bus),
            }
        };
        if let Err(primary) = output_result {
            let cleanup = self.cleanup(delay, &mut *now_ms, &mut *now_us);
            return Err(OperationError::Bias { primary, cleanup });
        }
        self.transactions.power_up = self.bus.transactions().saturating_sub(power_up_tx_start);
        self.bus.mark_verified();
        self.spv_plan = super::super::expander::SpvPlan::from_verified(&self.bus);
        self.state = State::On;
        Ok(())
    }

    /// One blocking powered refresh under a single verified power cycle.
    /// The normal IRQ-selected path verifies startup/OE and the fresh SPV
    /// plan, runs 58 frames with cached one-write SPV transitions and bounded
    /// IRQ checkpoints without intermediate frame audits, then performs one
    /// full final audit before shutdown. The retained polled path verifies
    /// fresh before frame 0 and after every frame; that single check also
    /// covers the next pre-scan state because no expander/PMIC write
    /// intervenes. Failures retain the primary error and complete cleanup,
    /// never retrying or rearming. A successful verified shutdown ends the
    /// active session and returns the controller to Idle for another explicit
    /// refresh reusing the persistent DMA storage; any fault remains Faulted
    /// and requires reset.
    pub(crate) fn refresh_explicit_observed<D: DelayNs>(
        &mut self,
        frame: Frame<'_>,
        delay: &mut D,
        mut now_ms: impl FnMut() -> u64,
        mut now_us: impl FnMut() -> u64,
        mut observe: impl FnMut(ProfileEvent),
    ) -> Result<CycleReport, RefreshError<I::Error, T::Error>> {
        observe(ProfileEvent::Begin);
        self.transactions = super::refresh::TransactionProfile::default();
        let refresh_tx_start = self.bus.transactions();
        self.explicit_start(delay, &mut now_ms, &mut now_us)
            .map_err(RefreshError::Start)?;
        let started = now_ms();
        let session_us = now_us();
        observe(ProfileEvent::ScanBegin);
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
        let simple_scan = self.supervision.simple_scan();
        for index in 0..FULL_FRAMES {
            if let Err(reason) = check(started, now_ms()) {
                return Err(RefreshError::Deadline {
                    completed: index,
                    reason,
                    cleanup: self.cleanup(delay, &mut now_ms, &mut now_us),
                });
            }
            let step = full_step(index).expect("fixed refresh plan");
            let image = matches!(step, FrameStep::Image(_));
            observe(ProfileEvent::FrameBegin(!image));
            let frame_us_start = now_us();
            self.state = State::Faulted;
            let frame_tx_start = self.bus.transactions();
            if index == 0 && !simple_scan {
                if let Err(primary) = self.verify_output_current() {
                    let cleanup = self.cleanup(delay, &mut now_ms, &mut now_us);
                    return Err(RefreshError::Frame {
                        index,
                        step,
                        primary: OperationError::Bias { primary, cleanup },
                    });
                }
                rail_before_tx = rail_before_tx
                    .saturating_add(self.bus.transactions().saturating_sub(frame_tx_start));
                observe(ProfileEvent::RailBeforeDone);
            }
            let setup_tx_start = self.bus.transactions();
            if let Err(primary) = self.scan.optical_begin_frame() {
                let cleanup = self.cleanup(delay, &mut now_ms, &mut now_us);
                return Err(RefreshError::Frame {
                    index,
                    step,
                    primary: OperationError::Transport { primary, cleanup },
                });
            }
            if let Err(primary) = self.scan.optical_prepare_frame(frame, step) {
                let cleanup = self.cleanup(delay, &mut now_ms, &mut now_us);
                return Err(RefreshError::Frame {
                    index,
                    step,
                    primary: OperationError::Transport { primary, cleanup },
                });
            }
            for &vertical in timing::FRAME_START {
                if let Step::Spv(high) = vertical {
                    observe(ProfileEvent::SpvStart);
                    let spv_tx_start = self.bus.transactions();
                    let result = self.set_scan_spv_current(high);
                    spv_tx =
                        spv_tx.saturating_add(self.bus.transactions().saturating_sub(spv_tx_start));
                    observe(ProfileEvent::SpvEnd);
                    if let Err(primary) = result {
                        let cleanup = self.cleanup(delay, &mut now_ms, &mut now_us);
                        return Err(RefreshError::Frame {
                            index,
                            step,
                            primary: OperationError::Bias { primary, cleanup },
                        });
                    }
                } else if let Err(primary) = self.scan.optical_direct_step(vertical) {
                    let cleanup = self.cleanup(delay, &mut now_ms, &mut now_us);
                    return Err(RefreshError::Frame {
                        index,
                        step,
                        primary: OperationError::Transport { primary, cleanup },
                    });
                }
            }
            if let Err(primary) = self.scan.optical_end_vertical() {
                let cleanup = self.cleanup(delay, &mut now_ms, &mut now_us);
                return Err(RefreshError::Frame {
                    index,
                    step,
                    primary: OperationError::Transport { primary, cleanup },
                });
            }
            observe(ProfileEvent::RowsStart);
            setup_tx =
                setup_tx.saturating_add(self.bus.transactions().saturating_sub(setup_tx_start));
            let rows_tx_start = self.bus.transactions();
            let rows_result = {
                let Self {
                    scan, supervision, ..
                } = self;
                let mut checkpoint = || {
                    supervision
                        .inner_mut()
                        .is_some_and(|s| s.line_check(MonitorPhase::Transport).is_some())
                };
                scan.optical_run_rows(frame, step, index, &mut cycle, &mut checkpoint)
            };
            if let Err(primary) = rows_result {
                let cleanup = self.cleanup(delay, &mut now_ms, &mut now_us);
                return Err(RefreshError::Frame {
                    index,
                    step,
                    primary: OperationError::Transport { primary, cleanup },
                });
            }
            observe(ProfileEvent::RowsEnd);
            rows_tx = rows_tx.saturating_add(self.bus.transactions().saturating_sub(rows_tx_start));
            let settle_tx_start = self.bus.transactions();
            for &settle in timing::FRAME_SETTLE {
                if let Err(primary) = self.scan.optical_direct_step(settle) {
                    let cleanup = self.cleanup(delay, &mut now_ms, &mut now_us);
                    return Err(RefreshError::Frame {
                        index,
                        step,
                        primary: OperationError::Transport { primary, cleanup },
                    });
                }
            }
            observe(ProfileEvent::BodyDone);
            settle_tx =
                settle_tx.saturating_add(self.bus.transactions().saturating_sub(settle_tx_start));
            let rail_after_tx_start = self.bus.transactions();
            if !simple_scan && let Err(primary) = self.verify_output_current() {
                let cleanup = self.cleanup(delay, &mut now_ms, &mut now_us);
                return Err(RefreshError::Frame {
                    index,
                    step,
                    primary: OperationError::Bias { primary, cleanup },
                });
            }
            self.state = State::On;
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
                rail_after_tx = rail_after_tx
                    .saturating_add(self.bus.transactions().saturating_sub(rail_after_tx_start));
            }
        }
        if let Err(reason) = check(started, now_ms()) {
            return Err(RefreshError::Deadline {
                completed: FULL_FRAMES,
                reason,
                cleanup: self.cleanup(delay, &mut now_ms, &mut now_us),
            });
        }
        self.transactions.rail_before = rail_before_tx;
        self.transactions.setup = setup_tx;
        self.transactions.spv = spv_tx;
        self.transactions.rows = rows_tx;
        self.transactions.settle = settle_tx;
        self.transactions.rail_after = rail_after_tx;
        cycle.elapsed_us = now_us().saturating_sub(session_us);
        observe(ProfileEvent::ScanEnd);
        self.finish_explicit(delay, &mut now_ms, &mut now_us)
            .map_err(RefreshError::Finish)?;
        self.transactions.total = self.bus.transactions().saturating_sub(refresh_tx_start);
        observe(ProfileEvent::Finished);
        Ok(cycle)
    }

    #[inline(never)]
    fn finish_explicit<D: DelayNs>(
        &mut self,
        delay: &mut D,
        mut now_ms: impl FnMut() -> u64,
        mut now_us: impl FnMut() -> u64,
    ) -> Result<(), OperationError<I::Error, T::Error>> {
        if self.state != State::On {
            return Err(OperationError::InvalidState(self.state));
        }
        if self.supervision.simple_scan() {
            let final_audit_tx_start = self.bus.transactions();
            if let Err(primary) = self.verify_output_current() {
                let cleanup = self.cleanup(delay, &mut now_ms, &mut now_us);
                return Err(OperationError::Bias { primary, cleanup });
            }
            self.transactions.rail_after =
                self.bus.transactions().saturating_sub(final_audit_tx_start);
        }
        // The final frame's post-frame check is the last full live audit
        // (no expander/PMIC write follows it). Sample the IRQ line and sticky
        // flag again immediately before suppression and shutdown.
        let final_event = self
            .supervision
            .inner_mut()
            .and_then(|supervisor| supervisor.line_check(MonitorPhase::FinalCheck));
        if let Some(evidence) = final_event {
            let cleanup = self.cleanup(delay, &mut now_ms, &mut now_us);
            return Err(OperationError::Supervision {
                primary: SupervisionError::Monitor(MonitorFault::UnexpectedEvent(evidence)),
                cleanup,
            });
        }
        let shutdown_tx_start = self.bus.transactions();
        let cleanup = self.cleanup(delay, &mut now_ms, &mut now_us);
        self.transactions.shutdown = self.bus.transactions().saturating_sub(shutdown_tx_start);
        self.transactions.disarm = cleanup.disarm_tx;
        self.transactions.disarm_us = cleanup.disarm_us;
        if !cleanup.verified() {
            return Err(OperationError::Shutdown(cleanup));
        }
        if !cleanup.monitor.events_clean() {
            let evidence = cleanup.monitor.first_event.unwrap_or_default();
            return Err(OperationError::Supervision {
                primary: SupervisionError::Monitor(MonitorFault::UnexpectedEvent(evidence)),
                cleanup,
            });
        }
        if let Err(primary) = self.scan.optical_end_session() {
            return Err(OperationError::Transport { primary, cleanup });
        }
        self.state = State::Idle;
        Ok(())
    }
    /// Routed logic-only self-check for the powered explicit engine. Enables
    /// only the 3.3 V logic supply and clock gate, never bias, OE, GMODE or
    /// SPV; every attempt ends Faulted with checked cleanup. The image frame
    /// is prepared from `frame` using the same LUT4 paced path, and CKV is
    /// toggled only while its checked GPIO mode is active (SPV skipped).
    #[cfg(any(test, feature = "diagnostics"))]
    fn logic_only_start<D: DelayNs>(
        &mut self,
        delay: &mut D,
        now_ms: &mut impl FnMut() -> u64,
    ) -> Result<(), ExplicitLogicError<I::Error, T::Error>> {
        if self.state != State::Idle {
            return Err(ExplicitLogicError::Start(OperationError::InvalidState(
                self.state,
            )));
        }
        self.state = State::Faulted;
        logic::enable_for_refresh(&mut self.bus, delay, &mut *now_ms)
            .map_err(OperationError::Logic)
            .map_err(ExplicitLogicError::Start)?;
        if let Err(primary) = logic::verify_refresh_logic(&mut self.bus) {
            let cleanup = self.cleanup(delay, &mut *now_ms, &mut || 0);
            return Err(ExplicitLogicError::Logic { primary, cleanup });
        }
        if let Err(primary) = self.scan.optical_configure() {
            let cleanup = self.cleanup(delay, &mut *now_ms, &mut || 0);
            return Err(ExplicitLogicError::Transport { primary, cleanup });
        }
        if let Err(primary) = self.scan.optical_route_idle() {
            let cleanup = self.cleanup(delay, &mut *now_ms, &mut || 0);
            return Err(ExplicitLogicError::Transport { primary, cleanup });
        }
        if let Err(primary) = logic::verify_refresh_logic(&mut self.bus) {
            let cleanup = self.cleanup(delay, &mut *now_ms, &mut || 0);
            return Err(ExplicitLogicError::Logic { primary, cleanup });
        }
        if let Err(primary) = self.scan.optical_begin_session() {
            let cleanup = self.cleanup(delay, &mut *now_ms, &mut || 0);
            return Err(ExplicitLogicError::Transport { primary, cleanup });
        }
        if let Err(primary) = logic::verify_refresh_logic(&mut self.bus) {
            let cleanup = self.cleanup(delay, &mut *now_ms, &mut || 0);
            return Err(ExplicitLogicError::Logic { primary, cleanup });
        }
        Ok(())
    }

    #[cfg(any(test, feature = "diagnostics"))]
    pub(crate) fn explicit_logic_check<D: DelayNs>(
        &mut self,
        frame: Frame<'_>,
        delay: &mut D,
        mut now_ms: impl FnMut() -> u64,
    ) -> Result<ExplicitLogicReport, ExplicitLogicError<I::Error, T::Error>> {
        let mut now_us = || 0u64;
        self.logic_only_start(delay, &mut now_ms)?;
        macro_rules! sample_checked {
            ($stage:expr, $expected:expr) => {{
                let actual = match self.scan.optical_sample_pads() {
                    Ok(actual) => actual,
                    Err(primary) => {
                        let cleanup = self.cleanup(delay, &mut now_ms, &mut now_us);
                        return Err(ExplicitLogicError::Transport { primary, cleanup });
                    }
                };
                if actual != $expected {
                    let cleanup = self.cleanup(delay, &mut now_ms, &mut now_us);
                    return Err(ExplicitLogicError::Pads {
                        stage: $stage,
                        expected: $expected,
                        actual,
                        cleanup,
                    });
                }
                actual
            }};
        }
        macro_rules! scan_step {
            ($call:expr) => {{
                if let Err(primary) = $call {
                    let cleanup = self.cleanup(delay, &mut now_ms, &mut now_us);
                    return Err(ExplicitLogicError::Transport { primary, cleanup });
                }
            }};
        }
        let idle_pads = sample_checked!(0, 0x02);
        scan_step!(self.scan.optical_begin_frame());
        let begin_pads = sample_checked!(1, 0x02);
        scan_step!(self.scan.optical_prepare_frame(frame, FrameStep::Image(0)));
        for &step in timing::FRAME_START {
            if !matches!(step, Step::Spv(_)) {
                scan_step!(self.scan.optical_direct_step(step));
            }
        }
        let vertical_pads = sample_checked!(2, 0x0a);
        scan_step!(self.scan.optical_end_vertical());
        let handover_pads = sample_checked!(3, 0x0a);
        let mut cycle = CycleReport {
            min_margin_us: u64::MAX,
            ..Default::default()
        };
        scan_step!(self.scan.optical_run_rows(
            frame,
            FrameStep::Image(0),
            0,
            &mut cycle,
            &mut || false
        ));
        for &step in timing::FRAME_SETTLE {
            scan_step!(self.scan.optical_direct_step(step));
        }
        let rows_pads = sample_checked!(4, 0x02);
        if let Err(primary) = logic::verify_refresh_logic(&mut self.bus) {
            let cleanup = self.cleanup(delay, &mut now_ms, &mut now_us);
            return Err(ExplicitLogicError::Logic { primary, cleanup });
        }
        scan_step!(self.scan.optical_begin_frame());
        let second_begin_pads = sample_checked!(5, 0x02);
        if let Err(primary) = logic::verify_refresh_logic(&mut self.bus) {
            let cleanup = self.cleanup(delay, &mut now_ms, &mut now_us);
            return Err(ExplicitLogicError::Logic { primary, cleanup });
        }
        let cleanup = self.cleanup(delay, &mut now_ms, &mut now_us);
        if !cleanup.verified() {
            return Err(ExplicitLogicError::Shutdown(cleanup));
        }
        Ok(ExplicitLogicReport {
            idle_pads,
            begin_pads,
            vertical_pads,
            handover_pads,
            rows_pads,
            second_begin_pads,
            blocks: cycle.blocks,
            max_refill_us: cycle.max_refill_us,
            min_margin_us: cycle.min_margin_us,
            max_late_us: cycle.max_late_us,
            max_handoff_us: cycle.max_handoff_us,
        })
    }

    /// Diagnostics-only safe panel-off P1.7 fixture plus logic-only transport
    /// abort path. No panel bias, VCOM, OE, GMODE or SPV is enabled. The
    /// fixture phase drives the real GPIO34 line/ISR with electrically safe
    /// expansion-input pull transitions and restores expander state; the
    /// logic-only phase then exercises the production transport callback and
    /// cleanup using the retained sticky event. Terminal Faulted.
    #[cfg(any(test, feature = "diagnostics"))]
    pub(crate) fn explicit_pgood_fixture<D: DelayNs>(
        &mut self,
        frame: Frame<'_>,
        delay: &mut D,
        mut now_ms: impl FnMut() -> u64,
        mut now_us: impl FnMut() -> u64,
    ) -> Result<
        super::super::fixture::PgoodFixtureReport,
        ExplicitPgoodFixtureError<I::Error, T::Error>,
    > {
        if self.state != State::Idle {
            return Err(ExplicitPgoodFixtureError::Start(
                OperationError::InvalidState(self.state),
            ));
        }
        if self.supervision.inner_mut().is_none() {
            return Err(ExplicitPgoodFixtureError::Unavailable);
        }
        if self
            .supervision
            .inner_mut()
            .is_some_and(|supervisor| supervisor.is_armed())
        {
            return Err(ExplicitPgoodFixtureError::Busy);
        }
        let fixture_result = {
            let Self {
                bus, supervision, ..
            } = self;
            let supervisor = supervision.inner_mut().expect("checked selected");
            let line = supervisor.fixture_line();
            super::super::fixture::run_fixture(bus, delay, line, &mut now_us)
        };
        let mut report = match fixture_result {
            Ok(report) => report,
            Err(error) => {
                self.state = State::Faulted;
                return Err(ExplicitPgoodFixtureError::Fixture(error));
            }
        };
        if let Err(error) = self.logic_only_start(delay, &mut now_ms) {
            return Err(ExplicitPgoodFixtureError::Logic(error));
        }
        macro_rules! step {
            ($call:expr) => {
                if let Err(primary) = $call {
                    let cleanup = self.cleanup(delay, &mut now_ms, &mut now_us);
                    return Err(ExplicitPgoodFixtureError::Transport { primary, cleanup });
                }
            };
        }
        step!(self.scan.optical_begin_frame());
        step!(self.scan.optical_prepare_frame(frame, FrameStep::Image(0)));
        for &step in timing::FRAME_START {
            if !matches!(step, Step::Spv(_)) {
                step!(self.scan.optical_direct_step(step));
            }
        }
        step!(self.scan.optical_end_vertical());
        {
            let Self { supervision, .. } = self;
            if let Some(supervisor) = supervision.inner_mut() {
                supervisor.fixture_arm_event_tracking();
            }
        }
        let mut cycle = CycleReport {
            min_margin_us: u64::MAX,
            ..Default::default()
        };
        let rows_result = {
            let Self {
                scan, supervision, ..
            } = self;
            let mut checkpoint = || {
                supervision
                    .inner_mut()
                    .is_some_and(|s| s.line_check(MonitorPhase::Transport).is_some())
            };
            scan.optical_run_rows(frame, FrameStep::Image(0), 0, &mut cycle, &mut checkpoint)
        };
        let cleanup = self.cleanup(delay, &mut now_ms, &mut now_us);
        let cleanup_ok = cleanup.verified();
        let event_phase = cleanup.monitor.first_event.map(|event| event.phase);
        match rows_result {
            Err(_) if cleanup_ok && event_phase == Some(MonitorPhase::Transport) => {
                report.transport_aborted = true;
                report.transport_event_observed = true;
                report.cleanup_verified = cleanup_ok;
                Ok(report)
            }
            Err(primary) => Err(ExplicitPgoodFixtureError::Transport { primary, cleanup }),
            Ok(()) => Err(ExplicitPgoodFixtureError::NoAbort(cleanup)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::power::lifecycle::tests::{Bus, Delay, Event, FixtureLine, FixtureShared};
    use crate::power::supervision::{IrqLine, LineObservation, SelectedSupervision};
    use core::cell::Cell;
    use embedded_hal::i2c::ErrorKind;

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    enum Fail {
        Configure,
        Route,
        BeginSession,
        BeginFrame,
        Prepare,
        Direct,
        EndVertical,
        Rows,
        EndSession,
    }

    struct MockOptical<'a> {
        event: &'a Cell<Option<Event>>,
        fail: Option<Fail>,
        configure_calls: usize,
        route_calls: usize,
        session_calls: usize,
        begin_frame_calls: usize,
        prepare_calls: usize,
        direct_calls: usize,
        end_vertical_calls: usize,
        rows_calls: usize,
        sample_calls: usize,
        quiesce_calls: usize,
        end_session_calls: usize,
        lose_pg_after_frame: Option<(usize, &'a Cell<bool>)>,
        irq_event: Option<(usize, &'a Cell<bool>)>,
        transport_abort_on_irq: bool,
        signal_on_rows_supervision: Option<&'a Cell<bool>>,
        signal_on_begin_frame: Option<(usize, &'a Cell<bool>)>,
    }

    impl<'a> MockOptical<'a> {
        fn new(event: &'a Cell<Option<Event>>) -> Self {
            Self {
                event,
                fail: None,
                configure_calls: 0,
                route_calls: 0,
                session_calls: 0,
                begin_frame_calls: 0,
                prepare_calls: 0,
                direct_calls: 0,
                end_vertical_calls: 0,
                rows_calls: 0,
                sample_calls: 0,
                quiesce_calls: 0,
                end_session_calls: 0,
                lose_pg_after_frame: None,
                irq_event: None,
                transport_abort_on_irq: false,
                signal_on_rows_supervision: None,
                signal_on_begin_frame: None,
            }
        }
    }

    impl ScanControl for MockOptical<'_> {
        type Error = ErrorKind;

        fn quiesce(&mut self) -> Result<(), Self::Error> {
            self.quiesce_calls += 1;
            self.event.set(Some(Event::Stop));
            Ok(())
        }
    }

    impl ExplicitOpticalScan for MockOptical<'_> {
        fn optical_configure(&mut self) -> Result<(), Self::Error> {
            assert_eq!(self.configure_calls, self.route_calls);
            assert_eq!(self.session_calls, self.route_calls);
            self.configure_calls += 1;
            if self.fail == Some(Fail::Configure) {
                Err(ErrorKind::Other)
            } else {
                Ok(())
            }
        }

        fn optical_route_idle(&mut self) -> Result<(), Self::Error> {
            assert_eq!(self.configure_calls, self.route_calls + 1);
            assert_eq!(self.session_calls, self.route_calls);
            self.route_calls += 1;
            self.event.set(Some(Event::Idle));
            if self.fail == Some(Fail::Route) {
                Err(ErrorKind::Other)
            } else {
                Ok(())
            }
        }

        fn optical_begin_session(&mut self) -> Result<(), Self::Error> {
            assert_eq!(self.route_calls, self.configure_calls);
            assert_eq!(self.session_calls + 1, self.route_calls);
            self.session_calls += 1;
            if self.fail == Some(Fail::BeginSession) {
                Err(ErrorKind::Other)
            } else {
                Ok(())
            }
        }

        fn optical_begin_frame(&mut self) -> Result<(), Self::Error> {
            self.begin_frame_calls += 1;
            if let Some((index, flag)) = self.signal_on_begin_frame
                && self.begin_frame_calls == index
            {
                flag.set(true);
            }
            if self.fail == Some(Fail::BeginFrame) {
                Err(ErrorKind::Other)
            } else {
                Ok(())
            }
        }

        fn optical_prepare_frame(&mut self, _: Frame<'_>, _: FrameStep) -> Result<(), Self::Error> {
            self.prepare_calls += 1;
            if self.fail == Some(Fail::Prepare) {
                Err(ErrorKind::Other)
            } else {
                Ok(())
            }
        }

        fn optical_direct_step(&mut self, step: Step) -> Result<(), Self::Error> {
            assert!(!matches!(step, Step::Spv(_) | Step::Sph(_) | Step::Le(_)));
            self.direct_calls += 1;
            if self.fail == Some(Fail::Direct) {
                Err(ErrorKind::Other)
            } else {
                Ok(())
            }
        }

        fn optical_end_vertical(&mut self) -> Result<(), Self::Error> {
            self.end_vertical_calls += 1;
            if self.fail == Some(Fail::EndVertical) {
                Err(ErrorKind::Other)
            } else {
                Ok(())
            }
        }

        fn optical_run_rows(
            &mut self,
            _: Frame<'_>,
            step: FrameStep,
            frame_index: usize,
            cycle: &mut CycleReport,
            supervision: &mut dyn FnMut() -> bool,
        ) -> Result<(), Self::Error> {
            if supervision() {
                if let Some(flag) = self.signal_on_rows_supervision {
                    flag.set(true);
                }
                return Err(ErrorKind::Other);
            }
            self.rows_calls += 1;
            if let Some((index, flag)) = self.lose_pg_after_frame
                && index == frame_index
            {
                flag.set(true);
            }
            if let Some((index, flag)) = self.irq_event
                && index == frame_index
            {
                flag.set(true);
            }
            if self.transport_abort_on_irq && supervision() {
                return Err(ErrorKind::Other);
            }
            if self.fail == Some(Fail::Rows) {
                return Err(ErrorKind::Other);
            }
            cycle.blocks += match step {
                FrameStep::Uniform(_) => 1,
                FrameStep::Image(_) => crate::HEIGHT / crate::explicit_frame::cadence::BLOCK_ROWS,
            };
            Ok(())
        }

        fn optical_sample_pads(&mut self) -> Result<u8, Self::Error> {
            self.sample_calls += 1;
            Ok(match self.sample_calls {
                1 | 2 | 5 | 6 => 0x02,
                3 | 4 => 0x0a,
                _ => 0xff,
            })
        }

        fn optical_end_session(&mut self) -> Result<(), Self::Error> {
            self.end_session_calls += 1;
            if self.fail == Some(Fail::EndSession) {
                Err(ErrorKind::Other)
            } else {
                Ok(())
            }
        }
    }

    fn controller<'a>(event: &'a Cell<Option<Event>>) -> Controller<Bus<'a>, MockOptical<'a>> {
        Controller::new(Bus::new(event), MockOptical::new(event))
    }

    fn frame_buffer() -> [u8; crate::FRAME_BYTES] {
        [0x55; crate::FRAME_BYTES]
    }

    #[test]
    fn explicit_refresh_runs_all_frames_profile_and_verified_shutdown() {
        let event = Cell::new(None);
        let time = Cell::new(0u64);
        let mut c = controller(&event);
        let mut delay = Delay(&time);
        c.initialize(&mut delay, || time.get()).unwrap();
        let bytes = frame_buffer();
        let frame = Frame::from_bytes(&bytes).unwrap();
        let mut profile = super::super::refresh::ProfileCollector::new();
        let us = Cell::new(0u64);
        let cycle = c
            .refresh_explicit_observed(
                frame,
                &mut delay,
                || time.get(),
                || {
                    us.set(us.get() + 10);
                    us.get()
                },
                |event| profile.record(event, us.get()),
            )
            .unwrap();
        assert_eq!(cycle.frames, FULL_FRAMES);
        assert_eq!(
            cycle.blocks,
            crate::refresh_plan::CLEAN_FRAMES
                + 1
                + (crate::waveform::PHASES)
                    * (crate::HEIGHT / crate::explicit_frame::cadence::BLOCK_ROWS)
        );
        assert!(cycle.min_margin_us == u64::MAX);
        assert_eq!(c.scan.configure_calls, 1);
        assert_eq!(c.scan.route_calls, 1);
        assert_eq!(c.scan.session_calls, 1);
        assert_eq!(c.scan.begin_frame_calls, FULL_FRAMES);
        assert_eq!(c.scan.prepare_calls, FULL_FRAMES);
        assert_eq!(c.scan.end_vertical_calls, FULL_FRAMES);
        assert_eq!(c.scan.rows_calls, FULL_FRAMES);
        assert_eq!(c.scan.quiesce_calls, 1);
        assert_eq!(c.scan.end_session_calls, 1);
        assert_eq!(c.state(), State::Idle);
        assert_eq!(c.bus.out, 0xc0);
        assert_eq!(c.bus.gate, 0xfe);
        let profile = profile.finish();
        assert_eq!(profile.uniform.frames, 49);
        assert_eq!(profile.image.frames, 9);
        assert!(profile.valid);

        let cycle = c
            .refresh_explicit_observed(frame, &mut delay, || time.get(), || 0, |_| {})
            .unwrap();
        assert_eq!(cycle.frames, FULL_FRAMES);
        assert_eq!(c.scan.configure_calls, 2);
        assert_eq!(c.scan.route_calls, 2);
        assert_eq!(c.scan.session_calls, 2);
        assert_eq!(c.scan.begin_frame_calls, 2 * FULL_FRAMES);
        assert_eq!(c.scan.prepare_calls, 2 * FULL_FRAMES);
        assert_eq!(c.scan.end_vertical_calls, 2 * FULL_FRAMES);
        assert_eq!(c.scan.rows_calls, 2 * FULL_FRAMES);
        assert_eq!(c.scan.quiesce_calls, 2);
        assert_eq!(c.scan.end_session_calls, 2);
        assert_eq!(c.state(), State::Idle);
        assert_eq!(c.bus.out, 0xc0);
        assert_eq!(c.bus.gate, 0xfe);
    }

    #[test]
    fn explicit_refresh_verifies_rails_after_later_frame_body() {
        let event = Cell::new(None);
        let lost = Cell::new(false);
        let time = Cell::new(0u64);
        let mut c = controller(&event);
        let mut delay = Delay(&time);
        c.initialize(&mut delay, || time.get()).unwrap();
        c.bus.force_pg_low_on(&lost);
        c.scan.lose_pg_after_frame = Some((1, &lost));
        let bytes = frame_buffer();
        let frame = Frame::from_bytes(&bytes).unwrap();
        match c.refresh_explicit_observed(frame, &mut delay, || time.get(), || 0, |_| {}) {
            Err(RefreshError::Frame {
                index,
                primary: OperationError::Bias { primary, cleanup },
                ..
            }) => {
                assert_eq!(index, 1);
                assert!(
                    matches!(primary, bias::Error::RailsLost { .. }),
                    "{primary:?}"
                );
                assert!(cleanup.verified());
            }
            _ => panic!("expected post-frame rail failure"),
        }
        assert_eq!(c.state(), State::Faulted);
        assert_eq!(c.scan.quiesce_calls, 1);
        assert_eq!(c.scan.end_session_calls, 0);
    }

    #[test]
    fn explicit_refresh_failure_retains_primary_and_cleanup_without_retry() {
        for fail in [
            Fail::Configure,
            Fail::Route,
            Fail::BeginSession,
            Fail::BeginFrame,
            Fail::Prepare,
            Fail::Direct,
            Fail::EndVertical,
            Fail::Rows,
        ] {
            let event = Cell::new(None);
            let time = Cell::new(0u64);
            let mut c = controller(&event);
            c.scan.fail = Some(fail);
            let mut delay = Delay(&time);
            c.initialize(&mut delay, || time.get()).unwrap();
            let bytes = frame_buffer();
            let frame = Frame::from_bytes(&bytes).unwrap();
            let result =
                c.refresh_explicit_observed(frame, &mut delay, || time.get(), || 0, |_| {});
            match result {
                Err(RefreshError::Frame { primary, .. }) | Err(RefreshError::Start(primary)) => {
                    match primary {
                        OperationError::Transport { cleanup, .. }
                        | OperationError::Bias { cleanup, .. } => assert!(cleanup.verified()),
                        _ => panic!("unexpected primary error"),
                    }
                }
                _ => panic!("expected explicit refresh failure for {fail:?}"),
            }
            assert_eq!(c.state(), State::Faulted);
            assert_eq!(c.scan.quiesce_calls, 1);
            assert_eq!(c.scan.end_session_calls, 0);
            assert!(
                c.refresh_explicit_observed(frame, &mut delay, || time.get(), || 0, |_| {})
                    .is_err()
            );
            assert_eq!(c.scan.quiesce_calls, 1);
            assert_eq!(c.scan.end_session_calls, 0);
        }
    }

    #[test]
    fn explicit_refresh_end_session_failure_faults_and_blocks_retry() {
        let event = Cell::new(None);
        let time = Cell::new(0u64);
        let mut c = controller(&event);
        c.scan.fail = Some(Fail::EndSession);
        let mut delay = Delay(&time);
        c.initialize(&mut delay, || time.get()).unwrap();
        let bytes = frame_buffer();
        let frame = Frame::from_bytes(&bytes).unwrap();
        match c.refresh_explicit_observed(frame, &mut delay, || time.get(), || 0, |_| {}) {
            Err(RefreshError::Finish(OperationError::Transport { primary, cleanup })) => {
                assert_eq!(primary, ErrorKind::Other);
                assert!(cleanup.verified());
            }
            _ => panic!("expected end-session failure"),
        }
        assert_eq!(c.state(), State::Faulted);
        assert_eq!(c.scan.quiesce_calls, 1);
        assert_eq!(c.scan.end_session_calls, 1);
        assert!(
            c.refresh_explicit_observed(frame, &mut delay, || time.get(), || 0, |_| {})
                .is_err()
        );
        assert_eq!(c.scan.quiesce_calls, 1);
        assert_eq!(c.scan.end_session_calls, 1);
    }
    #[test]
    fn explicit_logic_check_stays_logic_only_and_samples_expected_levels() {
        let event = Cell::new(None);
        let time = Cell::new(0u64);
        let mut c = controller(&event);
        c.bus.forbid_bias = true;
        c.bus.forbid_oe = true;
        let mut delay = Delay(&time);
        c.initialize(&mut delay, || time.get()).unwrap();
        let bytes = frame_buffer();
        let frame = Frame::from_bytes(&bytes).unwrap();
        let report = c
            .explicit_logic_check(frame, &mut delay, || time.get())
            .unwrap();
        assert_eq!(report.idle_pads, 0x02);
        assert_eq!(report.begin_pads, 0x02);
        assert_eq!(report.vertical_pads, 0x0a);
        assert_eq!(report.handover_pads, 0x0a);
        assert_eq!(report.rows_pads, 0x02);
        assert_eq!(report.second_begin_pads, 0x02);
        assert_eq!(
            report.blocks,
            crate::HEIGHT / crate::explicit_frame::cadence::BLOCK_ROWS
        );
        assert_eq!(c.scan.begin_frame_calls, 2);
        assert_eq!(c.scan.rows_calls, 1);
        assert_eq!(c.scan.quiesce_calls, 1);
        assert_eq!(c.scan.end_session_calls, 0);
        assert_eq!(c.state(), State::Faulted);
        assert_eq!(c.bus.out, 0xc0);
        assert_eq!(c.bus.gate, 0xfe);
        assert!(
            c.explicit_logic_check(frame, &mut delay, || time.get())
                .is_err()
        );
    }

    #[test]
    fn explicit_logic_check_pad_mismatch_contains_and_retains_evidence() {
        let event = Cell::new(None);
        let time = Cell::new(0u64);
        let mut c = controller(&event);
        c.scan.sample_calls = 4;
        let mut delay = Delay(&time);
        c.initialize(&mut delay, || time.get()).unwrap();
        let bytes = frame_buffer();
        let frame = Frame::from_bytes(&bytes).unwrap();
        match c.explicit_logic_check(frame, &mut delay, || time.get()) {
            Err(ExplicitLogicError::Pads {
                stage,
                expected,
                actual,
                cleanup,
            }) => {
                assert_eq!((stage, expected, actual), (2, 0x0a, 0xff));
                assert!(cleanup.verified());
            }
            _ => panic!("expected pad mismatch"),
        }
        assert_eq!(c.scan.quiesce_calls, 1);
        assert_eq!(c.state(), State::Faulted);
    }

    struct MockLine<'a> {
        event: &'a Cell<bool>,
        armed: &'a Cell<bool>,
        arm_calls: &'a Cell<u32>,
        disarm_calls: &'a Cell<u32>,
    }

    impl IrqLine for MockLine<'_> {
        fn arm(&mut self) {
            self.armed.set(true);
            self.arm_calls.set(self.arm_calls.get() + 1);
        }

        fn observe(&mut self) -> LineObservation {
            let event = self.event.get();
            LineObservation {
                high: !event,
                pending: event,
                sticky: u32::from(event),
                first_edge_cycles: event.then_some(1),
                observed_cycles: event.then_some(2),
            }
        }

        fn disarm(&mut self) {
            self.armed.set(false);
            self.disarm_calls.set(self.disarm_calls.get() + 1);
        }
    }

    #[test]
    fn simple_irq_refresh_uses_cached_spv_writes_and_final_audit_repeatably() {
        use crate::power::supervision::SelectedSupervision;

        let event = Cell::new(None);
        let time = Cell::new(0u64);
        let line_event = Cell::new(false);
        let armed = Cell::new(false);
        let arm_calls = Cell::new(0);
        let disarm_calls = Cell::new(0);
        let line = MockLine {
            event: &line_event,
            armed: &armed,
            arm_calls: &arm_calls,
            disarm_calls: &disarm_calls,
        };
        let mut c = Controller::new_supervised(
            Bus::new(&event),
            MockOptical::new(&event),
            SelectedSupervision::simple_irq(line),
        );
        let mut delay = Delay(&time);
        c.initialize(&mut delay, || time.get()).unwrap();
        let bytes = frame_buffer();
        let frame = Frame::from_bytes(&bytes).unwrap();

        c.refresh_explicit_observed(frame, &mut delay, || time.get(), || 0, |_| {})
            .unwrap();
        assert_eq!(c.state(), State::Idle);
        assert_eq!(arm_calls.get(), 1);
        assert_eq!(disarm_calls.get(), 1);
        assert!(!armed.get());
        let metrics = c.supervision_report();
        assert!(metrics.mode_irq);
        assert!(metrics.simple_scan);
        assert_eq!(metrics.arm_successes, 1);
        assert_eq!(metrics.disarms, 1);
        assert_eq!(metrics.events, 0);
        let transactions = c.transactions_report();
        assert_eq!(transactions.rail_before, 0);
        assert_eq!(transactions.setup, 116);
        assert_eq!(transactions.spv, 116);
        assert_eq!(transactions.rows, 0);
        assert_eq!(transactions.settle, 0);
        assert_eq!(transactions.rail_after, 24);
        assert_eq!(
            transactions.total,
            transactions.power_up
                + transactions.rail_before
                + transactions.setup
                + transactions.rows
                + transactions.settle
                + transactions.rail_after
                + transactions.shutdown
        );
        assert_eq!(c.bus.mask0, 0x80);
        assert_eq!(c.bus.latch0, 0);

        c.refresh_explicit_observed(frame, &mut delay, || time.get(), || 0, |_| {})
            .unwrap();
        assert_eq!(c.state(), State::Idle);
        assert_eq!(arm_calls.get(), 2);
        assert_eq!(disarm_calls.get(), 2);
        assert_eq!(c.transactions_report(), transactions);
        assert_eq!(c.bus.mask0, 0x80);
        assert_eq!(c.bus.latch0, 0);
    }

    #[test]
    fn simple_irq_spv_line_event_aborts_invalidates_plan_and_retains_evidence() {
        use crate::power::supervision::{
            MonitorFault, MonitorPhase, SelectedSupervision, SupervisionError,
        };

        let event = Cell::new(None);
        let time = Cell::new(0u64);
        let line_event = Cell::new(false);
        let armed = Cell::new(false);
        let arm_calls = Cell::new(0);
        let disarm_calls = Cell::new(0);
        let mut scan = MockOptical::new(&event);
        scan.signal_on_begin_frame = Some((2, &line_event));
        let line = MockLine {
            event: &line_event,
            armed: &armed,
            arm_calls: &arm_calls,
            disarm_calls: &disarm_calls,
        };
        let mut c = Controller::new_supervised(
            Bus::new(&event),
            scan,
            SelectedSupervision::simple_irq(line),
        );
        let mut delay = Delay(&time);
        c.initialize(&mut delay, || time.get()).unwrap();
        let bytes = frame_buffer();
        let frame = Frame::from_bytes(&bytes).unwrap();

        match c.refresh_explicit_observed(frame, &mut delay, || time.get(), || 0, |_| {}) {
            Err(RefreshError::Frame {
                index,
                primary: OperationError::Bias { primary, cleanup },
                ..
            }) => {
                assert_eq!(index, 1);
                assert!(matches!(
                    primary,
                    bias::Error::Supervision(SupervisionError::Monitor(
                        MonitorFault::UnexpectedEvent(_)
                    ))
                ));
                assert!(!cleanup.monitor.events_clean());
                let first = cleanup.monitor.first_event.unwrap();
                assert_eq!(first.phase, MonitorPhase::SpvPre);
            }
            other => panic!("expected simple SPV event abort, got {other:?}"),
        }
        assert_eq!(c.state(), State::Faulted);
        assert!(c.spv_plan.is_none());
        assert_eq!(c.scan.quiesce_calls, 1);
        assert_eq!(c.scan.end_session_calls, 0);
        assert!(c.supervision_report().events >= 1);
    }

    #[test]
    fn simple_irq_spv_write_error_invalidates_plan_and_retains_bus_error() {
        use crate::power::supervision::SelectedSupervision;

        let event = Cell::new(None);
        let time = Cell::new(0u64);
        let line_event = Cell::new(false);
        let armed = Cell::new(false);
        let arm_calls = Cell::new(0);
        let disarm_calls = Cell::new(0);
        let fail_write = Cell::new(false);
        let mut bus = Bus::new(&event);
        bus.fail_output_write_when(&fail_write);
        let mut scan = MockOptical::new(&event);
        scan.signal_on_begin_frame = Some((2, &fail_write));
        let line = MockLine {
            event: &line_event,
            armed: &armed,
            arm_calls: &arm_calls,
            disarm_calls: &disarm_calls,
        };
        let mut c = Controller::new_supervised(bus, scan, SelectedSupervision::simple_irq(line));
        let mut delay = Delay(&time);
        c.initialize(&mut delay, || time.get()).unwrap();
        let bytes = frame_buffer();
        let frame = Frame::from_bytes(&bytes).unwrap();

        match c.refresh_explicit_observed(frame, &mut delay, || time.get(), || 0, |_| {}) {
            Err(RefreshError::Frame {
                index,
                primary: OperationError::Bias { primary, cleanup },
                ..
            }) => {
                assert_eq!(index, 1);
                assert_eq!(primary, bias::Error::Bus(ErrorKind::Other));
                assert!(cleanup.verified());
            }
            other => panic!("expected simple SPV write error, got {other:?}"),
        }
        assert_eq!(c.state(), State::Faulted);
        assert!(c.spv_plan.is_none());
        assert_eq!(c.supervision_report().events, 0);
        assert_eq!(c.scan.quiesce_calls, 1);
    }

    #[test]
    fn simple_irq_final_audit_catches_late_fault_and_cleans_up() {
        use crate::power::supervision::{MonitorFault, SelectedSupervision, SupervisionError};

        let event = Cell::new(None);
        let time = Cell::new(0u64);
        let line_event = Cell::new(false);
        let armed = Cell::new(false);
        let arm_calls = Cell::new(0);
        let disarm_calls = Cell::new(0);
        let lost = Cell::new(false);
        let mut bus = Bus::new(&event);
        bus.force_pg_low_on(&lost);
        let mut scan = MockOptical::new(&event);
        scan.lose_pg_after_frame = Some((1, &lost));
        let line = MockLine {
            event: &line_event,
            armed: &armed,
            arm_calls: &arm_calls,
            disarm_calls: &disarm_calls,
        };
        let mut c = Controller::new_supervised(bus, scan, SelectedSupervision::simple_irq(line));
        let mut delay = Delay(&time);
        c.initialize(&mut delay, || time.get()).unwrap();
        let bytes = frame_buffer();
        let frame = Frame::from_bytes(&bytes).unwrap();

        match c.refresh_explicit_observed(frame, &mut delay, || time.get(), || 0, |_| {}) {
            Err(RefreshError::Finish(OperationError::Bias { primary, cleanup })) => {
                assert!(
                    matches!(
                        primary,
                        bias::Error::Supervision(SupervisionError::Monitor(
                            MonitorFault::UnexpectedEvent(_)
                        ))
                    ),
                    "{primary:?}"
                );
                assert!(cleanup.verified());
            }
            other => panic!("expected final-audit failure, got {other:?}"),
        }
        assert_eq!(c.state(), State::Faulted);
        assert!(c.spv_plan.is_none());
        assert_eq!(c.scan.quiesce_calls, 1);
        assert_eq!(c.scan.end_session_calls, 0);
    }

    #[test]
    fn supervised_refresh_arms_before_oe_disarms_and_repeats() {
        use crate::power::supervision::SelectedSupervision;

        let event = Cell::new(None);
        let time = Cell::new(0u64);
        let line_event = Cell::new(false);
        let armed = Cell::new(false);
        let arm_calls = Cell::new(0);
        let disarm_calls = Cell::new(0);
        let line = MockLine {
            event: &line_event,
            armed: &armed,
            arm_calls: &arm_calls,
            disarm_calls: &disarm_calls,
        };
        let mut c = Controller::new_supervised(
            Bus::new(&event),
            MockOptical::new(&event),
            SelectedSupervision::irq(line),
        );
        let mut delay = Delay(&time);
        c.initialize(&mut delay, || time.get()).unwrap();
        assert_eq!(c.bus.mask0, 0x80);
        assert_eq!(c.bus.latch0, 0);
        let bytes = frame_buffer();
        let frame = Frame::from_bytes(&bytes).unwrap();

        c.refresh_explicit_observed(frame, &mut delay, || time.get(), || 0, |_| {})
            .unwrap();
        assert_eq!(c.state(), State::Idle);
        assert_eq!(arm_calls.get(), 1);
        assert_eq!(disarm_calls.get(), 1);
        assert!(!armed.get());
        assert_eq!(c.bus.mask0, 0x80);
        assert_eq!(c.bus.latch0, 0);
        assert_eq!(c.bus.out, 0xc0);
        assert_eq!(c.bus.gate, 0xfe);
        let metrics = c.supervision_report();
        assert!(metrics.mode_irq);
        assert_eq!(metrics.arm_successes, 1);
        assert_eq!(metrics.disarms, 1);
        assert_eq!(metrics.events, 0);
        assert!(metrics.checkpoints > 0);
        assert!(metrics.input_checks > 0);
        assert!(metrics.line_checks > 0);

        c.refresh_explicit_observed(frame, &mut delay, || time.get(), || 0, |_| {})
            .unwrap();
        assert_eq!(c.state(), State::Idle);
        assert_eq!(arm_calls.get(), 2);
        assert_eq!(disarm_calls.get(), 2);
        assert_eq!(c.bus.mask0, 0x80);
        assert_eq!(c.bus.latch0, 0);
        // Metrics reset on the next arm and describe the latest session.
        let metrics = c.supervision_report();
        assert_eq!(metrics.arm_successes, 1);
        assert_eq!(metrics.disarms, 1);
        assert_eq!(metrics.events, 0);
    }

    #[test]
    fn supervised_event_during_scan_fails_cleanup_and_disarms() {
        use crate::power::supervision::{MonitorFault, SelectedSupervision, SupervisionError};

        let event = Cell::new(None);
        let time = Cell::new(0u64);
        let line_event = Cell::new(false);
        let armed = Cell::new(false);
        let arm_calls = Cell::new(0);
        let disarm_calls = Cell::new(0);
        let mut scan = MockOptical::new(&event);
        scan.irq_event = Some((1, &line_event));
        let line = MockLine {
            event: &line_event,
            armed: &armed,
            arm_calls: &arm_calls,
            disarm_calls: &disarm_calls,
        };
        let mut c =
            Controller::new_supervised(Bus::new(&event), scan, SelectedSupervision::irq(line));
        let mut delay = Delay(&time);
        c.initialize(&mut delay, || time.get()).unwrap();
        let bytes = frame_buffer();
        let frame = Frame::from_bytes(&bytes).unwrap();
        match c.refresh_explicit_observed(frame, &mut delay, || time.get(), || 0, |_| {}) {
            Err(RefreshError::Frame {
                index,
                primary: OperationError::Bias { primary, cleanup },
                ..
            }) => {
                assert_eq!(index, 1);
                assert!(matches!(
                    primary,
                    bias::Error::Supervision(SupervisionError::Monitor(
                        MonitorFault::UnexpectedEvent(_)
                    ))
                ));
                assert!(cleanup.verified());
                assert!(!cleanup.monitor.events_clean());
            }
            other => panic!("expected supervised post-frame failure, got {other:?}"),
        }
        assert_eq!(c.state(), State::Faulted);
        assert_eq!(arm_calls.get(), 1);
        assert_eq!(disarm_calls.get(), 1);
        assert!(!armed.get());
        assert_eq!(c.bus.mask0, 0x80);
        assert_eq!(c.bus.latch0, 0);
        let metrics = c.supervision_report();
        assert!(metrics.events > 0);
        assert_eq!(metrics.arm_successes, 1);
        assert_eq!(metrics.disarms, 1);
    }

    #[test]
    fn supervised_transport_event_aborts_rows_contains_and_blocks_reuse() {
        let event = Cell::new(None);
        let time = Cell::new(0u64);
        let line_event = Cell::new(false);
        let armed = Cell::new(false);
        let arm_calls = Cell::new(0);
        let disarm_calls = Cell::new(0);
        let mut scan = MockOptical::new(&event);
        scan.irq_event = Some((1, &line_event));
        scan.transport_abort_on_irq = true;
        let line = MockLine {
            event: &line_event,
            armed: &armed,
            arm_calls: &arm_calls,
            disarm_calls: &disarm_calls,
        };
        let mut c =
            Controller::new_supervised(Bus::new(&event), scan, SelectedSupervision::irq(line));
        let mut delay = Delay(&time);
        c.initialize(&mut delay, || time.get()).unwrap();
        let bytes = frame_buffer();
        let frame = Frame::from_bytes(&bytes).unwrap();
        match c.refresh_explicit_observed(frame, &mut delay, || time.get(), || 0, |_| {}) {
            Err(RefreshError::Frame {
                index,
                primary: OperationError::Transport { primary, cleanup },
                ..
            }) => {
                assert_eq!(index, 1);
                assert_eq!(primary, ErrorKind::Other);
                assert!(cleanup.verified());
                assert!(!cleanup.monitor.events_clean());
            }
            other => panic!("expected supervised transport abort, got {other:?}"),
        }
        assert_eq!(c.state(), State::Faulted);
        assert_eq!(c.scan.rows_calls, 2);
        assert_eq!(c.scan.quiesce_calls, 1);
        assert_eq!(c.scan.end_session_calls, 0);
        assert_eq!(arm_calls.get(), 1);
        assert_eq!(disarm_calls.get(), 1);
        assert!(!armed.get());
        assert_eq!(c.bus.mask0, 0x80);
        assert_eq!(c.bus.latch0, 0);
        assert_eq!(c.bus.out & 1, 0);
        assert!(
            c.refresh_explicit_observed(frame, &mut delay, || time.get(), || 0, |_| {})
                .is_err()
        );
        assert_eq!(arm_calls.get(), 1);
        assert_eq!(disarm_calls.get(), 1);
        assert_eq!(c.scan.end_session_calls, 0);
    }

    #[test]
    fn explicit_pgood_fixture_exercises_isr_ack_transport_abort_and_restoration() {
        use crate::power::supervision::SelectedSupervision;

        let event = Cell::new(None);
        let time = Cell::new(0u64);
        let fixture = FixtureShared::new();
        let mut bus = Bus::new(&event);
        bus.attach_fixture(&fixture);
        let line = FixtureLine(&fixture);
        let scan = MockOptical::new(&event);
        let mut c = Controller::new_supervised(bus, scan, SelectedSupervision::irq(line));
        c.bus.forbid_bias = true;
        c.bus.forbid_oe = true;
        let mut delay = Delay(&time);
        c.initialize(&mut delay, || time.get()).unwrap();
        // Model the reset mask state on the real PCAL6416A for this fixture.
        c.bus.mask0 = 0xff;
        c.bus.mask1 = 0xff;
        let bytes = frame_buffer();
        let frame = Frame::from_bytes(&bytes).unwrap();

        let report = c
            .explicit_pgood_fixture(frame, &mut delay, || time.get(), || 0)
            .unwrap();
        assert_eq!(report.low_status_before, [0, 0x80]);
        assert_eq!(report.low_input[1] & 0x80, 0);
        assert_eq!(report.low_status_after, [0, 0]);
        assert!(report.low_sticky_retained >= 1);
        assert_eq!(report.low_edge_to_observe_cycles, Some(50));
        assert_eq!(report.high_status_before, [0, 0x80]);
        assert_eq!(report.high_input[1] & 0x80, 0x80);
        assert_eq!(report.high_status_after, [0, 0]);
        assert!(report.high_sticky_retained >= 1);
        assert_eq!(report.high_edge_to_observe_cycles, Some(50));
        assert!(report.disarm_active_high);
        assert!(report.disarm_active_sticky >= 1);
        assert!(report.disarm_post_high);
        assert_eq!(report.disarm_post_sticky, report.disarm_active_sticky);
        assert!(report.transport_aborted);
        assert!(report.transport_event_observed);
        assert!(report.cleanup_verified);

        assert_eq!(c.state(), State::Faulted);
        assert_eq!(c.scan.rows_calls, 0);
        assert_eq!(c.scan.quiesce_calls, 1);
        assert_eq!(c.scan.end_session_calls, 0);
        assert_eq!(c.bus.pull_enable1, 0x55);
        assert_eq!(c.bus.pull_select1, 0x2a);
        assert_eq!(c.bus.mask0, 0xff);
        assert_eq!(c.bus.mask1, 0xff);
        assert!(!fixture.listening.get());
        assert!(fixture.high.get());
        let metrics = c.supervision_report();
        assert!(metrics.events > 0);
        assert!(metrics.line_checks > 0);
    }

    #[test]
    fn explicit_pgood_fixture_retains_transport_error_when_cleanup_fails() {
        use crate::power::supervision::SelectedSupervision;

        let event = Cell::new(None);
        let time = Cell::new(0u64);
        let fixture = FixtureShared::new();
        let fail_cleanup = Cell::new(false);
        let mut bus = Bus::new(&event);
        bus.attach_fixture(&fixture);
        bus.fail_read_when(&fail_cleanup);
        let mut scan = MockOptical::new(&event);
        scan.signal_on_rows_supervision = Some(&fail_cleanup);
        let line = FixtureLine(&fixture);
        let mut c = Controller::new_supervised(bus, scan, SelectedSupervision::irq(line));
        let mut delay = Delay(&time);
        c.initialize(&mut delay, || time.get()).unwrap();
        c.bus.mask0 = 0xff;
        c.bus.mask1 = 0xff;
        let bytes = frame_buffer();
        let frame = Frame::from_bytes(&bytes).unwrap();

        match c.explicit_pgood_fixture(frame, &mut delay, || time.get(), || 0) {
            Err(ExplicitPgoodFixtureError::Transport { primary, cleanup }) => {
                assert_eq!(primary, ErrorKind::Other);
                assert!(!cleanup.verified());
                assert!(!cleanup.monitor.restored());
            }
            other => panic!("expected retained transport error with failed cleanup, got {other:?}"),
        }
        assert_eq!(c.state(), State::Faulted);
        assert!(!fixture.listening.get());
    }

    #[test]
    fn supervised_arm_failure_aborts_before_oe_and_contains() {
        let event = Cell::new(None);
        let time = Cell::new(0u64);
        let line_event = Cell::new(true);
        let armed = Cell::new(false);
        let arm_calls = Cell::new(0);
        let disarm_calls = Cell::new(0);
        let line = MockLine {
            event: &line_event,
            armed: &armed,
            arm_calls: &arm_calls,
            disarm_calls: &disarm_calls,
        };
        let mut c = Controller::new_supervised(
            Bus::new(&event),
            MockOptical::new(&event),
            SelectedSupervision::irq(line),
        );
        let mut delay = Delay(&time);
        c.initialize(&mut delay, || time.get()).unwrap();
        let bytes = frame_buffer();
        let frame = Frame::from_bytes(&bytes).unwrap();
        match c.refresh_explicit_observed(frame, &mut delay, || time.get(), || 0, |_| {}) {
            Err(RefreshError::Start(OperationError::Supervision { cleanup, .. })) => {
                assert!(cleanup.verified());
            }
            other => panic!("expected pre-OE arm failure, got {other:?}"),
        }
        assert_eq!(c.state(), State::Faulted);
        assert_eq!(c.bus.out & 1, 0);
        assert_eq!(arm_calls.get(), 0);
        assert_eq!(disarm_calls.get(), 1);
        assert_eq!(c.bus.mask0, 0x80);
        assert_eq!(c.bus.latch0, 0);
    }
}
