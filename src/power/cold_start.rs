// SPDX-License-Identifier: Apache-2.0

//! Prepare known inactive expander controls without asserting any signal.

use super::{
    CLOCK_GATE, DISPLAY0, EXPANDER_ADDRESS, Observation, PGOOD, Snapshot, inspect, read_register,
};
use embedded_hal::i2c::I2c;

#[derive(Debug, Eq, PartialEq)]
pub(crate) enum Error<E> {
    Bus(E),
    NotInactive,
    Readback {
        register: u8,
        expected: u8,
        actual: u8,
    },
}

/// Only the four explicitly enumerated register/mask pairs are used below.
/// Do not change direction until a fresh snapshot confirms low latches.
fn clear<I: I2c>(bus: &mut I, register: u8, mask: u8) -> Result<(), Error<I::Error>> {
    let before = read_register(bus, register).map_err(Error::Bus)?;
    let expected = before & !mask;
    if expected != before {
        bus.write(EXPANDER_ADDRESS, &[register, expected])
            .map_err(Error::Bus)?;
    }
    let actual = read_register(bus, register).map_err(Error::Bus)?;
    if actual != expected {
        return Err(Error::Readback {
            register,
            expected,
            actual,
        });
    }
    Ok(())
}

fn low_latches(s: &Snapshot) -> bool {
    s.observation() == Observation::InactiveCandidate
        && s.port0.output & DISPLAY0 == 0
        && s.port1.output & CLOCK_GATE == 0
}

pub(super) fn prepared(s: &Snapshot) -> bool {
    low_latches(s)
        && s.port0.direction & (DISPLAY0 | PGOOD) == PGOOD
        && s.port1.direction & CLOCK_GATE == 0
}

/// Prepare inactive controls only. Retained active or unreliable state is
/// rejected without writes. Fail closed after any uncertain bus operation.
/// PGOOD direction and all non-display bits are preserved. No PMIC access,
/// assertion of WAKEUP, logic supply, clock routing or scan authorization.
/// The caller must retain resources and fault the board on any error.
pub(crate) fn prepare<I: I2c>(bus: &mut I) -> Result<Snapshot, Error<I::Error>> {
    let before = inspect(bus).map_err(Error::Bus)?;
    if before.observation() != Observation::InactiveCandidate {
        return Err(Error::NotInactive);
    }

    clear(bus, 0x02, DISPLAY0)?;
    clear(bus, 0x03, CLOCK_GATE)?;
    if !low_latches(&inspect(bus).map_err(Error::Bus)?) {
        return Err(Error::NotInactive);
    }

    clear(bus, 0x06, DISPLAY0)?;
    clear(bus, 0x07, CLOCK_GATE)?;
    let after = inspect(bus).map_err(Error::Bus)?;
    if !prepared(&after) {
        return Err(Error::NotInactive);
    }
    Ok(after)
}

#[cfg(test)]
mod tests;
