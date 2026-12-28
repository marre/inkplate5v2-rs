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

use super::super::resume::Step as ResumeStep;
use super::super::supervision::{IrqLine, MonitorFault, MonitorPhase, SupervisionError};
#[cfg(any(test, feature = "diagnostics"))]
use super::Cleanup;
use super::operation::RefreshMachine;
use super::{
    Controller, ScanControl, bias,
    refresh::{ProfileEvent, RefreshError},
};
#[cfg(any(test, feature = "diagnostics"))]
use super::{OperationError, State, logic};
use crate::explicit_frame::PadBlockCounts;
#[cfg(any(test, feature = "diagnostics"))]
use crate::explicit_frame::ProducerProfileSample;
#[cfg(feature = "compact-native16")]
use crate::explicit_frame::cadence::{ImageCadence, ReducedFillerReport, ReducedFillerTarget};
#[cfg(test)]
use crate::refresh_plan::FULL_FRAMES;
#[cfg(any(test, feature = "diagnostics"))]
use crate::timing;
use crate::timing::Step;
use crate::{Frame, explicit_frame::cadence::CycleReport, refresh_plan::FrameStep};
use embedded_hal::{delay::DelayNs, i2c::I2c};

#[cfg(any(test, feature = "diagnostics"))]
#[derive(Debug, Default)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct ExplicitRefreshReport {
    pub profile: super::refresh::RefreshProfile,
    pub cycle: CycleReport,
    pub supervision: super::super::supervision::SupervisionReport,
    pub transactions: super::refresh::TransactionProfile,
}

#[cfg(any(test, feature = "diagnostics"))]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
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

pub(crate) trait LogicPadProbe {
    fn begin_block(&mut self);
    fn end_block(&mut self, expected: PadBlockCounts) -> bool;
    fn record_refill(&mut self, us: u64);
}

#[cfg(any(test, feature = "diagnostics"))]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct PacedPhaseSample {
    pub phase: u32,
    pub blocks: u32,
    pub elapsed_us: u32,
    pub max_refill_us: u32,
    pub min_margin_us: u32,
    pub max_late_us: u32,
    pub max_handoff_us: u32,
    pub idle_pads: u8,
    pub begin_pads: u8,
    pub vertical_pads: u8,
    pub handover_pads: u8,
    pub rows_pads: u8,
}

#[cfg(any(test, feature = "diagnostics"))]
impl PacedPhaseSample {
    pub const EMPTY: Self = Self {
        phase: 0,
        blocks: 0,
        elapsed_us: 0,
        max_refill_us: 0,
        min_margin_us: 0,
        max_late_us: 0,
        max_handoff_us: 0,
        idle_pads: 0,
        begin_pads: 0,
        vertical_pads: 0,
        handover_pads: 0,
        rows_pads: 0,
    };
}

#[cfg(any(test, feature = "diagnostics"))]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct ExplicitPacedReport {
    pub phases: u32,
    pub blocks: u64,
    pub windows: u32,
    pub elapsed_us: u64,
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
    WindowAbort(Cleanup<I, T>),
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
    #[cfg(feature = "compact-native16")]
    fn optical_begin_session_cadence(&mut self, cadence: ImageCadence) -> Result<(), Self::Error> {
        let _ = cadence;
        self.optical_begin_session()
    }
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
        probe: Option<&mut dyn LogicPadProbe>,
    ) -> Result<(), Self::Error>;
    /// Diagnostic panel-off producer timing loop. It fills, prepares and
    /// launches image blocks sequentially without cadence starts or the
    /// production producer guard; never used for powered scan qualification.
    #[cfg(any(test, feature = "diagnostics"))]
    fn optical_profile_producer(
        &mut self,
        frame: Frame<'_>,
        pairs: u16,
        on_sample: &mut dyn FnMut(ProducerProfileSample),
    ) -> Result<u32, Self::Error>;
    /// Sample the routed CL/SPH/LE/CKV/D0/D1 pad levels without driving a
    /// new value. Bit order: 0=CL,1=SPH,2=LE,3=CKV,4=D0,5=D1.
    #[cfg(any(test, feature = "diagnostics"))]
    fn optical_sample_pads(&mut self) -> Result<u8, Self::Error>;
    #[cfg(all(feature = "diagnostics", target_arch = "xtensa"))]
    fn optical_attach_pad_counters(
        &mut self,
        counters: &mut crate::PadCounters<'_>,
    ) -> Result<(), Self::Error>;
    /// End the active explicit session after verified shutdown and confirmed
    /// stop/detach, restoring the transport to the Idle preparation state for
    /// reuse of the persistent session storage on another refresh.
    fn optical_end_session(&mut self) -> Result<(), Self::Error>;
}

