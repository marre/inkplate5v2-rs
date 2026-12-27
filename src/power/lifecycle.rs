// SPDX-License-Identifier: Apache-2.0

//! Internal ownership and sequencing boundary for power and scan control.
//! No raw power or transport entry point is exposed here.

use super::{
    Control, Expander, LatchError, Observation, bias, cold_start, containment, deassert_latch,
    expander::SpvPlan,
    inspect, logic, recovery,
    resume::Step,
    standby,
    supervision::{
        DisarmReport, IrqLine, NoIrq, RestoreError, SelectedSupervision, SupervisionError,
    },
};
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
/// Quiesce must attempt both DMA stop and pad detachment even on error.
pub(crate) trait ScanControl {
    type Error;

    /// Called only after verified standby, before any panel power-up.
    fn prepare(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }

    fn quiesce(&mut self) -> Result<(), Self::Error>;
}

#[derive(Debug)]
pub(crate) enum SuppressError<I> {
    Inspect(I),
    Supervision(SupervisionError<I>),
    Untrusted,
    Latch(LatchError<I>),
}

#[derive(Debug)]
pub(crate) struct Cleanup<I, T> {
    pub(crate) suppress: Result<(), SuppressError<I>>,
    pub(crate) monitor: DisarmReport<I>,
    pub(crate) disarm_tx: u32,
    pub(crate) disarm_us: u64,
    pub(crate) transport: Result<(), T>,
    pub(crate) power: Result<recovery::RecoveryReport<I>, containment::StartError<I>>,
}

pub(crate) struct CleanupPrelude<I, T> {
    suppress: Result<(), SuppressError<I>>,
    monitor: DisarmReport<I>,
    disarm_tx: u32,
    disarm_us: u64,
    transport: Result<(), T>,
}

impl<I, T> CleanupPrelude<I, T> {
    pub(crate) fn finish(
        self,
        power: Result<recovery::RecoveryReport<I>, containment::StartError<I>>,
    ) -> Cleanup<I, T> {
        Cleanup {
            suppress: self.suppress,
            monitor: self.monitor,
            disarm_tx: self.disarm_tx,
            disarm_us: self.disarm_us,
            transport: self.transport,
            power,
        }
    }
}

impl<I, T> Cleanup<I, T> {
    pub(crate) fn shutdown_verified(&self) -> bool {
        self.suppress.is_ok()
            && self.monitor.restored()
            && self
                .power
                .as_ref()
                .is_ok_and(recovery::RecoveryReport::digital_shutdown_verified)
    }

    pub(crate) fn verified(&self) -> bool {
        self.shutdown_verified() && self.transport.is_ok()
    }
}

type RecoveryResult<I, T> = Result<Cleanup<I, T>, OperationError<I, T>>;
type RecoverStart<I, T> = (CleanupPrelude<I, T>, recovery::RecoveryMachine<I>);
type RecoverStartResult<Ie, Te> = Result<RecoverStart<Ie, Te>, OperationError<Ie, Te>>;
type RecoverStep<Ie> = Step<Result<recovery::RecoveryReport<Ie>, containment::StartError<Ie>>>;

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
    Transport {
        primary: T,
        cleanup: Cleanup<I, T>,
    },
    Bias {
        primary: bias::Error<I>,
        cleanup: Cleanup<I, T>,
    },
    Supervision {
        primary: SupervisionError<I>,
        cleanup: Cleanup<I, T>,
    },
    Shutdown(Cleanup<I, T>),
}

/// Keeps both resources even when initialization, activation or cleanup
/// fails. No resource-release method and no fallible hardware work in Drop.
pub(crate) struct Controller<I, T, L: IrqLine = NoIrq> {
    bus: Expander<I>,
    scan: T,
    supervision: SelectedSupervision<L>,
    spv_plan: Option<SpvPlan>,
    transactions: refresh::TransactionProfile,
    state: State,
}

impl<I: I2c, T: ScanControl, L: IrqLine> Controller<I, T, L> {
    /// Caller supplies a stopped, detached transport. Does not touch hardware.
    pub(crate) fn new(bus: I, scan: T) -> Self {
        Self {
            bus: Expander::new(bus),
            scan,
            supervision: SelectedSupervision::polled(),
            spv_plan: None,
            transactions: refresh::TransactionProfile::default(),
            state: State::Uninitialized,
        }
    }

    pub(crate) fn new_supervised(bus: I, scan: T, supervision: SelectedSupervision<L>) -> Self {
        Self {
            bus: Expander::new(bus),
            scan,
            supervision,
            spv_plan: None,
            transactions: refresh::TransactionProfile::default(),
            state: State::Uninitialized,
        }
    }

    pub(crate) fn state(&self) -> State {
        self.state
    }

    pub(crate) fn supervision_report(&self) -> super::supervision::SupervisionReport {
        self.supervision.metrics()
    }

