// SPDX-License-Identifier: Apache-2.0

//! Target board API; owns all display resources even after a failed operation.

use crate::{
    BoardResources, Frame, PgoodInterruptResources, PsramProfile, VerifiedPsramProfile,
    power::{
        lifecycle::{Cleanup, Controller, InitError, OperationError, State, refresh::RefreshError},
        supervision::SelectedSupervision,
        supervision_irq::TargetIrqLine,
    },
    transport::{self, PendingScan, ScanError, ScanSlot},
};

#[cfg(feature = "diagnostics")]
use crate::power::lifecycle::{
    optical::{ExplicitLogicError, ExplicitPgoodFixtureError},
    refresh::ProfileCollector,
};

#[cfg(feature = "compact-native16")]
use crate::explicit_frame::cadence::{ReducedFillerReport, ReducedFillerTarget};
#[cfg(all(feature = "compact-native16", target_arch = "xtensa"))]
use crate::power::lifecycle::native16::{Native16Error, Native16LogicError};
use esp_hal::{
    Blocking,
    delay::Delay,
    i2c::master::{Config, ConfigError, Error, I2c, SoftwareTimeout},
    peripherals::{GPIO21, GPIO22},
    time::{Duration, Instant, Rate},
};

type PowerController<'d> = Controller<I2c<'d, Blocking>, ScanSlot<'d>, TargetIrqLine<'d>>;

pub(crate) type BoardI2c<'d> = I2c<'d, Blocking>;
pub(crate) type BoardScan<'d> = ScanSlot<'d>;
pub(crate) type BoardLine<'d> = TargetIrqLine<'d>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum BoardState {
    Uninitialized,
    Idle,
    Faulted,
}

#[derive(Debug)]
#[allow(dead_code)]
enum InitCause {
    InvalidState,
    IrqRequired,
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

#[cfg(feature = "diagnostics")]
#[derive(Debug)]
#[allow(dead_code)]
pub struct ExplicitRefreshFailure(Option<RefreshError<Error, ScanError>>);

#[cfg(feature = "diagnostics")]
#[derive(Debug)]
#[allow(dead_code)]
pub struct ExplicitLogicFailure(Option<ExplicitLogicError<Error, ScanError>>);

#[cfg(feature = "diagnostics")]
impl ExplicitLogicFailure {
    /// Only the injected first-block producer deadline plus a fail-closed
    /// shutdown or verified cleanup satisfies the logic-only deadline fixture.
    /// A post-launch abort retains pending DMA ownership; DmaUnconfirmed is
    /// the expected fail-closed transport result and is never treated as a
    /// verified stop. Preserve the full error.
    pub fn deadline_fixture_verified(&self) -> bool {
        matches!(
            self.0.as_ref(),
            Some(ExplicitLogicError::Transport { primary, cleanup })
                if primary.is_expected_deadline_fixture()
                    && cleanup.shutdown_verified()
                    && (cleanup.transport.is_ok()
                        || matches!(
                            &cleanup.transport,
                            Err(error) if error.is_expected_deadline_pending_stop()
                        ))
        )
    }
}

#[cfg(feature = "diagnostics")]
#[derive(Debug)]
#[allow(dead_code)]
pub struct ExplicitPgoodFixtureFailure(Option<ExplicitPgoodFixtureError<Error, ScanError>>);

#[cfg(all(feature = "compact-native16", target_arch = "xtensa"))]
#[derive(Debug)]
#[allow(dead_code)]
pub struct Native16Failure(Option<Native16Error<Error, ScanError>>);

#[cfg(all(feature = "compact-native16", target_arch = "xtensa"))]
#[derive(Debug)]
#[allow(dead_code)]
pub struct Native16LogicFailure(Option<Native16LogicError<Error, ScanError>>);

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

enum Owned<'d> {
    Pending {
        resources: BoardResources<'d>,
        profile: PsramProfile,
    },
    Controller(PowerController<'d>),
    // I2c::new consumes its peripheral token even on ConfigError. Retain
    // untouched scan and pin tokens; this terminal state requires reset.
    BusFailed {
        _scan: PendingScan<'d>,
        _sda: GPIO21<'d>,
        _scl: GPIO22<'d>,
        _pgood: Option<PgoodInterruptResources<'d>>,
    },
}

#[derive(Clone, Copy)]
enum ScanSelection {
    Explicit,
    #[cfg(all(feature = "compact-native16", target_arch = "xtensa"))]
    Native(crate::native16::NativeClock),
}

pub struct Inkplate5V2<'d> {
    owned: Option<Owned<'d>>,
}

