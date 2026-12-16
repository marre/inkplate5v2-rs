// SPDX-License-Identifier: Apache-2.0

//! Checked bias ramp and separate panel-output activation.
//!
//! The integration layer must establish the powered direct-pin idle state
//! before calling this module, supervise the ramp, and quiesce the transport
//! before invoking recovery on failure. No public activation entry point.

use super::{DISPLAY0, EXPANDER_ADDRESS, Observation, PGOOD, Snapshot, inspect, logic, pgood};
#[cfg(feature = "lean-spv")]
use super::{CLOCK_GATE, read_pair};
use embedded_hal::{delay::DelayNs, i2c::I2c};

const ADDRESS: u8 = 0x48;
const ENABLE: u8 = 0x01;
const PG: u8 = 0x0f;
const INT1: u8 = 0x07;
const INT2: u8 = 0x08;
const WAKE: u8 = 0x08;
const SCAN_MODE: u8 = 0x06;
const REQUEST: u8 = 0x10;
const VCOM: u8 = 0x20;
const OE: u8 = 0x01;
const BIASED: u8 = WAKE | SCAN_MODE | REQUEST | VCOM;
const READY_PG: u8 = 0xfa;
// V3P3 plus the four source/gate rails, excluding VCOM itself.
const PRE_VCOM_ENABLES: u8 = 0x2f;
const RAIL_ENABLES: u8 = 0x3f;
const STARTUP_MS: u64 = 500;

#[derive(Debug, Eq, PartialEq)]
pub(crate) enum Error<E> {
    Bus(E),
    Logic(logic::Error<E>),
    ControlMismatch,
    Pull(pgood::Error<E>),
    Fault { int1: u8, int2: u8 },
    RailsLost { pg: u8, enable: u8 },
    Timeout,
    ClockRegressed,
}

fn controls_match(s: &Snapshot, expected: u8) -> bool {
    s.observation() != Observation::Unreliable
        && s.port0.direction & (DISPLAY0 | PGOOD) == PGOOD
        && s.port0.output & DISPLAY0 == expected
        && s.port0.input & DISPLAY0 == expected
        && logic::gate_matches(s, true)
}

fn snapshot<I: I2c>(bus: &mut I, expected: u8) -> Result<Snapshot, Error<I::Error>> {
    pgood::verify(bus).map_err(Error::Pull)?;
    let s = inspect(bus).map_err(Error::Bus)?;
    if !controls_match(&s, expected) {
        return Err(Error::ControlMismatch);
    }
    Ok(s)
}

fn read<I: I2c>(bus: &mut I, register: u8) -> Result<u8, Error<I::Error>> {
    let mut result = [0];
    bus.write_read(ADDRESS, &[register], &mut result)
        .map_err(Error::Bus)?;
    Ok(result[0])
}

fn faults<I: I2c>(bus: &mut I) -> Result<(), Error<I::Error>> {
    // These are status reads and can acknowledge latched interrupts.
    let int1 = read(bus, INT1)?;
    let int2 = read(bus, INT2)?;
    if int1 & 0x64 != 0 || int2 & 0xfe != 0 {
        return Err(Error::Fault { int1, int2 });
    }
    Ok(())
}

fn transition<I: I2c>(
    bus: &mut I,
    from: u8,
    to: u8,
    require_good: bool,
) -> Result<(), Error<I::Error>> {
    let before = snapshot(bus, from)?;
    if require_good && before.port0.input & PGOOD == 0 {
        return Err(Error::ControlMismatch);
    }
    let value = (before.port0.output & !DISPLAY0) | to;
    bus.write(EXPANDER_ADDRESS, &[2, value])
        .map_err(Error::Bus)?;
    let after = snapshot(bus, to)?;
    if after.port0.output != value || (require_good && after.port0.input & PGOOD == 0) {
        return Err(Error::ControlMismatch);
    }
    Ok(())
}

fn check_deadline<E>(start: u64, now: u64) -> Result<(), Error<E>> {
    match now.checked_sub(start) {
        None => Err(Error::ClockRegressed),
        Some(ms) if ms >= STARTUP_MS => Err(Error::Timeout),
        Some(_) => Ok(()),
    }
}

/// Check the biased state with OE still low. Read expander state before
/// and after PMIC status so stale or inconsistent indicators fail closed.
pub(crate) fn verify_bias<I: I2c>(bus: &mut I) -> Result<(), Error<I::Error>> {
    verify_live(bus, BIASED)
}

fn verify_live<I: I2c>(bus: &mut I, expected: u8) -> Result<(), Error<I::Error>> {
    let before = snapshot(bus, expected)?;
    let pg = read(bus, PG)?;
    let enable = read(bus, ENABLE)?;
    faults(bus)?;
    let after = snapshot(bus, expected)?;
    if pg != READY_PG
        || enable & RAIL_ENABLES != RAIL_ENABLES
        || before.port0.input & PGOOD == 0
        || after.port0.input & PGOOD == 0
    {
        return Err(Error::RailsLost { pg, enable });
    }
    Ok(())
}

