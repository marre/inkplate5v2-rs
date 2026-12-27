// SPDX-License-Identifier: Apache-2.0

//! Diagnostics-only panel-off PCAL6416A INT/GPIO34 stimulus fixture.
//!
//! Uses the unconnected expansion input P1.7 (GPB_7) and only its weak pull
//! select/enable and interrupt-mask bits to create short, electrically safe
//! PCAL INT transitions through the real production GPIO34 line handler.
//! Panel logic supply, bias, VCOM, OE, GMODE and SPV are not touched; display
//! controls and unrelated expander bits are preserved and restored.

use super::{
    Snapshot, cold_start,
    expander::masked_update,
    inspect, read_pair, read_register,
    supervision::{IrqLine, LineObservation},
};
use embedded_hal::{delay::DelayNs, i2c::I2c};

const GPB7: u8 = 0x80;
const INPUT_PAIR: u8 = 0x00;
const INTERRUPT_MASK0: u8 = 0x4a;
const INTERRUPT_MASK1: u8 = 0x4b;
const INTERRUPT_STATUS: u8 = 0x4c;
const PULL_ENABLE1: u8 = 0x47;
const PULL_SELECT1: u8 = 0x49;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct PgoodFixtureReport {
    pub low_status_before: [u8; 2],
    pub low_input: [u8; 2],
    pub low_status_after: [u8; 2],
    pub low_sticky_retained: u32,
    pub low_edge_to_observe_cycles: Option<u32>,
    pub low_select_to_ack_us: u64,
    pub high_status_before: [u8; 2],
    pub high_input: [u8; 2],
    pub high_status_after: [u8; 2],
    pub high_sticky_retained: u32,
    pub high_edge_to_observe_cycles: Option<u32>,
    pub high_select_to_ack_us: u64,
    pub disarm_active_high: bool,
    pub disarm_active_sticky: u32,
    pub disarm_post_high: bool,
    pub disarm_post_sticky: u32,
    pub line_arm_us: u64,
    pub line_disarm_us: u64,
    pub transport_aborted: bool,
    pub transport_event_observed: bool,
    pub cleanup_verified: bool,
}