fn now_ms() -> u64 {
    Instant::now().duration_since_epoch().as_millis()
}

#[cfg(feature = "diagnostics")]
fn now_us() -> u64 {
    Instant::now().duration_since_epoch().as_micros()
}

impl<'d> Inkplate5V2<'d> {
    /// Legacy inert constructor retaining the verified 40 MHz Normal PSRAM
    /// timing schedule (1911 us blocks / 2120 us slots). Existing callers
    /// initialized with 40 MHz PSRAM do not silently acquire the faster
    /// cadence. New applications should use [`Self::new_with_profile`] with
    /// a `VerifiedPsramProfile` obtained after `Psram::new`; the BSP default
    /// profile is `PsramProfile::Normal80MHz`.
    pub fn new(resources: BoardResources<'d>) -> Self {
        Self {
            owned: Some(Owned::Pending {
                resources,
                profile: PsramProfile::Normal40MHz,
            }),
        }
    }

    /// Inert constructor for a verified startup PSRAM profile. Select once
    /// before initialization; the profile never changes under bias or at
    /// runtime. `VerifiedPsramProfile` can only be produced by
    /// `PsramProfile::verify` after the application calls `Psram::new`.
    pub fn new_with_profile(resources: BoardResources<'d>, verified: VerifiedPsramProfile) -> Self {
        Self {
            owned: Some(Owned::Pending {
                resources,
                profile: verified.profile(),
            }),
        }
    }

    /// Initialize I2C first, then inspect/contain retained power and verify
    /// standby before configuring detached scan pads. Never requests HV.
    /// On failure the board retains its resources and cannot refresh.
    ///
    /// Supplying the optional PGOOD IRQ resources selects the verified
    /// startup -> cached-SPV/IRQ-supervised scan -> verified-shutdown normal
    /// path; omitting them selects the validated polled path. Selection is
    /// fixed before any power-up and never switches under bias.
    pub fn initialize(&mut self) -> Result<(), BoardInitError> {
        self.initialize_with_selection(false, ScanSelection::Explicit)
    }

    /// Diagnostics-only comparison selection for the archived IRQ-shadow
    /// control. Normal applications must use [`Self::initialize`], which
    /// selects the supported simple IRQ policy when tokens are supplied.
    #[cfg(feature = "diagnostics")]
    pub fn initialize_shadow_irq(&mut self) -> Result<(), BoardInitError> {
        self.initialize_with_selection(true, ScanSelection::Explicit)
    }

    #[cfg(all(feature = "compact-native16", target_arch = "xtensa"))]
    #[doc(hidden)]
    pub fn initialize_native_clock(
        &mut self,
        clock: crate::native16::NativeClock,
    ) -> Result<(), BoardInitError> {
        self.initialize_with_selection(false, ScanSelection::Native(clock))
    }

