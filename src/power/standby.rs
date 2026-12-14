// SPDX-License-Identifier: Apache-2.0

//! Verify PMIC standby without requesting panel logic or high voltage.
//! Only WAKEUP may be asserted here; PWRUP and all other controls stay low.

use super::{
    Control, EXPANDER_ADDRESS, LatchError, Snapshot, cold_start, deassert_latch, discharge,
    inspect, pgood, read_register,
};
use embedded_hal::{delay::DelayNs, i2c::I2c};

const WAKEUP: u8 = 0x08;

#[derive(Debug, Eq, PartialEq)]
pub(crate) enum Error<E> {
    Bus(E),
    NotPrepared,
    Pull(pgood::Error<E>),
    WakeReadback { expected: u8, actual: u8 },
    Sample(discharge::Error<E>),
    UnexpectedRails(discharge::RailStatus),
}

#[derive(Debug)]
pub(crate) struct Report<E> {
    pub(crate) standby: Result<discharge::RailStatus, Error<E>>,
    pub(crate) pull_off: Result<(), pgood::Error<E>>,
    pub(crate) sleep: Result<(), LatchError<E>>,
    pub(crate) after: Result<Snapshot, E>,
}

impl<E> Report<E> {
    pub(crate) fn digital_standby_verified(&self) -> bool {
        self.standby.is_ok()
            && self.pull_off.is_ok()
            && self.sleep.is_ok()
            && self.after.as_ref().is_ok_and(cold_start::prepared)
    }
}

/// Require a fresh prepared snapshot before attempting WAKEUP. The caller
/// owns the bus, has stopped/detached scan transport, and must keep the board
/// faulted on any failure. No PMIC register data writes occur here. Once a
/// wake write is attempted, always attempt sleep, including uncertain writes.
/// Successful digital standby checks are not a physical voltage measurement.
pub(crate) fn verify<I: I2c, D: DelayNs>(
    bus: &mut I,
    delay: &mut D,
) -> Result<Report<I::Error>, Error<I::Error>> {
    let before = inspect(bus).map_err(Error::Bus)?;
    if !cold_start::prepared(&before) {
        return Err(Error::NotPrepared);
    }

    let standby = wake(bus, delay, &before);

    let pull_off = pgood::configure(bus, false);
    let sleep = deassert_latch(bus, Control::Wakeup);
    delay.delay_ms(50);
    let after = inspect(bus);
    Ok(Report {
        standby,
        pull_off,
        sleep,
        after,
    })
}

/// Wake an already checked, prepared PMIC and verify zero enabled rails.
/// The caller must handle sleep or containment even on an uncertain write.
pub(super) fn wake<I: I2c, D: DelayNs>(
    bus: &mut I,
    delay: &mut D,
    before: &Snapshot,
) -> Result<discharge::RailStatus, Error<I::Error>> {
    let expected = before.port0.output | WAKEUP;
    bus.write(EXPANDER_ADDRESS, &[0x02, expected])
        .map_err(Error::Bus)?;
    let actual = read_register(bus, 0x02).map_err(Error::Bus)?;
    if actual != expected {
        return Err(Error::WakeReadback { expected, actual });
    }
    delay.delay_ms(5);
    pgood::configure(bus, true).map_err(Error::Pull)?;
    let status = discharge::sample(bus).map_err(Error::Sample)?;
    if status.enable != 0 || !status.inactive_candidate() {
        return Err(Error::UnexpectedRails(status));
    }
    Ok(status)
}

#[cfg(test)]
mod tests;