#[derive(Debug, Eq, PartialEq)]
pub(crate) enum FixtureFault<E> {
    Bus(E),
    Readback {
        register: u8,
        expected: u8,
        actual: u8,
    },
    Precondition(&'static str),
    InputMismatch {
        phase: &'static str,
        input: [u8; 2],
    },
    StatusMismatch {
        phase: &'static str,
        status: [u8; 2],
    },
    LineState {
        phase: &'static str,
        line: LineObservation,
    },
    RestoreFailed,
}

#[derive(Debug, Eq, PartialEq)]
pub(crate) struct FixtureError<E> {
    pub(crate) primary: FixtureFault<E>,
    pub(crate) restore: Result<(), FixtureFault<E>>,
}

#[derive(Clone, Copy)]
struct Originals {
    mask0: u8,
    mask1: u8,
    pull_enable1: u8,
    pull_select1: u8,
}

fn update<I: I2c>(bus: &mut I, register: u8, bits: bool) -> Result<(), FixtureFault<I::Error>> {
    let bits = if bits { GPB7 } else { 0 };
    masked_update(bus, register, GPB7, bits).map_err(|error| match error {
        super::LatchError::InitialRead(error)
        | super::LatchError::Write(error)
        | super::LatchError::VerifyRead(error) => FixtureFault::Bus(error),
        super::LatchError::Mismatch { expected, actual } => FixtureFault::Readback {
            register,
            expected,
            actual,
        },
    })
}

fn read_byte<I: I2c>(bus: &mut I, register: u8) -> Result<u8, FixtureFault<I::Error>> {
    read_register(bus, register).map_err(FixtureFault::Bus)
}

fn read_pair_checked<I: I2c>(bus: &mut I, register: u8) -> Result<[u8; 2], FixtureFault<I::Error>> {
    read_pair(bus, register).map_err(FixtureFault::Bus)
}

fn edge_cycles(line: LineObservation) -> Option<u32> {
    let first = line.first_edge_cycles?;
    let observed = line.observed_cycles?;
    Some(observed.wrapping_sub(first))
}

fn wait_line_low<L: IrqLine, D: DelayNs>(
    line: &mut L,
    delay: &mut D,
    baseline: u32,
) -> Result<LineObservation, LineObservation> {
    let mut last = line.observe();
    for _ in 0..50 {
        if last.sticky != baseline {
            return Ok(last);
        }
        delay.delay_us(100);
        last = line.observe();
    }
    Err(last)
}

fn wait_line_high<L: IrqLine, D: DelayNs>(
    line: &mut L,
    delay: &mut D,
) -> Result<LineObservation, LineObservation> {
    let mut last = line.observe();
    for _ in 0..50 {
        if last.high && !last.pending {
            return Ok(last);
        }
        delay.delay_us(100);
        last = line.observe();
    }
    Err(last)
}

fn wait_input_level<I: I2c, D: DelayNs>(
    bus: &mut I,
    delay: &mut D,
    high: bool,
    phase: &'static str,
) -> Result<[u8; 2], FixtureFault<I::Error>> {
    let mut last = [0u8; 2];
    for _ in 0..50 {
        last = read_pair_checked(bus, INPUT_PAIR)?;
        if (last[1] & GPB7 != 0) == high {
            return Ok(last);
        }
        delay.delay_us(100);
    }
    Err(FixtureFault::InputMismatch { phase, input: last })
}

fn preflight<I: I2c, L: IrqLine>(
    bus: &mut I,
    line: &mut L,
) -> Result<(Originals, Snapshot), FixtureFault<I::Error>> {
    let snapshot = inspect(bus).map_err(FixtureFault::Bus)?;
    if !cold_start::prepared(&snapshot) {
        return Err(FixtureFault::Precondition("not prepared"));
    }
    if snapshot.port1.direction & GPB7 == 0
        || snapshot.port1.polarity & GPB7 != 0
        || snapshot.port1.latch & GPB7 != 0
    {
        return Err(FixtureFault::Precondition("P1.7 configuration"));
    }
    let mask0 = read_byte(bus, INTERRUPT_MASK0)?;
    let mask1 = read_byte(bus, INTERRUPT_MASK1)?;
    if mask0 != 0xff || mask1 != 0xff {
        return Err(FixtureFault::Precondition("interrupt masks not full"));
    }
    let pull_enable1 = read_byte(bus, PULL_ENABLE1)?;
    let pull_select1 = read_byte(bus, PULL_SELECT1)?;
    if pull_enable1 & GPB7 != 0 {
        return Err(FixtureFault::Precondition("P1.7 pull enabled"));
    }
    let line = line.observe();
    if !line.high || line.pending || line.sticky != 0 {
        return Err(FixtureFault::LineState {
            phase: "preflight",
            line,
        });
    }
    Ok((
        Originals {
            mask0,
            mask1,
            pull_enable1,
            pull_select1,
        },
        snapshot,
    ))
}

fn run_inner<I: I2c, D: DelayNs, L: IrqLine>(
    bus: &mut I,
    delay: &mut D,
    line: &mut L,
    mut now_us: impl FnMut() -> u64,
) -> Result<PgoodFixtureReport, FixtureFault<I::Error>> {
    // Start with a known high on unconnected P1.7 while its interrupt is
    // still masked, then unmask P1.7 and arm the real production line.
    update(bus, PULL_SELECT1, true)?;
    update(bus, PULL_ENABLE1, true)?;
    let _ = wait_input_level(bus, delay, true, "initial-high")?;
    let _ = read_pair_checked(bus, INTERRUPT_STATUS)?;
    update(bus, INTERRUPT_MASK1, false)?;
    let line_unmasked = wait_line_high(line, delay).map_err(|line| FixtureFault::LineState {
        phase: "initial-line",
        line,
    })?;
    if line_unmasked.sticky != 0 {
        return Err(FixtureFault::LineState {
            phase: "initial-line",
            line: line_unmasked,
        });
    }

    let mut report = PgoodFixtureReport::default();

    // First armed session: pull-down transition, status-before-input ACK,
    // short pulse retention, and disarm evidence preservation.
    let arm_start = now_us();
    line.arm();
    report.line_arm_us = now_us().saturating_sub(arm_start);
    let armed = line.observe();
    if !armed.high || armed.pending || armed.sticky != 0 {
        return Err(FixtureFault::LineState {
            phase: "arm1",
            line: armed,
        });
    }
    let t = now_us();
    update(bus, PULL_SELECT1, false)?;
    let low_line = wait_line_low(line, delay, 0).map_err(|line| FixtureFault::LineState {
        phase: "low-event",
        line,
    })?;
    report.low_edge_to_observe_cycles = edge_cycles(low_line);
    let status_before = read_pair_checked(bus, INTERRUPT_STATUS)?;
    if status_before != [0, GPB7] {
        return Err(FixtureFault::StatusMismatch {
            phase: "low-before-input",
            status: status_before,
        });
    }
    report.low_status_before = status_before;
    let input = read_pair_checked(bus, INPUT_PAIR)?;
    if input[1] & GPB7 != 0 {
        return Err(FixtureFault::InputMismatch {
            phase: "low-input",
            input,
        });
    }
    report.low_input = input;
    let status_after = read_pair_checked(bus, INTERRUPT_STATUS)?;
    if status_after != [0, 0] {
        return Err(FixtureFault::StatusMismatch {
            phase: "low-after-input",
            status: status_after,
        });
    }
    report.low_status_after = status_after;
    report.low_select_to_ack_us = now_us().saturating_sub(t);
    let line_after_ack = wait_line_high(line, delay).map_err(|line| FixtureFault::LineState {
        phase: "low-ack-line",
        line,
    })?;
    if line_after_ack.sticky != low_line.sticky {
        return Err(FixtureFault::LineState {
            phase: "low-sticky-retained",
            line: line_after_ack,
        });
    }
    report.low_sticky_retained = line_after_ack.sticky;
    let disarm_start = now_us();
    line.disarm();
    report.line_disarm_us = now_us().saturating_sub(disarm_start);
    let line_post = line.observe();
    if !line_post.high || line_post.pending || line_post.sticky == 0 {
        return Err(FixtureFault::LineState {
            phase: "low-disarm",
            line: line_post,
        });
    }

    // Second armed session: pull-up transition, same ACK ordering and edge
    // timing, then disarm.
    line.arm();
    let armed = line.observe();
    if !armed.high || armed.pending || armed.sticky != 0 {
        return Err(FixtureFault::LineState {
            phase: "arm2",
            line: armed,
        });
    }
    let t = now_us();
    update(bus, PULL_SELECT1, true)?;
    let high_line = wait_line_low(line, delay, 0).map_err(|line| FixtureFault::LineState {
        phase: "high-event",
        line,
    })?;
    report.high_edge_to_observe_cycles = edge_cycles(high_line);
    let status_before = read_pair_checked(bus, INTERRUPT_STATUS)?;
    if status_before != [0, GPB7] {
        return Err(FixtureFault::StatusMismatch {
            phase: "high-before-input",
            status: status_before,
        });
    }
    report.high_status_before = status_before;
    let input = read_pair_checked(bus, INPUT_PAIR)?;
    if input[1] & GPB7 == 0 {
        return Err(FixtureFault::InputMismatch {
            phase: "high-input",
            input,
        });
    }
    report.high_input = input;
    let status_after = read_pair_checked(bus, INTERRUPT_STATUS)?;
    if status_after != [0, 0] {
        return Err(FixtureFault::StatusMismatch {
            phase: "high-after-input",
            status: status_after,
        });
    }
    report.high_status_after = status_after;
    report.high_select_to_ack_us = now_us().saturating_sub(t);
    let line_after_ack = wait_line_high(line, delay).map_err(|line| FixtureFault::LineState {
        phase: "high-ack-line",
        line,
    })?;
    if line_after_ack.sticky != high_line.sticky {
        return Err(FixtureFault::LineState {
            phase: "high-sticky-retained",
            line: line_after_ack,
        });
    }
    report.high_sticky_retained = line_after_ack.sticky;
    line.disarm();
    let line_post = line.observe();
    if !line_post.high || line_post.pending || line_post.sticky == 0 {
        return Err(FixtureFault::LineState {
            phase: "high-disarm",
            line: line_post,
        });
    }

    // Third armed session: keep capture active while masking P1.7, retain
    // final pending/sticky evidence, and only then dispose of the MCU line.
    line.arm();
    let armed = line.observe();
    if !armed.high || armed.pending || armed.sticky != 0 {
        return Err(FixtureFault::LineState {
            phase: "arm3",
            line: armed,
        });
    }
    update(bus, PULL_SELECT1, false)?;
    let disarm_event = wait_line_low(line, delay, 0).map_err(|line| FixtureFault::LineState {
        phase: "disarm-event",
        line,
    })?;
    update(bus, INTERRUPT_MASK1, true)?;
    let active = wait_line_high(line, delay).map_err(|line| FixtureFault::LineState {
        phase: "disarm-active",
        line,
    })?;
    if active.sticky != disarm_event.sticky {
        return Err(FixtureFault::LineState {
            phase: "disarm-active-sticky",
            line: active,
        });
    }
    report.disarm_active_high = active.high;
    report.disarm_active_sticky = active.sticky;
    line.disarm();
    let post = line.observe();
    if !post.high || post.pending || post.sticky != disarm_event.sticky {
        return Err(FixtureFault::LineState {
            phase: "disarm-post",
            line: post,
        });
    }
    report.disarm_post_high = post.high;
    report.disarm_post_sticky = post.sticky;
    Ok(report)
}

fn note_fault<E>(slot: &mut Option<FixtureFault<E>>, result: Result<(), FixtureFault<E>>) {
    if slot.is_none()
        && let Err(error) = result
    {
        *slot = Some(error);
    }
}

fn restore_state<I: I2c, L: IrqLine>(
    bus: &mut I,
    line: &mut L,
    originals: &Originals,
    snapshot: &Snapshot,
) -> Result<(), FixtureFault<I::Error>> {
    let mut first_error = None;
    note_fault(
        &mut first_error,
        update(bus, PULL_ENABLE1, originals.pull_enable1 & GPB7 != 0),
    );
    note_fault(
        &mut first_error,
        update(bus, PULL_SELECT1, originals.pull_select1 & GPB7 != 0),
    );
    note_fault(
        &mut first_error,
        update(bus, INTERRUPT_MASK1, originals.mask1 & GPB7 != 0),
    );
    let _ = line.observe();
    line.disarm();
    note_fault(
        &mut first_error,
        read_pair_checked(bus, INPUT_PAIR).map(|_| ()),
    );
    match read_pair_checked(bus, INTERRUPT_STATUS) {
        Ok([0, 0]) => {}
        Ok(status) => note_fault(
            &mut first_error,
            Err(FixtureFault::StatusMismatch {
                phase: "restore",
                status,
            }),
        ),
        Err(error) => note_fault(&mut first_error, Err(error)),
    }
    for (register, expected) in [
        (INTERRUPT_MASK0, originals.mask0),
        (INTERRUPT_MASK1, originals.mask1),
        (PULL_ENABLE1, originals.pull_enable1),
        (PULL_SELECT1, originals.pull_select1),
    ] {
        match read_register(bus, register) {
            Ok(actual) if actual == expected => {}
            Ok(actual) => note_fault(
                &mut first_error,
                Err(FixtureFault::Readback {
                    register,
                    expected,
                    actual,
                }),
            ),
            Err(error) => note_fault(&mut first_error, Err(FixtureFault::Bus(error))),
        }
    }
    match inspect(bus) {
        Ok(after) => {
            if !cold_start::prepared(&after)
                || after.port1.direction & GPB7 == 0
                || after.port1.polarity & GPB7 != 0
                || after.port1.latch & GPB7 != 0
            {
                note_fault(
                    &mut first_error,
                    Err(FixtureFault::Precondition("restore-config")),
                );
            }
            if after.port0.direction != snapshot.port0.direction
                || after.port0.polarity != snapshot.port0.polarity
                || after.port0.latch != snapshot.port0.latch
                || after.port0.output != snapshot.port0.output
                || after.port1.output != snapshot.port1.output
                || after.port1.direction != snapshot.port1.direction
                || after.port1.polarity != snapshot.port1.polarity
                || after.port1.latch != snapshot.port1.latch
            {
                note_fault(
                    &mut first_error,
                    Err(FixtureFault::Precondition("restore-snapshot")),
                );
            }
        }
        Err(error) => note_fault(&mut first_error, Err(FixtureFault::Bus(error))),
    }
    let line = line.observe();
    if !line.high || line.pending {
        note_fault(
            &mut first_error,
            Err(FixtureFault::LineState {
                phase: "restore-line",
                line,
            }),
        );
    }
    match first_error {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

pub(crate) fn run_fixture<I: I2c, D: DelayNs, L: IrqLine>(
    bus: &mut I,
    delay: &mut D,
    line: &mut L,
    now_us: impl FnMut() -> u64,
) -> Result<PgoodFixtureReport, FixtureError<I::Error>> {
    let (originals, snapshot) = match preflight(bus, line) {
        Ok(value) => value,
        Err(primary) => {
            return Err(FixtureError {
                primary,
                restore: Ok(()),
            });
        }
    };
    let result = run_inner(bus, delay, line, now_us);
    let restore = restore_state(bus, line, &originals, &snapshot);
    match (result, restore) {
        (Ok(report), Ok(())) => Ok(report),
        (Err(primary), restore) => Err(FixtureError { primary, restore }),
        (Ok(_), Err(error)) => Err(FixtureError {
            primary: FixtureFault::RestoreFailed,
            restore: Err(error),
        }),
    }
}

#[cfg(test)]
mod tests;
