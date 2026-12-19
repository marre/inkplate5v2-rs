// SPDX-License-Identifier: Apache-2.0

//! Target board API; owns all display resources even after a failed operation.

use crate::{
    BoardResources, DmaCapacityError, Frame,
    power::lifecycle::{
        Cleanup, Controller, InitError, OperationError, State, refresh::RefreshError,
    },
    transport::{self, PendingScan, ScanError, ScanSlot},
};
use esp_hal::{
    Blocking,
    delay::Delay,
    i2c::master::{Config, ConfigError, Error, I2c, SoftwareTimeout},
    peripherals::{GPIO21, GPIO22},
    time::{Duration, Instant, Rate},
};

type PowerController<'d> = Controller<I2c<'d, Blocking>, ScanSlot<'d>>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BoardState {
    Uninitialized,
    Idle,
    Faulted,
}

#[derive(Debug)]
#[allow(dead_code)]
enum InitCause {
    InvalidState,
    Capacity(DmaCapacityError),
    Bus(ConfigError),
    Power(InitError<Error, ScanError>),
}

/// Detailed debug output preserves the initialization failure and any
/// containment evidence. The board remains owned by the caller.
#[derive(Debug)]
#[allow(dead_code)]
pub struct BoardInitError(InitCause);

#[derive(Debug)]
#[allow(dead_code)]
enum RefreshCause {
    NotInitialized,
    #[cfg(feature = "explicit-frame-demo")]
    DetachedExperiment,
    Refresh(RefreshError<Error, ScanError>),
}

/// A failed refresh never authorizes a retry. Debug output includes the
/// failed frame and cleanup evidence where applicable.
#[derive(Debug)]
#[allow(dead_code)]
pub struct RefreshFailure(RefreshCause);

/// A failed powered explicit refresh; no automatic retry is implied.
#[cfg(feature = "explicit-optical-demo")]
#[derive(Debug)]
#[allow(dead_code)]
pub struct ExplicitRefreshFailure(Option<RefreshError<Error, ScanError>>);

/// A failed routed logic-only explicit engine check.
#[cfg(feature = "explicit-optical-demo")]
#[derive(Debug)]
#[allow(dead_code)]
pub struct ExplicitLogicFailure(
    Option<crate::power::lifecycle::optical::ExplicitLogicError<Error, ScanError>>,
);

#[derive(Debug)]
pub struct RecoveryOutcome {
    result: Result<Cleanup<Error, ScanError>, OperationError<Error, ScanError>>,
}

impl RecoveryOutcome {
    /// Digital evidence only; not a physical rail-voltage measurement.
    pub fn digital_shutdown_verified(&self) -> bool {
        self.result.as_ref().is_ok_and(Cleanup::verified)
    }
}

#[cfg(feature = "demo")]
#[derive(Debug)]
#[allow(dead_code)]
pub struct LogicCheckFailure(Option<crate::power::lifecycle::diagnostic::Error<Error, ScanError>>);

/// Demo-only bias check error, including any attempted containment.
#[cfg(feature = "demo")]
#[derive(Debug)]
#[allow(dead_code)]
pub struct BiasCheckFailure(Option<OperationError<Error, ScanError>>);

enum Owned<'d> {
    Pending(BoardResources<'d>),
    Controller(PowerController<'d>),
    // I2c::new consumes its peripheral token even on ConfigError. Retain
    // untouched scan and pin tokens; this terminal state requires reset.
    BusFailed {
        _scan: PendingScan<'d>,
        _sda: GPIO21<'d>,
        _scl: GPIO22<'d>,
    },
}

pub struct Inkplate5V2<'d> {
    owned: Option<Owned<'d>>,
}

fn now_ms() -> u64 {
    Instant::now().duration_since_epoch().as_millis()
}

impl<'d> Inkplate5V2<'d> {
    /// Inert constructor. Does not access GPIO, I2C, I2S or panel power.
    pub fn new(resources: BoardResources<'d>) -> Self {
        Self {
            owned: Some(Owned::Pending(resources)),
        }
    }