    fn initialize_with_selection(
        &mut self,
        shadow_irq: bool,
        selection: ScanSelection,
    ) -> Result<(), BoardInitError> {
        if !matches!(self.owned.as_ref(), Some(Owned::Pending { .. })) {
            return Err(BoardInitError(InitCause::InvalidState));
        }
        if shadow_irq
            && matches!(
                self.owned.as_ref(),
                Some(Owned::Pending { resources, .. }) if resources.pgood_interrupt.is_none()
            )
        {
            return Err(BoardInitError(InitCause::IrqRequired));
        }
        let Some(Owned::Pending { resources, profile }) = self.owned.take() else {
            unreachable!("checked pending resources");
        };
        let (bus, scan) = transport::split(resources, profile.image_schedule());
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
                    _pgood: bus.pgood_interrupt,
                });
                return Err(BoardInitError(InitCause::Bus(error)));
            }
        };
        // Select polled or the supported simple IRQ path once, before panel
        // power-up. The archived shadow path is diagnostics-only.
        let line = bus.pgood_interrupt.map(TargetIrqLine::new);
        let supervision = if shadow_irq {
            match line {
                Some(line) => SelectedSupervision::irq(line),
                None => unreachable!("IRQ tokens checked before initialization"),
            }
        } else {
            SelectedSupervision::from_optional_irq(line)
        };
        let scan = match selection {
            ScanSelection::Explicit => ScanSlot::new(scan),
            #[cfg(all(feature = "compact-native16", target_arch = "xtensa"))]
            ScanSelection::Native(clock) => ScanSlot::new_native_clock(scan, clock),
        };
        self.owned = Some(Owned::Controller(Controller::new_supervised(
            i2c,
            scan,
            supervision,
        )));
        let Some(Owned::Controller(controller)) = self.owned.as_mut() else {
            unreachable!("stored controller");
        };
        controller
            .initialize(&mut Delay::new(), now_ms)
            .map_err(|error| BoardInitError(InitCause::Power(error)))
    }

    pub fn state(&self) -> BoardState {
        match self.owned.as_ref() {
            Some(Owned::Pending { .. }) => BoardState::Uninitialized,
            Some(Owned::Controller(c)) if c.state() == State::Idle => BoardState::Idle,
            _ => BoardState::Faulted,
        }
    }

    /// The display borrows the entire board, including its shared bus.
    pub fn display(&mut self) -> Display<'_, 'd> {
        Display { board: self }
    }

    pub(crate) fn into_worker_controller(self) -> Result<PowerController<'d>, (BoardState, Self)> {
        let state = self.state();
        if state != BoardState::Idle {
            return Err((state, self));
        }
        let mut board = self;
        match board.owned.take() {
            Some(Owned::Controller(controller)) => Ok(controller),
            other => {
                board.owned = other;
                Err((state, board))
            }
        }
    }
}

pub struct Display<'a, 'd> {
    board: &'a mut Inkplate5V2<'d>,
}

