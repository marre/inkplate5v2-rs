// SPDX-License-Identifier: Apache-2.0

//! Retained-power containment. Never asserts a control output or re-arms.

use super::{
    CLOCK_GATE, Control, DISPLAY0, LatchError, Observation, PGOOD, Snapshot,
    containment::{RequestMachine, RequestReport, StartError},
    deassert_latch,
    discharge::{self, DischargeWaitMachine, SettleLogicMachine},
    inspect, pgood,
    resume::{Step, WaitPhase, WaitRequest},
};
use core::mem;
use embedded_hal::{delay::DelayNs, i2c::I2c};

#[derive(Debug)]
pub(crate) struct RecoveryReport<E> {
    pub(crate) request: RequestReport<E>,
    pub(crate) rails: Result<discharge::RailStatus, discharge::Error<E>>,
    pub(crate) logic: Option<Result<(), discharge::Error<E>>>,
    pub(crate) pull_off: Result<(), pgood::Error<E>>,
    pub(crate) sleep: Result<(), LatchError<E>>,
    pub(crate) clock: Result<(), LatchError<E>>,
    pub(crate) after: Result<Snapshot, E>,
}

fn controls_off(s: &Snapshot) -> bool {
    s.observation() == Observation::InactiveCandidate
        && s.port0.direction & (DISPLAY0 | PGOOD) == PGOOD
        && s.port0.output & DISPLAY0 == 0
        && s.port1.direction & CLOCK_GATE == 0
        && s.port1.output & CLOCK_GATE == 0
}

impl<E> RecoveryReport<E> {
    /// Digital evidence only. A successful recovery must still leave the
    /// board faulted until explicitly reinitialized. No voltage measurement.
    pub(crate) fn digital_shutdown_verified(&self) -> bool {
        self.request.request_confirmed()
            && self.rails.is_ok()
            && matches!(self.logic, Some(Ok(())))
            && self.pull_off.is_ok()
            && self.sleep.is_ok()
            && self.clock.is_ok()
            && self.after.as_ref().is_ok_and(controls_off)
    }
}

enum RecoveryStage<E> {
    Request(RequestMachine<E>),
    PullConfigure {
        request: RequestReport<E>,
    },
    Discharge {
        request: RequestReport<E>,
        machine: DischargeWaitMachine,
    },
    Settle {
        request: RequestReport<E>,
        rails: discharge::RailStatus,
        machine: SettleLogicMachine,
    },
    SleepGuard {
        request: RequestReport<E>,
        rails: Result<discharge::RailStatus, discharge::Error<E>>,
        logic: Option<Result<(), discharge::Error<E>>>,
        pull_off: Result<(), pgood::Error<E>>,
        sleep: Result<(), LatchError<E>>,
    },
    Finished,
}

/// Shared allocation-free shutdown state machine. The blocking driver and
/// an event/async driver both poll this single implementation; only qualified
/// wait points return [`Step::Wait`], with no bus operation in flight. The
/// scan/control phases must remain synchronous; the machine is used only for
/// the shutdown/containment lifecycle.
pub(crate) struct RecoveryMachine<E> {
    stage: RecoveryStage<E>,
}

impl<E> RecoveryMachine<E> {
    pub(crate) fn new() -> Self {
        Self {
            stage: RecoveryStage::Request(RequestMachine::new()),
        }
    }

    fn enter_finalize<I: I2c<Error = E>>(
        &mut self,
        bus: &mut I,
        request: RequestReport<E>,
        rails: Result<discharge::RailStatus, discharge::Error<E>>,
        logic: Option<Result<(), discharge::Error<E>>>,
    ) -> Step<Result<RecoveryReport<E>, StartError<E>>> {
        let pull_off = pgood::configure(bus, false);
        let sleep = deassert_latch(bus, Control::Wakeup);
        self.stage = RecoveryStage::SleepGuard {
            request,
            rails,
            logic,
            pull_off,
            sleep,
        };
        Step::Wait(WaitRequest {
            phase: WaitPhase::SleepGuard,
            milliseconds: 50,
        })
    }