    /// Initialize I2C first, then inspect/contain retained power and verify
    /// standby before configuring detached scan pads. Never requests HV.
    /// On failure the board retains its resources and cannot refresh.
    pub fn initialize(&mut self) -> Result<(), BoardInitError> {
        match self.owned.as_ref() {
            Some(Owned::Pending(resources)) => resources
                .validate()
                .map_err(|error| BoardInitError(InitCause::Capacity(error)))?,
            _ => return Err(BoardInitError(InitCause::InvalidState)),
        }
        let Some(Owned::Pending(resources)) = self.owned.take() else {
            unreachable!("checked pending resources");
        };
        let (bus, scan) = transport::split(resources);
        let config = Config::default()
            .with_frequency(Rate::from_khz(400))
            .with_software_timeout(SoftwareTimeout::Transaction(Duration::from_millis(20)));
        let i2c = match I2c::new(bus.i2c, config) {
            Ok(i2c) => i2c.with_sda(bus.sda).with_scl(bus.scl),
            Err(error) => {
                self.owned = Some(Owned::BusFailed {
                    _scan: scan,
                    _sda: bus.sda,
                    _scl: bus.scl,
                });
                return Err(BoardInitError(InitCause::Bus(error)));
            }
        };
        self.owned = Some(Owned::Controller(Controller::new(i2c, ScanSlot::new(scan))));
        let Some(Owned::Controller(controller)) = self.owned.as_mut() else {
            unreachable!("stored controller");
        };
        controller
            .initialize(&mut Delay::new(), now_ms)
            .map_err(|error| BoardInitError(InitCause::Power(error)))
    }

    pub fn state(&self) -> BoardState {
        match self.owned.as_ref() {
            Some(Owned::Pending(_)) => BoardState::Uninitialized,
            Some(Owned::Controller(c)) if c.state() == State::Idle => BoardState::Idle,
            _ => BoardState::Faulted,
        }
    }

    /// The display borrows the entire board, including its shared bus.
    pub fn display(&mut self) -> Display<'_, 'd> {
        Display { board: self }
    }
}

pub struct Display<'a, 'd> {
    board: &'a mut Inkplate5V2<'d>,
}

