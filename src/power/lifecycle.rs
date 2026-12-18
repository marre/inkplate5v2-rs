// SPDX-License-Identifier: Apache-2.0

//! Internal ownership and sequencing boundary for power and scan control.
//! No target transport or public board constructor is provided here.

use super::{
    Control, LatchError, Observation, bias, cold_start, containment, deassert_latch, inspect,
    logic, recovery, standby,
};
use crate::frame_scan::{self, Event, Source};
use embedded_hal::{delay::DelayNs, i2c::I2c};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum State {
    Uninitialized,
    Idle,
    On,
    Faulted,
}

/// Internal contract, not an extensible public hardware abstraction.
/// Construction must leave direct pads detached and DMA stopped.
/// Establish powered idle levels only after verified logic activation.
/// Quiesce must attempt both DMA stop and pad detachment even on error.
pub(crate) trait ScanControl {
    type Error;

    /// Called only after verified standby, before any panel power-up.
    fn prepare(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }

    fn establish_idle(&mut self) -> Result<(), Self::Error>;
    fn quiesce(&mut self) -> Result<(), Self::Error>;
}

/// Only these scan operations are exposed at the frame boundary.
pub(crate) trait FrameScan: ScanControl {
    fn direct_step(&mut self, step: crate::timing::Step) -> Result<(), Self::Error>;
    fn send_row(&mut self, row: &[u8; crate::scanline::DMA_ROW_BYTES]) -> Result<(), Self::Error>;
    fn repeat_row(&mut self) -> Result<(), Self::Error>;
}

#[derive(Debug)]
pub(crate) enum FrameIoError<I, T> {
    Power(bias::Error<I>),
    Transport(T),
}

#[derive(Debug)]
pub(crate) enum SuppressError<I> {
    Inspect(I),
    Untrusted,
    Latch(LatchError<I>),
}

#[derive(Debug)]
pub(crate) struct Cleanup<I, T> {
    pub(crate) suppress: Result<(), SuppressError<I>>,
    pub(crate) transport: Result<(), T>,
    pub(crate) power: Result<recovery::RecoveryReport<I>, containment::StartError<I>>,
}

impl<I, T> Cleanup<I, T> {
    pub(crate) fn verified(&self) -> bool {
        self.suppress.is_ok()
            && self.transport.is_ok()
            && self
                .power
                .as_ref()
                .is_ok_and(recovery::RecoveryReport::digital_shutdown_verified)
    }
}

type RecoveryResult<I, T> = Result<Cleanup<I, T>, OperationError<I, T>>;

#[derive(Debug)]
pub(crate) enum InitError<I, T> {
    Scan(T),
    InvalidState(State),
    Inspect(I),
    RetainedPower(Result<recovery::RecoveryReport<I>, containment::StartError<I>>),
    Unreliable,
    Prepare(cold_start::Error<I>),
    Standby(standby::Error<I>),
    StandbyUnverified(standby::Report<I>),
}

#[derive(Debug)]
pub(crate) enum OperationError<I, T> {
    InvalidState(State),
    Logic(logic::EnableError<I>),
    Frame {
        primary: frame_scan::Error<FrameIoError<I, T>>,
        cleanup: Cleanup<I, T>,
    },
    Transport {
        primary: T,
        cleanup: Cleanup<I, T>,
    },
    Bias {
        primary: bias::Error<I>,
        cleanup: Cleanup<I, T>,
    },
    Shutdown(Cleanup<I, T>),
}

/// Keeps both resources even when initialization, activation or cleanup
/// fails. No resource-release method and no fallible hardware work in Drop.
pub(crate) struct Controller<I, T> {
    bus: I,
    scan: T,
    state: State,
}

impl<I: I2c, T: ScanControl> Controller<I, T> {
    /// Caller supplies a stopped, detached transport. Does not touch hardware.
    pub(crate) fn new(bus: I, scan: T) -> Self {
        Self {
            bus,
            scan,
            state: State::Uninitialized,
        }
    }

    pub(crate) fn state(&self) -> State {
        self.state
    }

