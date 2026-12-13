// SPDX-License-Identifier: Apache-2.0

//! Logic-supply-only activation, with the scan clock gate held off.

use super::{CLOCK_GATE, Snapshot, cold_start, discharge, inspect, recovery, standby};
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
    VcomMode(u8),
    SequencerReadback {
        register: u8,
        expected: u8,
        actual: u8,
    },
}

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

fn gate_off(s: &Snapshot) -> bool {
    (s.port1.input | s.port1.output | s.port1.direction | s.port1.polarity | s.port1.latch)
        & CLOCK_GATE
        == 0
}

fn verify<I: I2c>(
    bus: &mut I,
    expected_enable: u8,
) -> Result<discharge::RailStatus, Error<I::Error>> {
    let status = discharge::sample(bus).map_err(Error::Sample)?;
    if status.enable != expected_enable || !status.inactive_candidate() {
        return Err(Error::UnexpectedRails(status));
    }
    if !gate_off(&inspect(bus).map_err(Error::Bus)?) {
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
/// Normal refresh clock-gate handling will be integrated separately.
pub(crate) fn enable<I: I2c, D: DelayNs>(
    bus: &mut I,
    delay: &mut D,
    now_ms: impl FnMut() -> u64,
) -> Result<discharge::RailStatus, EnableError<I::Error>> {
    let before = inspect(bus).map_err(|e| EnableError::BeforeWake(Error::Bus(e)))?;
    if !cold_start::prepared(&before) {
        return Err(EnableError::BeforeWake(Error::NotPrepared));
    }
    let result = (|| {
        standby::wake(bus, delay, &before).map_err(Error::Wake)?;
        verify(bus, 0)?;
        configure_sequence(bus)?;
        verify(bus, 0)?;
        bus.write(ADDRESS, &[ENABLE, LOGIC_ONLY])
            .map_err(Error::Bus)?;
        delay.delay_ms(1);
        verify(bus, LOGIC_ONLY)
    })();
    result.map_err(|primary| EnableError::AfterWake {
        primary,
        cleanup: recovery::recover(bus, delay, now_ms),
    })
}

#[cfg(test)]
mod tests;