    pub(crate) fn transactions_report(&self) -> refresh::TransactionProfile {
        self.transactions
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

    pub(crate) fn begin_recover(
        &mut self,
        now_us: impl FnMut() -> u64,
    ) -> RecoverStartResult<I::Error, T::Error> {
        if self.state != State::On && self.state != State::Faulted {
            return Err(OperationError::InvalidState(self.state));
        }
        Ok((self.begin_cleanup(now_us), recovery::RecoveryMachine::new()))
    }

    pub(crate) fn poll_recovery(
        &mut self,
        machine: &mut recovery::RecoveryMachine<I::Error>,
        now_ms: &mut impl FnMut() -> u64,
    ) -> RecoverStep<I::Error> {
        machine.poll(&mut self.bus, now_ms)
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
        let mut no_us = || 0u64;
        Ok(self.cleanup(delay, now_ms, &mut no_us))
    }

    fn cleanup<D: DelayNs>(
        &mut self,
        delay: &mut D,
        now_ms: impl FnMut() -> u64,
        now_us: impl FnMut() -> u64,
    ) -> Cleanup<I::Error, T::Error> {
        self.cleanup_with(delay, now_ms, now_us, ScanControl::quiesce)
    }

    fn cleanup_with<D: DelayNs>(
        &mut self,
        delay: &mut D,
        now_ms: impl FnMut() -> u64,
        now_us: impl FnMut() -> u64,
        quiesce: impl FnOnce(&mut T) -> Result<(), T::Error>,
    ) -> Cleanup<I::Error, T::Error> {
        let prelude = self.begin_cleanup_with(now_us, quiesce);
        let power = recovery::recover(&mut self.bus, delay, now_ms);
        prelude.finish(power)
    }

    pub(crate) fn begin_cleanup_with(
        &mut self,
        mut now_us: impl FnMut() -> u64,
        quiesce: impl FnOnce(&mut T) -> Result<(), T::Error>,
    ) -> CleanupPrelude<I::Error, T::Error> {
        self.state = State::Faulted;
        self.spv_plan = None;
        self.bus.invalidate();
        let Self {
            bus,
            scan,
            supervision,
            ..
        } = self;
        // Suppress OE/GMODE before changing direct pins. Retain all errors
        // and attempt later stages even if an earlier stage fails.
        let selected = supervision.inner_mut().is_some();
        let mut cleanup_status_error: Option<RestoreError<I::Error>> = None;
        let suppress = if selected {
            match supervision
                .inner_mut()
                .expect("selected supervisor")
                .cleanup_snapshot(bus)
            {
                Ok(view) => {
                    cleanup_status_error = view.status_error;
                    if view.snapshot.cleanup_trusted() {
                        deassert_latch(bus, Control::QuiesceSignals).map_err(SuppressError::Latch)
                    } else {
                        Err(SuppressError::Untrusted)
                    }
                }
                Err(error) => Err(SuppressError::Supervision(error)),
            }
        } else {
            match inspect(bus) {
                Ok(s)
                    if s.observation() != Observation::Unreliable
                        && s.port0.direction & (super::DISPLAY0 | super::PGOOD) == super::PGOOD =>
                {
                    deassert_latch(bus, Control::QuiesceSignals).map_err(SuppressError::Latch)
                }
                Ok(_) => Err(SuppressError::Untrusted),
                Err(error) => Err(SuppressError::Inspect(error)),
            }
        };
        // Disarm and restore normal expander configuration before shutdown
        // and before any ordinary snapshot-based recovery evidence.
        let tx_before = bus.transactions();
        let disarm_start = now_us();
        let mut monitor = supervision.disarm(bus);
        let disarm_us = now_us().saturating_sub(disarm_start);
        let disarm_tx = bus.transactions().saturating_sub(tx_before);
        monitor.cleanup_status_error = cleanup_status_error;
        // Skip diagnostic handover if suppression is uncertain.
        let transport = if suppress.is_ok() {
            quiesce(scan)
        } else {
            scan.quiesce()
        };
        CleanupPrelude {
            suppress,
            monitor,
            disarm_tx,
            disarm_us,
            transport,
        }
    }

    pub(crate) fn begin_cleanup(
        &mut self,
        now_us: impl FnMut() -> u64,
    ) -> CleanupPrelude<I::Error, T::Error> {
        self.begin_cleanup_with(now_us, ScanControl::quiesce)
    }
}

pub(crate) mod refresh;

#[cfg(any(test, all(feature = "esp32", target_arch = "xtensa")))]
pub(crate) mod optical;

#[cfg(any(test, all(feature = "compact-native16", target_arch = "xtensa")))]
pub(crate) mod native16;

#[cfg(any(test, all(feature = "esp32", target_arch = "xtensa")))]
pub(crate) mod operation;

#[cfg(test)]
pub(crate) mod tests;
