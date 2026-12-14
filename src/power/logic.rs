// SPDX-License-Identifier: Apache-2.0

//! Guarded panel logic activation, with explicit diagnostic or refresh gate mode.

use super::{
    CLOCK_GATE, EXPANDER_ADDRESS, Snapshot, cold_start, discharge, inspect, read_register,
    recovery, standby,
};
use embedded_hal::{delay::DelayNs, i2c::I2c};

const ADDRESS: u8 = 0x48;
const ENABLE: u8 = 0x01;
const VCOM2: u8 = 0x04;
const UP_ORDER: u8 = 0x09;
const UP_DELAY: u8 = 0x0a;
const DOWN_ORDER: u8 = 0x0b;
const DOWN_DELAY: u8 = 0x0c;
const LOGIC_ONLY: u8 = 0x20;

#[derive(Debug, Eq, PartialEq)]
pub(crate) enum Error<E> {
    Bus(E),
    NotPrepared,
    Wake(standby::Error<E>),
    Sample(discharge::Error<E>),
    UnexpectedRails(discharge::RailStatus),
    UnexpectedClockGate,
    GateReadback {
        expected: u8,
        actual: u8,
    },
    VcomMode(u8),
    SequencerReadback {
        register: u8,
        expected: u8,
        actual: u8,
    },
}

#[derive(Debug)]
pub(crate) enum EnableError<E> {
    BeforeWake(Error<E>),
    AfterWake {
        primary: Error<E>,
        cleanup: Result<recovery::RecoveryReport<E>, super::containment::StartError<E>>,
    },
}

fn read<I: I2c>(bus: &mut I, register: u8) -> Result<u8, Error<I::Error>> {
    let mut value = [0];
    bus.write_read(ADDRESS, &[register], &mut value)
        .map_err(Error::Bus)?;
    Ok(value[0])
}

pub(super) fn gate_matches(s: &Snapshot, enabled: bool) -> bool {
    let expected = if enabled { CLOCK_GATE } else { 0 };
    (s.port1.direction | s.port1.polarity | s.port1.latch) & CLOCK_GATE == 0
        && s.port1.input & CLOCK_GATE == expected
        && s.port1.output & CLOCK_GATE == expected
}

fn verify<I: I2c>(
    bus: &mut I,
    expected_enable: u8,
    gate_enabled: bool,
) -> Result<discharge::RailStatus, Error<I::Error>> {
    let status = discharge::sample(bus).map_err(Error::Sample)?;
    if status.enable != expected_enable || !status.inactive_candidate() {
        return Err(Error::UnexpectedRails(status));
    }
    if !gate_matches(&inspect(bus).map_err(Error::Bus)?, gate_enabled) {
        return Err(Error::UnexpectedClockGate);
    }
    Ok(status)
}

fn configure_sequence<I: I2c>(bus: &mut I) -> Result<(), Error<I::Error>> {
    let mode = read(bus, VCOM2)?;
    if mode & 0xe0 != 0 {
        return Err(Error::VcomMode(mode));
    }
    let up_delay = read(bus, UP_DELAY)?;
    let down_delay = read(bus, DOWN_DELAY)?;
    // Program only volatile order registers. Never write VCOM or EEPROM,
    // and leave both factory-loaded delay registers untouched.
    for (register, value) in [(UP_ORDER, 0xe4), (DOWN_ORDER, 0x1b)] {
        bus.write(ADDRESS, &[register, value]).map_err(Error::Bus)?;
    }
    for (register, expected) in [
        (UP_ORDER, 0xe4),
        (UP_DELAY, up_delay),
        (DOWN_ORDER, 0x1b),
        (DOWN_DELAY, down_delay),
    ] {
        let actual = read(bus, register)?;
        if actual != expected {
            return Err(Error::SequencerReadback {
                register,
                expected,
                actual,
            });
        }
    }
    Ok(())
}

/// Enable only the 3.3 V panel logic switch from a freshly prepared state.
/// The caller must own the bus, keep scan pads detached, and independently
/// bound each transaction. On success the PMIC remains awake with logic on;
/// the caller must subsequently shut down, not drop resources. This is a
/// private logic-only boundary, not permission to assert PWRUP or drive pads.
/// For normal refresh, use the separate gate-enabled entry point.
pub(crate) fn enable<I: I2c, D: DelayNs>(
    bus: &mut I,
    delay: &mut D,
    now_ms: impl FnMut() -> u64,
) -> Result<discharge::RailStatus, EnableError<I::Error>> {
    activate(bus, delay, now_ms, false)
}

/// Refresh path: configure the clock gate while panel GPIOs remain detached,
/// then establish the same verified logic-only boundary. Direct idle levels
/// must be established separately before requesting bias rails.
pub(crate) fn enable_for_refresh<I: I2c, D: DelayNs>(
    bus: &mut I,
    delay: &mut D,
    now_ms: impl FnMut() -> u64,
) -> Result<discharge::RailStatus, EnableError<I::Error>> {
    activate(bus, delay, now_ms, true)
}

pub(super) fn verify_refresh_logic<I: I2c>(
    bus: &mut I,
) -> Result<discharge::RailStatus, Error<I::Error>> {
    verify(bus, LOGIC_ONLY, true)
}

fn activate<I: I2c, D: DelayNs>(
    bus: &mut I,
    delay: &mut D,
    now_ms: impl FnMut() -> u64,
    gate_enabled: bool,
) -> Result<discharge::RailStatus, EnableError<I::Error>> {
    let before = inspect(bus).map_err(|e| EnableError::BeforeWake(Error::Bus(e)))?;
    if !cold_start::prepared(&before) {
        return Err(EnableError::BeforeWake(Error::NotPrepared));
    }
    let result = (|| {
        if gate_enabled {
            let expected = before.port1.output | CLOCK_GATE;
            bus.write(EXPANDER_ADDRESS, &[3, expected])
                .map_err(Error::Bus)?;
            let actual = read_register(bus, 3).map_err(Error::Bus)?;
            if actual != expected {
                return Err(Error::GateReadback { expected, actual });
            }
            if !gate_matches(&inspect(bus).map_err(Error::Bus)?, true) {
                return Err(Error::UnexpectedClockGate);
            }
        }
        standby::wake(bus, delay, &before).map_err(Error::Wake)?;
        verify(bus, 0, gate_enabled)?;
        configure_sequence(bus)?;
        verify(bus, 0, gate_enabled)?;
        bus.write(ADDRESS, &[ENABLE, LOGIC_ONLY])
            .map_err(Error::Bus)?;
        delay.delay_ms(1);
        verify(bus, LOGIC_ONLY, gate_enabled)
    })();
    result.map_err(|primary| EnableError::AfterWake {
        primary,
        cleanup: recovery::recover(bus, delay, now_ms),
    })
}

#[cfg(test)]
mod tests;