    /// Retained active power is contained but never treated as a successful
    /// initialization. Untrusted pin configuration is left untouched.
    pub(crate) fn initialize<D: DelayNs>(
        &mut self,
        delay: &mut D,
        now_ms: impl FnMut() -> u64,
    ) -> Result<(), InitError<I::Error, T::Error>> {
        if self.state != State::Uninitialized {
            return Err(InitError::InvalidState(self.state));
        }
        self.state = State::Faulted;
        match inspect(&mut self.bus)
            .map_err(InitError::Inspect)?
            .observation()
        {
            Observation::Unreliable => return Err(InitError::Unreliable),
            Observation::PossiblyActive => {
                return Err(InitError::RetainedPower(recovery::recover(
                    &mut self.bus,
                    delay,
                    now_ms,
                )));
            }
            Observation::InactiveCandidate => {}
        }
        cold_start::prepare(&mut self.bus).map_err(InitError::Prepare)?;
        let report = standby::verify(&mut self.bus, delay).map_err(InitError::Standby)?;
        if !report.digital_standby_verified() {
            return Err(InitError::StandbyUnverified(report));
        }
        self.scan.prepare().map_err(InitError::Scan)?;
        self.state = State::Idle;
        Ok(())
    }

    /// Establish direct idle and verified bias with OE still low. The
    /// caller must immediately proceed to checked output activation or
    /// cleanup. The controller remains fault-latched throughout the ramp.
    fn prepare_bias<D: DelayNs>(
        &mut self,
        delay: &mut D,
        mut now_ms: impl FnMut() -> u64,
    ) -> Result<(), OperationError<I::Error, T::Error>> {
        if self.state != State::Idle {
            return Err(OperationError::InvalidState(self.state));
        }
        self.state = State::Faulted;
        logic::enable_for_refresh(&mut self.bus, delay, &mut now_ms)
            .map_err(OperationError::Logic)?;
        if let Err(primary) = self.scan.establish_idle() {
            return Err(OperationError::Transport {
                primary,
                cleanup: self.cleanup(delay, now_ms),
            });
        }
        if let Err(primary) = bias::ramp(&mut self.bus, delay, &mut now_ms) {
            return Err(OperationError::Bias {
                primary,
                cleanup: self.cleanup(delay, now_ms),
            });
        }
        Ok(())
    }

    /// Start a complete powered scan cycle. The low-level logic activation
    /// already owns its cleanup on failure while the pads are detached.
    pub(crate) fn start<D: DelayNs>(
        &mut self,
        delay: &mut D,
        mut now_ms: impl FnMut() -> u64,
    ) -> Result<(), OperationError<I::Error, T::Error>> {
        self.prepare_bias(delay, &mut now_ms)?;
        if let Err(primary) = bias::enable_output(&mut self.bus) {
            return Err(OperationError::Bias {
                primary,
                cleanup: self.cleanup(delay, now_ms),
            });
        }
        self.state = State::On;
        Ok(())
    }

    /// Internal frame execution boundary. No mutable bus or scan access is
    /// exposed elsewhere. The future frame engine supplies the actual
    /// bounded transport operation here.
    pub(crate) fn frame<D: DelayNs>(
        &mut self,
        delay: &mut D,
        now_ms: impl FnMut() -> u64,
        send: impl FnOnce(&mut T) -> Result<(), T::Error>,
    ) -> Result<(), OperationError<I::Error, T::Error>> {
        if self.state != State::On {
            return Err(OperationError::InvalidState(self.state));
        }
        self.state = State::Faulted;
        if let Err(primary) = bias::verify_output(&mut self.bus) {
            return Err(OperationError::Bias {
                primary,
                cleanup: self.cleanup(delay, now_ms),
            });
        }
        if let Err(primary) = send(&mut self.scan) {
            return Err(OperationError::Transport {
                primary,
                cleanup: self.cleanup(delay, now_ms),
            });
        }
        self.state = State::On;
        Ok(())
    }