impl<'d> Display<'_, 'd> {
    /// Blocking full grayscale refresh through the explicit 16-bit DMA engine.
    /// Returns success only after verified digital shutdown and a released
    /// session; the board is Idle and ready for another refresh. A failure
    /// retains primary and cleanup evidence, leaves the board Faulted, and
    /// never retries.
    ///
    /// Calling this method authorizes panel power-up. The application must
    /// supply an appropriate independent watchdog policy before calling it.
    pub fn refresh(&mut self, frame: Frame<'_>) -> Result<(), RefreshFailure> {
        let Some(Owned::Controller(controller)) = self.board.owned.as_mut() else {
            return Err(RefreshFailure(RefreshCause::NotInitialized));
        };
        controller
            .refresh_explicit_observed(
                frame,
                &mut Delay::new(),
                now_ms,
                || Instant::now().duration_since_epoch().as_micros(),
                |_| {},
            )
            .map(|_| ())
            .map_err(|error| RefreshFailure(RefreshCause::Refresh(error)))
    }

    /// Diagnostic profiled refresh (requires `diagnostics`). Same blocking
    /// lifecycle and verified shutdown as `refresh`; reports timing only after
    /// success. Consecutive calls are allowed while the board remains Idle.
    #[cfg(feature = "diagnostics")]
    pub fn refresh_profiled(
        &mut self,
        frame: Frame<'_>,
    ) -> Result<crate::ExplicitRefreshReport, ExplicitRefreshFailure> {
        let Some(Owned::Controller(controller)) = self.board.owned.as_mut() else {
            return Err(ExplicitRefreshFailure(None));
        };
        let mut profile = ProfileCollector::new();
        let cycle = controller
            .refresh_explicit_observed(frame, &mut Delay::new(), now_ms, now_us, |event| {
                profile.record(event, now_us())
            })
            .map_err(|error| ExplicitRefreshFailure(Some(error)))?;
        Ok(crate::ExplicitRefreshReport {
            profile: profile.finish(),
            cycle,
            supervision: controller.supervision_report(),
            transactions: controller.transactions_report(),
        })
    }

    /// Routed logic-only self-check for the explicit engine (requires
    /// `diagnostics`). Enables only logic and clock gate, never bias/OE/GMODE/
    /// SPV, and always ends Faulted with checked cleanup.
    #[cfg(feature = "diagnostics")]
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

    /// Diagnostics-only routed logic check with application-owned PCNT
    /// counters. Same logic-only lifecycle and terminal Faulted cleanup as
    /// `explicit_logic_check`; additionally validates exact per-block CL,
    /// SPH-low, LE and D0/D1 data-high counts against the encoded row stream.
    #[cfg(all(feature = "diagnostics", target_arch = "xtensa"))]
    pub fn explicit_logic_check_counted(
        &mut self,
        frame: Frame<'_>,
        counters: &mut crate::PadCounters<'_>,
    ) -> Result<crate::ExplicitLogicReport, ExplicitLogicFailure> {
        let Some(Owned::Controller(controller)) = self.board.owned.as_mut() else {
            return Err(ExplicitLogicFailure(None));
        };
        controller
            .explicit_logic_check_counted(frame, &mut Delay::new(), now_ms, counters)
            .map_err(|error| ExplicitLogicFailure(Some(error)))
    }

    /// Diagnostics-only panel-off repeated paced image transport. Repeats the
    /// production image phase cadence with APP running concurrently, calls
    /// `on_window` at verified window boundaries, aborts on first failure and
    /// always ends Faulted with checked cleanup. Never enables bias/OE/GMODE/
    /// SPV. The caller must only supply a reporting/feed callback for
    /// panel-off checks.
    #[cfg(feature = "diagnostics")]
    pub fn explicit_paced_transport(
        &mut self,
        frame: Frame<'_>,
        duration_ms: u64,
        window_ms: u64,
        on_phase: &mut dyn FnMut(crate::PacedPhaseSample),
        on_window: &mut dyn FnMut() -> bool,
    ) -> Result<crate::ExplicitPacedReport, ExplicitLogicFailure> {
        let Some(Owned::Controller(controller)) = self.board.owned.as_mut() else {
            return Err(ExplicitLogicFailure(None));
        };
        controller
            .explicit_paced_transport(
                frame,
                &mut Delay::new(),
                now_ms,
                now_us,
                duration_ms.saturating_mul(1_000),
                window_ms.saturating_mul(1_000),
                on_phase,
                on_window,
            )
            .map_err(|error| ExplicitLogicFailure(Some(error)))
    }

    /// Diagnostics-only panel-off producer timing breakdown. Runs the
    /// explicit row producer sequentially without cadence starts or the
    /// production producer guard; always ends Faulted with checked cleanup.
    #[cfg(feature = "diagnostics")]
    pub fn producer_profile(
        &mut self,
        frame: Frame<'_>,
        pairs: u16,
        on_sample: &mut dyn FnMut(crate::explicit_frame::ProducerProfileSample),
    ) -> Result<u32, ExplicitLogicFailure> {
        let Some(Owned::Controller(controller)) = self.board.owned.as_mut() else {
            return Err(ExplicitLogicFailure(None));
        };
        controller
            .explicit_producer_profile(frame, &mut Delay::new(), now_ms, pairs, on_sample)
            .map_err(|error| ExplicitLogicFailure(Some(error)))
    }

    /// Inject a 2.5 ms delay at the first image block's post-launch
    /// checkpoint, with bias/OE/GMODE/SPV off. The selected producer guard
    /// must reject it and the existing lifecycle must verify cleanup.
    /// Terminal Faulted; no automatic retry. An Ok result is a test failure.
    #[cfg(feature = "diagnostics")]
    pub fn explicit_deadline_fixture(
        &mut self,
        frame: Frame<'_>,
    ) -> Result<crate::ExplicitLogicReport, ExplicitLogicFailure> {
        let Some(Owned::Controller(controller)) = self.board.owned.as_mut() else {
            return Err(ExplicitLogicFailure(None));
        };
        let mut checkpoints = 0u8;
        let mut inject = || {
            checkpoints = checkpoints.saturating_add(1);
            // The first checkpoint precedes the first link launch; the
            // second is immediately after launch, before producer checking.
            if checkpoints == 2 {
                Delay::new().delay_micros(2_500);
            }
            false
        };
        controller
            .explicit_logic_check_with_checkpoint(frame, &mut Delay::new(), now_ms, &mut inject)
            .map_err(|error| ExplicitLogicFailure(Some(error)))
    }

    /// Safe panel-off P1.7 fixture and logic-only transport-abort check
    /// (requires `diagnostics`). Never enables panel bias, OE, GMODE or SPV;
    /// always ends Faulted with checked cleanup and restoration evidence.
    #[cfg(feature = "diagnostics")]
    pub fn explicit_pgood_fixture(
        &mut self,
        frame: Frame<'_>,
    ) -> Result<crate::PgoodFixtureReport, ExplicitPgoodFixtureFailure> {
        let Some(Owned::Controller(controller)) = self.board.owned.as_mut() else {
            return Err(ExplicitPgoodFixtureFailure(None));
        };
        controller
            .explicit_pgood_fixture(frame, &mut Delay::new(), now_ms, now_us)
            .map_err(|error| ExplicitPgoodFixtureFailure(Some(error)))
    }

    #[cfg(all(feature = "compact-native16", target_arch = "xtensa"))]
    #[doc(hidden)]
    pub fn native16_detached_benchmark(
        &mut self,
        frame: Frame<'_>,
        on_case: &mut dyn FnMut(crate::native16::NativeRowCaseReport),
    ) -> Result<(), Native16Failure> {
        let Some(Owned::Controller(controller)) = self.board.owned.as_mut() else {
            return Err(Native16Failure(None));
        };
        controller
            .native16_detached_benchmark(frame, &mut Delay::new(), now_ms, on_case)
            .map_err(|error| Native16Failure(Some(error)))
    }

    #[cfg(all(feature = "compact-native16", target_arch = "xtensa"))]
    #[doc(hidden)]
    pub fn native16_logic_check(
        &mut self,
        frame: Frame<'_>,
        stage: crate::native16::NativeLogicStage,
        probe: &mut crate::compact_experiment::NativePadCounters<'d>,
    ) -> Result<crate::native16::NativeLogicReport, Native16LogicFailure> {
        let Some(Owned::Controller(controller)) = self.board.owned.as_mut() else {
            return Err(Native16LogicFailure(None));
        };
        controller
            .native16_logic_check(frame, stage, probe, &mut Delay::new(), now_ms)
            .map_err(|error| Native16LogicFailure(Some(error)))
    }

    #[cfg(feature = "compact-native16")]
    #[doc(hidden)]
    pub fn explicit_reduced_filler(
        &mut self,
        frame: Frame<'_>,
        target: ReducedFillerTarget,
    ) -> Result<ReducedFillerReport, ExplicitLogicFailure> {
        let Some(Owned::Controller(controller)) = self.board.owned.as_mut() else {
            return Err(ExplicitLogicFailure(None));
        };
        controller
            .explicit_reduced_filler_check(frame, target, &mut Delay::new(), now_ms)
            .map_err(|error| ExplicitLogicFailure(Some(error)))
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

// Preserve complete nested primary and cleanup Debug evidence. These cold-path
// adapters do not introduce a logger or log during recovery.
#[cfg(feature = "defmt")]
macro_rules! format_debug {
    ($($ty:ty),+ $(,)?) => {
        $(
            impl defmt::Format for $ty {
                fn format(&self, f: defmt::Formatter<'_>) {
                    defmt::write!(f, "{}", defmt::Debug2Format(self));
                }
            }
        )+
    };
}

#[cfg(feature = "defmt")]
format_debug!(BoardInitError, RefreshFailure, RecoveryOutcome);

#[cfg(all(feature = "defmt", feature = "diagnostics"))]
format_debug!(
    ExplicitRefreshFailure,
    ExplicitLogicFailure,
    ExplicitPgoodFixtureFailure,
);