impl<I: I2c, T: ExplicitOpticalScan, L: IrqLine> Controller<I, T, L> {
    pub(super) fn verify_output_current(&mut self) -> Result<(), bias::Error<I::Error>> {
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

    pub(super) fn set_scan_spv_current(&mut self, high: bool) -> Result<(), bias::Error<I::Error>> {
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

    pub(super) fn arm_supervision(&mut self) -> Option<Result<(), SupervisionError<I::Error>>> {
        let Self {
            bus, supervision, ..
        } = self;
        supervision
            .inner_mut()
            .map(|supervisor| supervisor.arm(bus).map(|_| ()))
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
        let mut machine = RefreshMachine::<I::Error, T::Error>::new();
        let result = loop {
            match machine.poll(
                self,
                frame,
                delay,
                &mut now_ms,
                &mut now_us,
                &mut observe,
                &mut |_| {},
            ) {
                ResumeStep::Wait(wait) => delay.delay_ms(wait.milliseconds),
                ResumeStep::Done(result) => break result,
            }
        };
        if result.is_ok() {
            observe(ProfileEvent::Finished);
        }
        result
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
        self.logic_only_start_with_cadence(delay, now_ms, None)
    }

    #[cfg(any(test, feature = "diagnostics"))]
    fn logic_only_start_with_cadence<D: DelayNs>(
        &mut self,
        delay: &mut D,
        now_ms: &mut impl FnMut() -> u64,
        cadence: Option<crate::explicit_frame::cadence::ImageCadence>,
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
        #[cfg(feature = "compact-native16")]
        let begin = match cadence {
            Some(cadence) => self.scan.optical_begin_session_cadence(cadence),
            None => self.scan.optical_begin_session(),
        };
        #[cfg(not(feature = "compact-native16"))]
        let begin = {
            let _ = cadence;
            self.scan.optical_begin_session()
        };
        if let Err(primary) = begin {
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
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn explicit_paced_transport<D: DelayNs>(
        &mut self,
        frame: Frame<'_>,
        delay: &mut D,
        mut now_ms: impl FnMut() -> u64,
        mut now_us: impl FnMut() -> u64,
        duration_us: u64,
        window_us: u64,
        on_phase: &mut dyn FnMut(PacedPhaseSample),
        on_window: &mut dyn FnMut() -> bool,
    ) -> Result<ExplicitPacedReport, ExplicitLogicError<I::Error, T::Error>> {
        if duration_us == 0 || window_us == 0 {
            return Err(ExplicitLogicError::Start(OperationError::InvalidState(
                State::Idle,
            )));
        }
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
        let start_us = now_us();
        let mut next_window = start_us.saturating_add(window_us);
        let mut report = ExplicitPacedReport {
            min_margin_us: u64::MAX,
            ..Default::default()
        };
        let mut phase = 0u32;
        loop {
            let phase_start = now_us();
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
                &mut || false,
                None
            ));
            for &step in timing::FRAME_SETTLE {
                scan_step!(self.scan.optical_direct_step(step));
            }
            let rows_pads = sample_checked!(4, 0x02);
            if let Err(primary) = logic::verify_refresh_logic(&mut self.bus) {
                let cleanup = self.cleanup(delay, &mut now_ms, &mut now_us);
                return Err(ExplicitLogicError::Logic { primary, cleanup });
            }
            let phase_end = now_us();
            let active_elapsed = phase_end.saturating_sub(start_us);
            let min_margin_us = if cycle.min_margin_us == u64::MAX {
                0
            } else {
                cycle.min_margin_us
            };
            let clamp = |value: u64| value.min(u64::from(u32::MAX)) as u32;
            on_phase(PacedPhaseSample {
                phase,
                blocks: clamp(cycle.blocks as u64),
                elapsed_us: clamp(phase_end.saturating_sub(phase_start)),
                max_refill_us: clamp(cycle.max_refill_us),
                min_margin_us: clamp(min_margin_us),
                max_late_us: clamp(cycle.max_late_us),
                max_handoff_us: clamp(cycle.max_handoff_us),
                idle_pads,
                begin_pads,
                vertical_pads,
                handover_pads,
                rows_pads,
            });
            report.phases = report.phases.saturating_add(1);
            report.blocks = report.blocks.saturating_add(cycle.blocks as u64);
            report.max_refill_us = report.max_refill_us.max(cycle.max_refill_us);
            report.min_margin_us = report.min_margin_us.min(min_margin_us);
            report.max_late_us = report.max_late_us.max(cycle.max_late_us);
            report.max_handoff_us = report.max_handoff_us.max(cycle.max_handoff_us);
            if phase_end >= next_window {
                if !on_window() {
                    let cleanup = self.cleanup(delay, &mut now_ms, &mut now_us);
                    return Err(ExplicitLogicError::WindowAbort(cleanup));
                }
                report.windows = report.windows.saturating_add(1);
                next_window = next_window.saturating_add(window_us);
            }
            if active_elapsed >= duration_us {
                report.elapsed_us = active_elapsed;
                break;
            }
            phase = phase.saturating_add(1);
        }
        scan_step!(self.scan.optical_begin_frame());
        let _second_begin_pads = sample_checked!(5, 0x02);
        if let Err(primary) = logic::verify_refresh_logic(&mut self.bus) {
            let cleanup = self.cleanup(delay, &mut now_ms, &mut now_us);
            return Err(ExplicitLogicError::Logic { primary, cleanup });
        }
        let cleanup = self.cleanup(delay, &mut now_ms, &mut now_us);
        if !cleanup.verified() {
            return Err(ExplicitLogicError::Shutdown(cleanup));
        }
        if report.min_margin_us == u64::MAX {
            report.min_margin_us = 0;
        }
        Ok(report)
    }

    #[cfg(any(test, feature = "diagnostics"))]
    pub(crate) fn explicit_producer_profile<D: DelayNs>(
        &mut self,
        frame: Frame<'_>,
        delay: &mut D,
        mut now_ms: impl FnMut() -> u64,
        pairs: u16,
        on_sample: &mut dyn FnMut(ProducerProfileSample),
    ) -> Result<u32, ExplicitLogicError<I::Error, T::Error>> {
        let mut now_us = || 0u64;
        self.logic_only_start(delay, &mut now_ms)?;
        match self.scan.optical_profile_producer(frame, pairs, on_sample) {
            Ok(samples) => {
                if let Err(primary) = logic::verify_refresh_logic(&mut self.bus) {
                    let cleanup = self.cleanup(delay, &mut now_ms, &mut now_us);
                    return Err(ExplicitLogicError::Logic { primary, cleanup });
                }
                let cleanup = self.cleanup(delay, &mut now_ms, &mut now_us);
                if !cleanup.verified() {
                    return Err(ExplicitLogicError::Shutdown(cleanup));
                }
                Ok(samples)
            }
            Err(primary) => {
                let cleanup = self.cleanup(delay, &mut now_ms, &mut now_us);
                Err(ExplicitLogicError::Transport { primary, cleanup })
            }
        }
    }

    #[cfg(any(test, feature = "diagnostics"))]
    pub(crate) fn explicit_logic_check<D: DelayNs>(
        &mut self,
        frame: Frame<'_>,
        delay: &mut D,
        now_ms: impl FnMut() -> u64,
    ) -> Result<ExplicitLogicReport, ExplicitLogicError<I::Error, T::Error>> {
        self.explicit_logic_check_with_checkpoint(frame, delay, now_ms, &mut || false)
    }

    /// The hook is diagnostics-only, confined to the logic-only image scan.
    /// It is never passed to a bias-enabled operation.
    #[cfg(any(test, feature = "diagnostics"))]
    pub(crate) fn explicit_logic_check_with_checkpoint<D: DelayNs>(
        &mut self,
        frame: Frame<'_>,
        delay: &mut D,
        mut now_ms: impl FnMut() -> u64,
        checkpoint: &mut dyn FnMut() -> bool,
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
            checkpoint,
            None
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

    #[cfg(all(feature = "diagnostics", target_arch = "xtensa"))]
    pub(crate) fn explicit_logic_check_counted<D: DelayNs>(
        &mut self,
        frame: Frame<'_>,
        delay: &mut D,
        mut now_ms: impl FnMut() -> u64,
        counters: &mut crate::PadCounters<'_>,
    ) -> Result<ExplicitLogicReport, ExplicitLogicError<I::Error, T::Error>> {
        let mut now_us = || 0u64;
        self.logic_only_start(delay, &mut now_ms)?;
        if let Err(primary) = self.scan.optical_attach_pad_counters(counters) {
            let cleanup = self.cleanup(delay, &mut now_ms, &mut now_us);
            return Err(ExplicitLogicError::Transport { primary, cleanup });
        }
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
            &mut || false,
            Some(counters),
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

    #[cfg(feature = "compact-native16")]
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn explicit_reduced_filler_check<D: DelayNs>(
        &mut self,
        frame: Frame<'_>,
        target: ReducedFillerTarget,
        delay: &mut D,
        mut now_ms: impl FnMut() -> u64,
    ) -> Result<ReducedFillerReport, ExplicitLogicError<I::Error, T::Error>> {
        let cadence =
            target
                .cadence()
                .ok_or(ExplicitLogicError::Start(OperationError::InvalidState(
                    State::Idle,
                )))?;
        let mut now_us = || 0u64;
        self.logic_only_start_with_cadence(delay, &mut now_ms, Some(cadence))?;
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
        let mut report = ReducedFillerReport {
            target: Some(target),
            extra_pairs: cadence.extra_pairs(),
            row_nanos: target.row_nanos(),
            block_us: target.block_us(),
            slot_us: target.slot_us(),
            min_margin_us: u64::MAX,
            min_phase_elapsed_us: u64::MAX,
            pads_ok: false,
            ..Default::default()
        };
        let _ = sample_checked!(0, 0x02);
        let mut refill_us = [0u64;
            crate::waveform::PHASES * (crate::HEIGHT / crate::explicit_frame::cadence::BLOCK_ROWS)];
        let mut refill_count = 0usize;
        for phase in 0..crate::waveform::PHASES {
            if let Err(primary) = logic::verify_refresh_logic(&mut self.bus) {
                let cleanup = self.cleanup(delay, &mut now_ms, &mut now_us);
                return Err(ExplicitLogicError::Logic { primary, cleanup });
            }
            scan_step!(self.scan.optical_begin_frame());
            let _ = sample_checked!(1, 0x02);
            scan_step!(
                self.scan
                    .optical_prepare_frame(frame, FrameStep::Image(phase))
            );
            for &step in timing::FRAME_START {
                if !matches!(step, Step::Spv(_)) {
                    scan_step!(self.scan.optical_direct_step(step));
                }
            }
            let _ = sample_checked!(2, 0x0a);
            scan_step!(self.scan.optical_end_vertical());
            let _ = sample_checked!(3, 0x0a);
            let mut cycle = CycleReport {
                min_margin_us: u64::MAX,
                ..Default::default()
            };
            scan_step!(self.scan.optical_run_rows(
                frame,
                FrameStep::Image(phase),
                phase,
                &mut cycle,
                &mut || false,
                None
            ));
            for &step in timing::FRAME_SETTLE {
                scan_step!(self.scan.optical_direct_step(step));
            }
            let _ = sample_checked!(4, 0x02);
            report.phases = report.phases.saturating_add(1);
            report.blocks = report.blocks.saturating_add(cycle.blocks as u32);
            report.max_refill_us = report.max_refill_us.max(cycle.max_refill_us);
            report.min_margin_us = report.min_margin_us.min(cycle.min_margin_us);
            report.max_late_us = report.max_late_us.max(cycle.max_late_us);
            report.max_handoff_us = report.max_handoff_us.max(cycle.max_handoff_us);
            report.total_elapsed_us = report.total_elapsed_us.saturating_add(cycle.elapsed_us);
            report.min_phase_elapsed_us = report.min_phase_elapsed_us.min(cycle.elapsed_us);
            report.max_phase_elapsed_us = report.max_phase_elapsed_us.max(cycle.elapsed_us);
            for &sample in cycle.refill_us[..usize::from(cycle.refill_count)].iter() {
                if let Some(slot) = refill_us.get_mut(refill_count) {
                    *slot = sample;
                    refill_count += 1;
                }
            }
        }
        let sorted = &mut refill_us[..refill_count];
        sorted.sort_unstable();
        let at = |percent: u32| {
            if refill_count == 0 {
                0
            } else {
                let index = (percent as usize * refill_count).div_ceil(100);
                sorted
                    .get(index.saturating_sub(1).min(refill_count - 1))
                    .copied()
                    .unwrap_or(0)
            }
        };
        report.refill_samples = u32::try_from(refill_count).unwrap_or(u32::MAX);
        report.refill_min_us = sorted.first().copied().unwrap_or(0);
        report.refill_mean_us = if refill_count == 0 {
            0
        } else {
            sorted.iter().copied().sum::<u64>() / refill_count as u64
        };
        report.refill_p50_us = at(50);
        report.refill_p95_us = at(95);
        report.refill_p99_us = at(99);
        scan_step!(self.scan.optical_begin_frame());
        let _ = sample_checked!(5, 0x02);
        if let Err(primary) = logic::verify_refresh_logic(&mut self.bus) {
            let cleanup = self.cleanup(delay, &mut now_ms, &mut now_us);
            return Err(ExplicitLogicError::Logic { primary, cleanup });
        }
        let cleanup = self.cleanup(delay, &mut now_ms, &mut now_us);
        if !cleanup.verified() {
            return Err(ExplicitLogicError::Shutdown(cleanup));
        }
        report.pads_ok = true;
        Ok(report)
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
            scan.optical_run_rows(
                frame,
                FrameStep::Image(0),
                0,
                &mut cycle,
                &mut checkpoint,
                None,
            )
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
pub(crate) mod tests {
    use super::*;
    use crate::power::lifecycle::tests::{Bus, Delay, Event, FixtureLine, FixtureShared};
    use crate::power::supervision::{IrqLine, LineObservation, SelectedSupervision};
    use core::cell::Cell;
    use embedded_hal::i2c::ErrorKind;

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub(crate) enum Fail {
        Configure,
        Route,
        BeginSession,
        BeginFrame,
        Prepare,
        Direct,
        EndVertical,
        Rows,
        EndSession,
        Quiesce,
    }

    pub(crate) struct MockOptical<'a> {
        event: &'a Cell<Option<Event>>,
        pub(crate) fail: Option<Fail>,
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
        paced: bool,
    }

    impl<'a> MockOptical<'a> {
        pub(crate) fn new(event: &'a Cell<Option<Event>>) -> Self {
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
                paced: false,
            }
        }
    }

    impl ScanControl for MockOptical<'_> {
        type Error = ErrorKind;

        fn quiesce(&mut self) -> Result<(), Self::Error> {
            self.quiesce_calls += 1;
            self.event.set(Some(Event::Stop));
            if self.fail == Some(Fail::Quiesce) {
                Err(ErrorKind::Other)
            } else {
                Ok(())
            }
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
            _: Option<&mut dyn LogicPadProbe>,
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
            if self.paced {
                cycle.max_refill_us = 100;
                cycle.min_margin_us = 50;
                cycle.max_late_us = 1;
                cycle.max_handoff_us = 100;
            }
            Ok(())
        }

        fn optical_profile_producer(
            &mut self,
            _: Frame<'_>,
            _: u16,
            _: &mut dyn FnMut(crate::explicit_frame::ProducerProfileSample),
        ) -> Result<u32, ErrorKind> {
            Ok(0)
        }

        fn optical_sample_pads(&mut self) -> Result<u8, Self::Error> {
            self.sample_calls += 1;
            if self.paced {
                let index = (self.sample_calls - 1) % 5;
                return Ok(match index {
                    0 | 1 | 4 => 0x02,
                    2 | 3 => 0x0a,
                    _ => 0xff,
                });
            }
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
    fn paced_transport_repeats_phases_and_ends_faulted_with_cleanup() {
        let event = Cell::new(None);
        let time = Cell::new(0u64);
        let mut c = controller(&event);
        c.scan.paced = true;
        c.bus.forbid_bias = true;
        c.bus.forbid_oe = true;
        let mut delay = Delay(&time);
        c.initialize(&mut delay, || time.get()).unwrap();
        let bytes = frame_buffer();
        let frame = Frame::from_bytes(&bytes).unwrap();
        let tick = Cell::new(0u64);
        let now_us = || {
            tick.set(tick.get().saturating_add(150_000));
            tick.get()
        };
        let mut phases = 0u32;
        let mut pads_ok = true;
        let mut on_phase = |sample: PacedPhaseSample| {
            phases += 1;
            pads_ok &= sample.blocks == 30
                && sample.max_refill_us == 100
                && sample.min_margin_us == 50
                && sample.max_late_us == 1
                && sample.max_handoff_us == 100
                && sample.idle_pads == 0x02
                && sample.begin_pads == 0x02
                && sample.vertical_pads == 0x0a
                && sample.handover_pads == 0x0a
                && sample.rows_pads == 0x02;
        };
        let mut windows = 0u32;
        let mut on_window = || {
            windows += 1;
            true
        };
        let report = c
            .explicit_paced_transport(
                frame,
                &mut delay,
                || time.get(),
                now_us,
                2_000_000,
                500_000,
                &mut on_phase,
                &mut on_window,
            )
            .unwrap();
        drop(on_phase);
        drop(on_window);
        assert!(report.phases > 1);
        assert_eq!(report.phases, phases);
        assert_eq!(report.blocks, u64::from(phases) * 30);
        assert_eq!(report.windows, windows);
        assert_eq!(report.max_refill_us, 100);
        assert_eq!(report.min_margin_us, 50);
        assert_eq!(report.max_late_us, 1);
        assert_eq!(report.max_handoff_us, 100);
        assert!(pads_ok);
        assert_eq!(c.scan.quiesce_calls, 1);
        assert_eq!(c.state(), State::Faulted);
        assert!(
            c.explicit_paced_transport(
                frame,
                &mut delay,
                || time.get(),
                || 0,
                1,
                1,
                &mut |_| {},
                &mut || true,
            )
            .is_err()
        );
    }

    #[test]
    fn paced_transport_window_abort_cleans_up_without_retry() {
        let event = Cell::new(None);
        let time = Cell::new(0u64);
        let mut c = controller(&event);
        c.scan.paced = true;
        c.bus.forbid_bias = true;
        c.bus.forbid_oe = true;
        let mut delay = Delay(&time);
        c.initialize(&mut delay, || time.get()).unwrap();
        let bytes = frame_buffer();
        let frame = Frame::from_bytes(&bytes).unwrap();
        let tick = Cell::new(0u64);
        let now_us = || {
            tick.set(tick.get().saturating_add(150_000));
            tick.get()
        };
        let mut windows = 0u32;
        let error = c
            .explicit_paced_transport(
                frame,
                &mut delay,
                || time.get(),
                now_us,
                2_000_000,
                500_000,
                &mut |_| {},
                &mut || {
                    windows += 1;
                    false
                },
            )
            .unwrap_err();
        match error {
            ExplicitLogicError::WindowAbort(cleanup) => assert!(cleanup.verified()),
            other => panic!("unexpected failure: {other:?}"),
        }
        assert_eq!(windows, 1);
        assert_eq!(c.scan.quiesce_calls, 1);
        assert_eq!(c.state(), State::Faulted);
    }

    #[test]
    fn logic_only_checkpoint_abort_retains_primary_and_verified_cleanup() {
        let event = Cell::new(None);
        let time = Cell::new(0u64);
        let mut c = controller(&event);
        c.bus.forbid_bias = true;
        c.bus.forbid_oe = true;
        let mut delay = Delay(&time);
        c.initialize(&mut delay, || time.get()).unwrap();
        let bytes = frame_buffer();
        let frame = Frame::from_bytes(&bytes).unwrap();
        let mut calls = 0;
        let error = c
            .explicit_logic_check_with_checkpoint(frame, &mut delay, || time.get(), &mut || {
                calls += 1;
                true
            })
            .unwrap_err();
        match error {
            ExplicitLogicError::Transport { primary, cleanup } => {
                assert_eq!(primary, ErrorKind::Other);
                assert!(cleanup.verified());
            }
            other => panic!("unexpected failure: {other:?}"),
        }
        assert_eq!(calls, 1);
        assert_eq!(c.scan.quiesce_calls, 1);
        assert_eq!(c.state(), State::Faulted);
        assert_eq!(c.bus.out, 0xc0);
        assert_eq!(c.bus.gate, 0xfe);
        assert!(
            c.explicit_logic_check(frame, &mut delay, || time.get())
                .is_err()
        );
    }

    #[test]
    fn cleanup_shutdown_verified_retains_transport_error() {
        let event = Cell::new(None);
        let time = Cell::new(0u64);
        let mut c = controller(&event);
        c.scan.fail = Some(Fail::Quiesce);
        c.bus.forbid_bias = true;
        c.bus.forbid_oe = true;
        let mut delay = Delay(&time);
        c.initialize(&mut delay, || time.get()).unwrap();
        let bytes = frame_buffer();
        let frame = Frame::from_bytes(&bytes).unwrap();
        match c.explicit_logic_check_with_checkpoint(frame, &mut delay, || time.get(), &mut || true)
        {
            Err(ExplicitLogicError::Transport { primary, cleanup }) => {
                assert_eq!(primary, ErrorKind::Other);
                assert!(cleanup.shutdown_verified());
                assert!(!cleanup.verified());
                assert!(cleanup.transport.is_err());
            }
            other => panic!("unexpected failure: {other:?}"),
        }
        assert_eq!(c.state(), State::Faulted);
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