    /// Execute exactly one complete frame with the same shared I2C owner.
    /// No arbitrary application callback or raw power access is exposed.
    pub(crate) fn scan_frame<D: DelayNs>(
        &mut self,
        source: Source<'_>,
        delay: &mut D,
        mut now_ms: impl FnMut() -> u64,
        mut observe: impl FnMut(refresh::ProfileEvent),
    ) -> Result<(), OperationError<I::Error, T::Error>>
    where
        T: FrameScan,
    {
        if self.state != State::On {
            return Err(OperationError::InvalidState(self.state));
        }
        self.state = State::Faulted;
        if let Err(primary) = bias::verify_output(&mut self.bus) {
            return Err(OperationError::Bias {
                primary,
                cleanup: self.cleanup(delay, now_ms),
            });
        }
        observe(refresh::ProfileEvent::RailBeforeDone);
        let result = frame_scan::run(source, &mut now_ms, |event| match event {
            Event::Timing(crate::timing::Step::Spv(high)) => {
                observe(refresh::ProfileEvent::SpvStart);
                let result = bias::set_scan_spv(&mut self.bus, high).map_err(FrameIoError::Power);
                observe(refresh::ProfileEvent::SpvEnd);
                result
            }
            Event::Timing(step) => self.scan.direct_step(step).map_err(FrameIoError::Transport),
            Event::Row(row) => self.scan.send_row(row).map_err(FrameIoError::Transport),
            Event::RepeatRow => self.scan.repeat_row().map_err(FrameIoError::Transport),
            Event::RowsStart => {
                observe(refresh::ProfileEvent::RowsStart);
                Ok(())
            }
            Event::RowsEnd => {
                observe(refresh::ProfileEvent::RowsEnd);
                Ok(())
            }
        });
        if let Err(primary) = result {
            return Err(OperationError::Frame {
                primary,
                cleanup: self.cleanup(delay, now_ms),
            });
        }
        observe(refresh::ProfileEvent::BodyDone);
        if let Err(primary) = bias::verify_output(&mut self.bus) {
            return Err(OperationError::Bias {
                primary,
                cleanup: self.cleanup(delay, now_ms),
            });
        }
        self.state = State::On;
        observe(refresh::ProfileEvent::FrameDone);
        Ok(())
    }

    /// Normal shutdown can return to Idle only after all stages succeed.
    pub(crate) fn finish<D: DelayNs>(
        &mut self,
        delay: &mut D,
        now_ms: impl FnMut() -> u64,
    ) -> Result<(), OperationError<I::Error, T::Error>> {
        if self.state != State::On {
            return Err(OperationError::InvalidState(self.state));
        }
        let cleanup = self.cleanup(delay, now_ms);
        if !cleanup.verified() {
            return Err(OperationError::Shutdown(cleanup));
        }
        self.state = State::Idle;
        Ok(())
    }

    /// Recovery is explicit and never rearms a faulted controller.
    /// No blind writes on an uninitialized or unknown retained board.
    pub(crate) fn recover<D: DelayNs>(
        &mut self,
        delay: &mut D,
        now_ms: impl FnMut() -> u64,
    ) -> RecoveryResult<I::Error, T::Error> {
        if self.state != State::On && self.state != State::Faulted {
            return Err(OperationError::InvalidState(self.state));
        }
        // Only a known control configuration may be modified. The
        // recovery helper checks it independently before its own writes.
        Ok(self.cleanup(delay, now_ms))
    }

    fn cleanup<D: DelayNs>(
        &mut self,
        delay: &mut D,
        now_ms: impl FnMut() -> u64,
    ) -> Cleanup<I::Error, T::Error> {
        self.cleanup_with(delay, now_ms, ScanControl::quiesce)
    }

