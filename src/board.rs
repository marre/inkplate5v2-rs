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
    Refresh(RefreshError<Error, ScanError>),
}

/// A failed refresh never authorizes a retry. Debug output includes the
/// failed frame and cleanup evidence where applicable.
#[derive(Debug)]
#[allow(dead_code)]
pub struct RefreshFailure(RefreshCause);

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

#[cfg(all(feature = "dma-panel-timing", feature = "encoded-demo"))]
#[derive(Debug)]
#[allow(dead_code)]
pub struct TimingDmaFailure(Option<crate::power::lifecycle::DetachedTimingError<Error>>);

#[cfg(feature = "pgood-experiment")]
#[derive(Debug)]
#[allow(dead_code)]
pub struct PgoodCheckFailure(Option<crate::power::lifecycle::pgood_probe::Error<Error, ScanError>>);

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

    /// Diagnostic encoded refresh; same power lifecycle and fixed waveform.
    #[cfg(feature = "encoded-demo")]
    pub fn refresh_encoded_profiled(
        &mut self,
        frame: crate::encoded::EncodedFrame<'_>,
    ) -> Result<crate::RefreshProfile, RefreshFailure> {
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

    /// One-shot detached DMA/CPU overlap characterization. The two
    /// static buffers are consumed and retained by the transport; this
    /// experiment never authorizes panel output or another refresh.
    #[cfg(all(feature = "dma-panel-timing", feature = "encoded-demo"))]
    #[doc(hidden)]
    pub fn benchmark_timing_dma(
        &mut self,
        frame: Frame<'_>,
        scratch: &mut [u8],
        buffers: [esp_hal::dma::DmaTxBuf; 2],
    ) -> Result<crate::DmaTimingReport, TimingDmaFailure> {
        let Some(Owned::Controller(controller)) = self.board.owned.as_mut() else {
            return Err(TimingDmaFailure(None));
        };
        controller
            .benchmark_timing_dma(frame, scratch, buffers, &mut Delay::new(), now_ms)
            .map_err(|error| TimingDmaFailure(Some(error)))
    }

    /// Explicitly armed, terminal bias-only shadow experiment. No OE,
    /// scan or changed production monitoring policy. Owns the demo's
    /// otherwise-unused GPIO interrupt dispatcher and GPIO34.
    #[cfg(feature = "pgood-experiment")]
    #[doc(hidden)]
    pub fn pgood_check(
        &mut self,
        io: esp_hal::peripherals::IO_MUX<'static>,
        int: esp_hal::peripherals::GPIO34<'static>,
    ) -> Result<crate::PgoodReport, PgoodCheckFailure> {
        let Some(Owned::Controller(controller)) = self.board.owned.as_mut() else {
            return Err(PgoodCheckFailure(None));
        };
        controller
            .pgood_check(io, int, &mut Delay::new(), now_ms)
            .map_err(|error| PgoodCheckFailure(Some(error)))
    }

    /// Terminal logic-only probe. No frame, bias or OE authorization.
    #[cfg(feature = "native16-probe")]
    #[doc(hidden)]
    pub fn native_check(
        &mut self,
        counters: &mut crate::PadCounters<'d>,
        buffers: [esp_hal::dma::DmaTxBuf; 2],
    ) -> Result<crate::TimingSample, LogicCheckFailure> {
        let Some(Owned::Controller(controller)) = self.board.owned.as_mut() else {
            return Err(LogicCheckFailure(None));
        };
        let result = controller.native_check(counters, buffers, &mut Delay::new(), now_ms);
        counters.disconnect();
        result.map_err(|error| LogicCheckFailure(Some(error)))
    }

    /// Terminal logic-only multi-row probe. No frame, bias or OE authorization.
    #[cfg(feature = "native16-probe")]
    #[doc(hidden)]
    pub fn native_rows_check(
        &mut self,
        counters: &mut crate::PadCounters<'d>,
        buffers: [esp_hal::dma::DmaTxBuf; 2],
        plan: crate::NativeRowsPlan,
    ) -> Result<crate::NativeRowsReport, LogicCheckFailure> {
        self.native_rows_check_strategy(
            counters,
            buffers,
            plan,
            crate::NativeRowsStrategy::Baseline,
        )
    }

    /// Experimental descriptor/reset strategy probe. Terminal logic-only;
    /// no frame, bias or OE authorization.
    #[cfg(feature = "native16-probe")]
    #[doc(hidden)]
    pub fn native_rows_check_strategy(
        &mut self,
        counters: &mut crate::PadCounters<'d>,
        buffers: [esp_hal::dma::DmaTxBuf; 2],
        plan: crate::NativeRowsPlan,
        strategy: crate::NativeRowsStrategy,
    ) -> Result<crate::NativeRowsReport, LogicCheckFailure> {
        let Some(Owned::Controller(controller)) = self.board.owned.as_mut() else {
            return Err(LogicCheckFailure(None));
        };
        let result = controller.native_rows_check_strategy(
            counters,
            buffers,
            crate::power::lifecycle::diagnostic::NativeSequence { plan, strategy },
            &mut Delay::new(),
            now_ms,
            || Instant::now().duration_since_epoch().as_micros(),
        );
        counters.disconnect();
        result.map_err(|error| LogicCheckFailure(Some(error)))
    }

    /// Demo-only fixed logic test. Does not request bias or enable OE.
    /// Success is digital evidence, not physical pad-timing verification.
    #[cfg(feature = "demo")]
    pub fn logic_check(
        &mut self,
        counters: &mut crate::PadCounters<'d>,
    ) -> Result<crate::LogicCheckReport, LogicCheckFailure> {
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
        let Some(Owned::Controller(controller)) = self.board.owned.as_mut() else {
            return Err(LogicCheckFailure(None));
        };
        let result = controller.timing_check(counters, &mut Delay::new(), now_ms);
        counters.disconnect();
        result.map_err(|error| LogicCheckFailure(Some(error)))
    }

    /// Explicitly authorized demo-only bias ramp and immediate shutdown.
    /// OE stays low, no rows or frame clocks are sent, and success is
    /// digital evidence only. Never call before staged logic validation.
    #[cfg(feature = "demo")]
    pub fn bias_check(&mut self) -> Result<(), BiasCheckFailure> {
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
