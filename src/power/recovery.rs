// SPDX-License-Identifier: Apache-2.0

//! Retained-power containment. Never asserts a control output or re-arms.

use super::{
    CLOCK_GATE, Control, DISPLAY0, LatchError, Observation, PGOOD, Snapshot, containment,
    deassert_latch, discharge, inspect, pgood,
};
use embedded_hal::{delay::DelayNs, i2c::I2c};

#[derive(Debug)]
pub(crate) struct RecoveryReport<E> {
    pub(crate) request: containment::RequestReport<E>,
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
    now_ms: impl FnMut() -> u64,
) -> Result<RecoveryReport<I::Error>, containment::StartError<I::Error>> {
    let request = containment::request_shutdown(bus, delay)?;
    // Qualify even a retained awake PMIC before trusting a low PGOOD.
    // Never wake a sleeping PMIC merely to collect discharge evidence.
    let rails = pgood::configure(bus, true)
        .map_err(|error| match error {
            pgood::Error::Untrusted => discharge::Error::UntrustedControl,
            other => discharge::Error::Pull(other),
        })
        .and_then(|()| discharge::wait(bus, delay, now_ms));
    let logic = match &rails {
        Ok(before) => Some(discharge::settle_and_disable_logic(bus, delay, *before)),
        Err(_) => None,
    };
    let pull_off = pgood::configure(bus, false);
    let sleep = deassert_latch(bus, Control::Wakeup);
    delay.delay_ms(50);
    let clock = deassert_latch(bus, Control::ClockGate);
    let after = inspect(bus);

    Ok(RecoveryReport {
        request,
        rails,
        logic,
        pull_off,
        sleep,
        clock,
        after,
    })
}

#[cfg(test)]
mod tests;