    pub(crate) fn poll<I: I2c<Error = E>>(
        &mut self,
        bus: &mut I,
        now_ms: &mut impl FnMut() -> u64,
    ) -> Step<Result<RecoveryReport<E>, StartError<E>>> {
        loop {
            match mem::replace(&mut self.stage, RecoveryStage::Finished) {
                RecoveryStage::Request(mut machine) => match machine.poll(bus) {
                    Step::Wait(wait) => {
                        self.stage = RecoveryStage::Request(machine);
                        return Step::Wait(wait);
                    }
                    Step::Done(Err(error)) => return Step::Done(Err(error)),
                    Step::Done(Ok(request)) => {
                        self.stage = RecoveryStage::PullConfigure { request };
                    }
                },
                RecoveryStage::PullConfigure { request } => match pgood::configure(bus, true) {
                    Ok(()) => {
                        self.stage = RecoveryStage::Discharge {
                            request,
                            machine: DischargeWaitMachine::new(),
                        };
                    }
                    Err(error) => {
                        let rails = Err(match error {
                            pgood::Error::Untrusted => discharge::Error::UntrustedControl,
                            other => discharge::Error::Pull(other),
                        });
                        return self.enter_finalize(bus, request, rails, None);
                    }
                },
                RecoveryStage::Discharge {
                    request,
                    mut machine,
                } => match machine.poll(bus, now_ms) {
                    Step::Wait(wait) => {
                        self.stage = RecoveryStage::Discharge { request, machine };
                        return Step::Wait(wait);
                    }
                    Step::Done(Ok(status)) => {
                        self.stage = RecoveryStage::Settle {
                            request,
                            rails: status,
                            machine: SettleLogicMachine::new(status),
                        };
                    }
                    Step::Done(Err(error)) => {
                        return self.enter_finalize(bus, request, Err(error), None);
                    }
                },
                RecoveryStage::Settle {
                    request,
                    rails,
                    mut machine,
                } => match machine.poll(bus) {
                    Step::Wait(wait) => {
                        self.stage = RecoveryStage::Settle {
                            request,
                            rails,
                            machine,
                        };
                        return Step::Wait(wait);
                    }
                    Step::Done(result) => {
                        return self.enter_finalize(bus, request, Ok(rails), Some(result));
                    }
                },
                RecoveryStage::SleepGuard {
                    request,
                    rails,
                    logic,
                    pull_off,
                    sleep,
                } => {
                    let clock = deassert_latch(bus, Control::ClockGate);
                    let after = inspect(bus);
                    return Step::Done(Ok(RecoveryReport {
                        request,
                        rails,
                        logic,
                        pull_off,
                        sleep,
                        clock,
                        after,
                    }));
                }
                RecoveryStage::Finished => {
                    return Step::Done(Err(StartError::UntrustedConfiguration));
                }
            }
        }
    }
}

/// Attempt containment of a known retained configuration. The caller must
/// own the bus exclusively, keep transport stopped and pads detached, and
/// independently bound every I2C transaction. Unknown initial configuration
/// is rejected without writes. Once shutdown has begun, retain all errors
/// and attempt sleep and gate-off even if discharge cannot be confirmed.
/// WAKEUP low requests power-down; it does not prove that rails are off.
/// This function never returns permission to refresh.
pub(crate) fn recover<I: I2c, D: DelayNs>(
    bus: &mut I,
    delay: &mut D,
    mut now_ms: impl FnMut() -> u64,
) -> Result<RecoveryReport<I::Error>, StartError<I::Error>> {
    let mut machine = RecoveryMachine::new();
    loop {
        match machine.poll(bus, &mut now_ms) {
            Step::Wait(wait) => delay.delay_ms(wait.milliseconds),
            Step::Done(result) => return result,
        }
    }
}

#[cfg(test)]
mod tests;