/// Enable OE only after a fresh successful bias check. The owning controller
/// must have established direct-pin idle levels and must quiesce/recover on
/// any error, including an uncertain OE write.
pub(crate) fn enable_output<I: I2c>(bus: &mut I) -> Result<(), Error<I::Error>> {
    verify_bias(bus)?;
    transition(bus, BIASED, BIASED | OE, true)?;
    verify_output(bus)
}

/// Verify the complete powered state before every frame. A cached successful
/// ramp is not proof that the rails or controls remain valid.
pub(crate) fn verify_output<I: I2c>(bus: &mut I) -> Result<(), Error<I::Error>> {
    verify_live(bus, BIASED | OE)
}

/// Only the owning frame scanner may toggle SPV in the fully enabled state.
/// Require the opposite starting level and preserve every other latch bit.
pub(super) fn set_scan_spv<I: I2c>(bus: &mut I, high: bool) -> Result<(), Error<I::Error>> {
    let full = BIASED | OE;
    let low = full & !0x04;
    let (from, to) = if high { (low, full) } else { (full, low) };
    #[cfg(not(feature = "lean-spv"))]
    {
        transition(bus, from, to, true)
    }
    #[cfg(feature = "lean-spv")]
    {
        scan_transition(bus, from, to)
    }
}

/// Experimental SPV-only transition under the controller's exclusive bus
/// ownership and full pre/post-frame verification. Direction, polarity,
/// input latching and PGOOD pull qualification are checked at those
/// boundaries, not here. An intervening configuration fault can escape
/// these targeted observations. Do not use for power transitions.
/// Any error is handled by the existing fault-latched frame cleanup.
#[cfg(feature = "lean-spv")]
fn scan_transition<I: I2c>(bus: &mut I, from: u8, to: u8) -> Result<(), Error<I::Error>> {
    let [output0, output1] = read_pair(bus, 0x02).map_err(Error::Bus)?;
    if output0 & DISPLAY0 != from || output1 & CLOCK_GATE == 0 {
        return Err(Error::ControlMismatch);
    }
    let [input0, input1] = read_pair(bus, 0x00).map_err(Error::Bus)?;
    if input0 & (DISPLAY0 | PGOOD) != (from | PGOOD) || input1 & CLOCK_GATE == 0 {
        return Err(Error::ControlMismatch);
    }

    // Only the SPV bit differs between the two private caller states.
    let value = (output0 & !DISPLAY0) | to;
    bus.write(EXPANDER_ADDRESS, &[0x02, value])
        .map_err(Error::Bus)?;
    let [actual0, actual1] = read_pair(bus, 0x02).map_err(Error::Bus)?;
    if actual0 != value || actual1 & CLOCK_GATE == 0 {
        return Err(Error::ControlMismatch);
    }
    let [input0, input1] = read_pair(bus, 0x00).map_err(Error::Bus)?;
    if input0 & (DISPLAY0 | PGOOD) != (to | PGOOD) || input1 & CLOCK_GATE == 0 {
        return Err(Error::ControlMismatch);
    }
    Ok(())
}

#[cfg(all(test, feature = "lean-spv"))]
mod scan_tests;

/// Request bias only after verified refresh logic and direct-pin idle
/// establishment. The caller must handle *every* error as a possible live
/// power state, retain resources, and run transport quiescence/recovery.
/// This function never asserts OE or issues a scan clock.
pub(crate) fn ramp<I: I2c, D: DelayNs>(
    bus: &mut I,
    delay: &mut D,
    mut now_ms: impl FnMut() -> u64,
) -> Result<(), Error<I::Error>> {
    logic::verify_refresh_logic(bus).map_err(Error::Logic)?;
    faults(bus)?;
    let mode = WAKE | SCAN_MODE;
    let requested = mode | REQUEST;
    transition(bus, WAKE, mode, false)?;
    let start = now_ms();
    transition(bus, mode, requested, false)?;

    for _ in 0..STARTUP_MS {
        check_deadline(start, now_ms())?;
        let before = snapshot(bus, requested)?;
        let pg = read(bus, PG)?;
        faults(bus)?;
        let after = snapshot(bus, requested)?;
        check_deadline(start, now_ms())?;
        if pg == READY_PG && (before.port0.input & after.port0.input & PGOOD != 0) {
            delay.delay_ms(1);
            let settled = snapshot(bus, requested)?;
            if settled.port0.input & PGOOD == 0 || read(bus, PG)? != READY_PG {
                return Err(Error::ControlMismatch);
            }
            let enable = read(bus, ENABLE)?;
            if enable & PRE_VCOM_ENABLES != PRE_VCOM_ENABLES {
                return Err(Error::RailsLost {
                    pg: READY_PG,
                    enable,
                });
            }
            faults(bus)?;
            check_deadline(start, now_ms())?;
            transition(bus, requested, requested | VCOM, true)?;
            delay.delay_ms(1);
            verify_bias(bus)?;
            check_deadline(start, now_ms())?;
            return Ok(());
        }
        delay.delay_ms(1);
    }
    Err(Error::Timeout)
}

#[cfg(test)]
mod tests;