impl<'d> Display<'_, 'd> {
    /// Blocking full refresh; returns success only after checked shutdown.
    /// Calling this method explicitly authorizes panel power-up. Applications
    /// must first validate the board and supply an appropriate watchdog policy.
    pub fn refresh(&mut self, frame: Frame<'_>) -> Result<(), RefreshFailure> {
        #[cfg(feature = "explicit-frame-demo")]
        if self.board.state() != BoardState::Uninitialized {
            return Err(RefreshFailure(RefreshCause::DetachedExperiment));
        }
        let Some(Owned::Controller(controller)) = self.board.owned.as_mut() else {
            return Err(RefreshFailure(RefreshCause::NotInitialized));
        };
        controller
            .refresh(frame, &mut Delay::new(), now_ms)
            .map_err(|error| RefreshFailure(RefreshCause::Refresh(error)))
    }

    /// Demo-only frame-boundary timing. Same blocking refresh and cleanup,
    /// with diagnostic timestamps only; no application callback while live.
    /// Returns statistics only after verified digital shutdown.
    #[cfg(feature = "demo")]
    pub fn refresh_profiled(
        &mut self,
        frame: Frame<'_>,
    ) -> Result<crate::RefreshProfile, RefreshFailure> {
        #[cfg(feature = "explicit-frame-demo")]
        if self.board.state() != BoardState::Uninitialized {
            return Err(RefreshFailure(RefreshCause::DetachedExperiment));
        }
        let Some(Owned::Controller(controller)) = self.board.owned.as_mut() else {
            return Err(RefreshFailure(RefreshCause::NotInitialized));
        };
        let mut profile = crate::power::lifecycle::refresh::ProfileCollector::new();
        controller
            .refresh_observed(frame, &mut Delay::new(), now_ms, |event| {
                profile.record(event, Instant::now().duration_since_epoch().as_micros());
            })
            .map_err(|error| RefreshFailure(RefreshCause::Refresh(error)))?;
        Ok(profile.finish())
    }

    /// Routed logic-only check for the powered explicit engine. Enables only
    /// the 3.3 V logic supply and clock gate, routes the twelve explicit word
    /// lanes, and checks idle, pre-roll, verified CKV handover, a full LUT4
    /// image frame and a second pre-roll. Bias, OE, GMODE and SPV stay
    /// inactive; every outcome is terminal Faulted with checked cleanup.
    #[cfg(feature = "explicit-optical-demo")]
    pub fn explicit_logic_check(
        &mut self,
        frame: Frame<'_>,
    ) -> Result<crate::ExplicitLogicReport, ExplicitLogicFailure> {
        let Some(Owned::Controller(controller)) = self.board.owned.as_mut() else {
            return Err(ExplicitLogicFailure(None));
        };
        controller
            .explicit_logic_check(frame, &mut Delay::new(), now_ms)
            .map_err(|error| ExplicitLogicFailure(Some(error)))
    }

    /// Powered explicit 16-bit grayscale refresh. Uses the existing power
    /// supervisor, checked SPV vertical start, per-frame rail checks and
    /// verified shutdown. The session DMA storage is released only after
    /// verified shutdown and confirmed stop/detach, returning the board to
    /// Idle for another explicit refresh; a fault remains Faulted.
    #[cfg(feature = "explicit-optical-demo")]
    pub fn refresh_explicit_profiled(
        &mut self,
        frame: Frame<'_>,
    ) -> Result<crate::ExplicitRefreshReport, ExplicitRefreshFailure> {
        let Some(Owned::Controller(controller)) = self.board.owned.as_mut() else {
            return Err(ExplicitRefreshFailure(None));
        };
        let mut profile = crate::power::lifecycle::refresh::ProfileCollector::new();
        let cycle = controller
            .refresh_explicit_observed(
                frame,
                &mut Delay::new(),
                now_ms,
                || Instant::now().duration_since_epoch().as_micros(),
                |event| {
                    profile.record(event, Instant::now().duration_since_epoch().as_micros());
                },
            )
            .map_err(|error| ExplicitRefreshFailure(Some(error)))?;
        Ok(crate::ExplicitRefreshReport {
            profile: profile.finish(),
            cycle,
        })
    }

    /// Diagnostic encoded refresh; same power lifecycle and fixed waveform.
    #[cfg(feature = "encoded-demo")]
    pub fn refresh_encoded_profiled(
        &mut self,
        frame: crate::encoded::EncodedFrame<'_>,
    ) -> Result<crate::RefreshProfile, RefreshFailure> {
        #[cfg(feature = "explicit-frame-demo")]
        if self.board.state() != BoardState::Uninitialized {
            return Err(RefreshFailure(RefreshCause::DetachedExperiment));
        }
        let Some(Owned::Controller(controller)) = self.board.owned.as_mut() else {
            return Err(RefreshFailure(RefreshCause::NotInitialized));
        };
        let mut profile = crate::power::lifecycle::refresh::ProfileCollector::new();
        controller
            .refresh_encoded_observed(frame, &mut Delay::new(), now_ms, |event| {
                profile.record(event, Instant::now().duration_since_epoch().as_micros());
            })
            .map_err(|error| RefreshFailure(RefreshCause::Refresh(error)))?;
        Ok(profile.finish())
    }

    /// Demo-only fixed logic test. Does not request bias or enable OE.
    /// Success is digital evidence, not physical pad-timing verification.
    #[cfg(feature = "demo")]
    pub fn logic_check(
        &mut self,
        counters: &mut crate::PadCounters<'d>,
    ) -> Result<crate::LogicCheckReport, LogicCheckFailure> {
        if cfg!(feature = "explicit-frame-demo") {
            return Err(LogicCheckFailure(None));
        }
        let Some(Owned::Controller(controller)) = self.board.owned.as_mut() else {
            return Err(LogicCheckFailure(None));
        };
        let result = controller.logic_check(counters, &mut Delay::new(), now_ms);
        counters.disconnect();
        result.map_err(|error| LogicCheckFailure(Some(error)))
    }

    /// Demo-only bounded timing characterization; cannot arm a refresh.
    /// Success means verified digital shutdown, not timing acceptance.
    #[cfg(feature = "demo")]
    pub fn timing_check(
        &mut self,
        counters: &mut crate::PadCounters<'d>,
    ) -> Result<crate::TimingReport, LogicCheckFailure> {
        if cfg!(feature = "explicit-frame-demo") {
            return Err(LogicCheckFailure(None));
        }
        let Some(Owned::Controller(controller)) = self.board.owned.as_mut() else {
            return Err(LogicCheckFailure(None));
        };
        let result = controller.timing_check(counters, &mut Delay::new(), now_ms);
        counters.disconnect();
        result.map_err(|error| LogicCheckFailure(Some(error)))
    }

    /// Logic-only explicit uniform chain qualification. One-shot: every
    /// outcome leaves the board Faulted and requires reset. Never requests
    /// bias, OE, GMODE or SPV; requires explicit operator arming first.
    #[cfg(all(feature = "explicit-uniform-logic", target_arch = "xtensa"))]
    pub fn uniform_logic(
        &mut self,
        rows: usize,
        counters: &mut crate::PadCounters<'d>,
    ) -> Result<crate::UniformLogicReport, UniformLogicFailure> {
        let Some(Owned::Controller(controller)) = self.board.owned.as_mut() else {
            return Err(UniformLogicFailure(None));
        };
        let result = controller.uniform_logic(rows, counters, &mut Delay::new(), now_ms);
        counters.disconnect();
        result.map_err(|error| UniformLogicFailure(Some(error)))
    }

    /// One-shot logic-only comparison using two 0xaa rows with distinct or shared storage.
    #[cfg(all(feature = "explicit-uniform-logic", target_arch = "xtensa"))]
    #[doc(hidden)]
    pub fn uniform_pair_control(
        &mut self,
        repeat_address: bool,
        counters: &mut crate::PadCounters<'d>,
    ) -> Result<crate::UniformLogicReport, UniformLogicFailure> {
        let Some(Owned::Controller(controller)) = self.board.owned.as_mut() else {
            return Err(UniformLogicFailure(None));
        };
        use crate::explicit_frame::uniform::UniformPlan;
        let plan = if repeat_address {
            UniformPlan::TwoRepeated
        } else {
            UniformPlan::TwoUniform
        };
        let result = controller.run_uniform_plan(Ok(plan), counters, &mut Delay::new(), now_ms);
        counters.disconnect();
        result.map_err(|error| UniformLogicFailure(Some(error)))
    }

    /// Bounded logic-only session of 720-row chains (2, 8 or 49 frames).
    /// One-shot: every outcome leaves Faulted; never requests bias or OE.
    #[cfg(all(feature = "explicit-uniform-logic", target_arch = "xtensa"))]
    #[doc(hidden)]
    pub fn uniform_session(
        &mut self,
        chains: usize,
        counters: &mut crate::PadCounters<'d>,
    ) -> Result<crate::UniformSessionReport, UniformLogicFailure> {
        let Some(Owned::Controller(controller)) = self.board.owned.as_mut() else {
            return Err(UniformLogicFailure(None));
        };
        let result = controller.uniform_session(chains, counters, &mut Delay::new(), now_ms);
        counters.disconnect();
        result.map_err(|error| UniformLogicFailure(Some(error)))
    }

    /// Explicitly authorized demo-only bias ramp and immediate shutdown.
    /// OE stays low, no rows or frame clocks are sent, and success is
    /// digital evidence only. Never call before staged logic validation.
    #[cfg(feature = "demo")]
    pub fn bias_check(&mut self) -> Result<(), BiasCheckFailure> {
        if cfg!(feature = "explicit-frame-demo") {
            return Err(BiasCheckFailure(None));
        }
        let Some(Owned::Controller(controller)) = self.board.owned.as_mut() else {
            return Err(BiasCheckFailure(None));
        };
        controller
            .bias_check(&mut Delay::new(), now_ms)
            .map_err(|error| BiasCheckFailure(Some(error)))
    }

    /// Demo-only row timings, available only after a successful shutdown.
    #[cfg(feature = "transport-profile")]
    pub fn transport_breakdown(&self) -> Option<crate::TransportBreakdown> {
        let Some(Owned::Controller(controller)) = self.board.owned.as_ref() else {
            return None;
        };
        controller.transport_breakdown()
    }

    /// Attempt containment; success never clears the fault or rearms.
    /// Returns None when no I2C controller could be constructed.
    pub fn recover(&mut self) -> Option<RecoveryOutcome> {
        let Some(Owned::Controller(controller)) = self.board.owned.as_mut() else {
            return None;
        };
        Some(RecoveryOutcome {
            result: controller.recover(&mut Delay::new(), now_ms),
        })
    }
}

#[cfg(feature = "explicit-frame-demo")]
#[derive(Debug)]
#[allow(dead_code)]
pub struct ExplicitFrameFailure(Option<crate::power::lifecycle::ExplicitError<Error, ScanError>>);

#[cfg(all(feature = "explicit-uniform-logic", target_arch = "xtensa"))]
#[derive(Debug)]
#[allow(dead_code)]
pub struct UniformLogicFailure(Option<crate::power::lifecycle::uniform::Error<Error, ScanError>>);

#[cfg(feature = "explicit-frame-demo")]
impl Display<'_, '_> {
    /// Detached-only one-shot chain benchmark; no panel power or GPIO
    /// routing. Success and failure both require reset before another run.
    pub fn detached_explicit_frames(
        &mut self,
        frame: Frame<'static>,
        stream: Option<crate::StreamRequest<'_, '_>>,
    ) -> Result<&'static crate::ExplicitFrameReport, ExplicitFrameFailure> {
        let Some(Owned::Controller(controller)) = self.board.owned.as_mut() else {
            return Err(ExplicitFrameFailure(None));
        };
        controller
            .detached_explicit_frames(frame, stream, &mut Delay::new(), now_ms)
            .map_err(|error| ExplicitFrameFailure(Some(error)))
    }
}