    fn cleanup_with<D: DelayNs>(
        &mut self,
        delay: &mut D,
        now_ms: impl FnMut() -> u64,
        quiesce: impl FnOnce(&mut T) -> Result<(), T::Error>,
    ) -> Cleanup<I::Error, T::Error> {
        self.state = State::Faulted;
        // Suppress OE/GMODE before changing direct pins. Retain all errors
        // and attempt later stages even if an earlier stage fails.
        let suppress = match inspect(&mut self.bus) {
            Ok(s)
                if s.observation() != Observation::Unreliable
                    && s.port0.direction & (super::DISPLAY0 | super::PGOOD) == super::PGOOD =>
            {
                deassert_latch(&mut self.bus, Control::QuiesceSignals).map_err(SuppressError::Latch)
            }
            Ok(_) => Err(SuppressError::Untrusted),
            Err(error) => Err(SuppressError::Inspect(error)),
        };
        // Skip any diagnostic handover if suppression is uncertain.
        let transport = if suppress.is_ok() {
            quiesce(&mut self.scan)
        } else {
            self.scan.quiesce()
        };
        let power = recovery::recover(&mut self.bus, delay, now_ms);
        Cleanup {
            suppress,
            transport,
            power,
        }
    }
}

#[cfg(all(feature = "transport-profile", target_arch = "xtensa"))]
impl<I: I2c> Controller<I, crate::transport::ScanSlot<'_>> {
    pub(crate) fn transport_breakdown(&self) -> Option<crate::TransportBreakdown> {
        if self.state != State::Idle {
            return None;
        }
        self.scan.transport_breakdown()
    }
}

pub(crate) mod refresh;

#[cfg(any(test, feature = "demo"))]
pub(crate) mod diagnostic;
#[cfg(any(test, feature = "explicit-optical-demo"))]
pub(crate) mod optical;
#[cfg(any(test, feature = "explicit-uniform-logic"))]
pub(crate) mod uniform;

#[cfg(test)]
mod tests;

#[cfg(all(feature = "explicit-frame-demo", target_arch = "xtensa"))]
#[derive(Debug)]
#[allow(dead_code)]
pub(crate) enum ExplicitError<I, T> {
    InvalidState,
    Preflight {
        observed: Result<bool, I>,
        cleanup: Cleanup<I, T>,
    },
    Transfer {
        primary: T,
        boundary_failure: Option<Result<bool, I>>,
        standby_after: Result<bool, I>,
        cleanup: Cleanup<I, T>,
    },
    Postflight {
        observed: Result<bool, I>,
        cleanup: Cleanup<I, T>,
    },
}

#[cfg(all(feature = "explicit-frame-demo", target_arch = "xtensa"))]
impl<I: I2c> Controller<I, crate::transport::ScanSlot<'_>> {
    pub(crate) fn detached_explicit_frames<D: DelayNs>(
        &mut self,
        frame: crate::Frame<'static>,
        stream: Option<crate::StreamRequest<'_, '_>>,
        delay: &mut D,
        now_ms: impl FnMut() -> u64,
    ) -> Result<
        &'static crate::ExplicitFrameReport,
        ExplicitError<I::Error, crate::transport::ScanError>,
    > {
        if self.state != State::Idle {
            return Err(ExplicitError::InvalidState);
        }
        self.state = State::Faulted;
        let before = inspect(&mut self.bus).map(|s| cold_start::prepared(&s));
        if !matches!(before, Ok(true)) {
            return Err(ExplicitError::Preflight {
                observed: before,
                cleanup: self.cleanup(delay, now_ms),
            });
        }
        let mut boundary_failure = None;
        let result = self.scan.detached_explicit_frames(frame, stream, || {
            let observed = inspect(&mut self.bus).map(|s| cold_start::prepared(&s));
            if matches!(observed, Ok(true)) {
                return true;
            }
            boundary_failure = Some(observed);
            false
        });
        let after = inspect(&mut self.bus).map(|s| cold_start::prepared(&s));
        match result {
            Err(primary) => Err(ExplicitError::Transfer {
                primary,
                boundary_failure,
                standby_after: after,
                cleanup: self.cleanup(delay, now_ms),
            }),
            Ok(report) if matches!(after, Ok(true)) => Ok(report),
            Ok(_) => Err(ExplicitError::Postflight {
                observed: after,
                cleanup: self.cleanup(delay, now_ms),
            }),
        }
    }
}
