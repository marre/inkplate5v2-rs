// SPDX-License-Identifier: Apache-2.0

//! Checked bias ramp and separate panel-output activation.
//!
//! The integration layer must establish the powered direct-pin idle state
//! before calling this module, supervise the ramp, and quiesce the transport
//! before invoking recovery on failure. No public activation entry point.

use super::{
    CLOCK_GATE, DISPLAY0, EXPANDER_ADDRESS, Observation, PGOOD, Snapshot, inspect, logic, pgood,
    read_pair,
    resume::{Step, WaitPhase, WaitRequest},
    supervision::{IrqLine, MonitorFault, MonitorPhase, PgoodSupervisor, SupervisionError},
};
use core::mem;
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
pub(crate) const READY_DISPLAY: u8 = BIASED | OE;
pub(crate) const SPV_BIT: u8 = 0x04;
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
    Timeout { last_pg: Option<u8> },
    ClockRegressed,
    Supervision(SupervisionError<E>),
}

fn controls_match(s: &Snapshot, expected: u8) -> bool {
    s.observation() != Observation::Unreliable
        && s.port0.direction & (DISPLAY0 | PGOOD) == PGOOD
        && s.port0.output & DISPLAY0 == expected
        && s.port0.input & DISPLAY0 == expected
        && logic::gate_matches(s, true)
}

fn controls_match_armed(s: &Snapshot, expected: u8) -> bool {
    s.observation_armed() != Observation::Unreliable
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

fn check_deadline<E>(start: u64, now: u64, last_pg: Option<u8>) -> Result<(), Error<E>> {
    match now.checked_sub(start) {
        None => Err(Error::ClockRegressed),
        Some(ms) if ms >= STARTUP_MS => Err(Error::Timeout { last_pg }),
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

fn supervised_snapshot<I: I2c, L: IrqLine>(
    bus: &mut I,
    supervisor: &mut PgoodSupervisor<L>,
    expected: u8,
    phase: MonitorPhase,
) -> Result<Snapshot, Error<I::Error>> {
    let report = supervisor
        .checkpoint(bus, phase)
        .map_err(Error::Supervision)?;
    let snapshot = report.snapshot;
    if !controls_match_armed(&snapshot, expected) {
        return Err(Error::ControlMismatch);
    }
    Ok(snapshot)
}

fn verify_live_armed<I: I2c, L: IrqLine>(
    bus: &mut I,
    supervisor: &mut PgoodSupervisor<L>,
    expected: u8,
    phase: MonitorPhase,
) -> Result<(), Error<I::Error>> {
    let before = supervised_snapshot(bus, supervisor, expected, phase)?;
    let pg = read(bus, PG)?;
    let enable = read(bus, ENABLE)?;
    faults(bus)?;
    let after = supervised_snapshot(bus, supervisor, expected, phase)?;
    if pg != READY_PG
        || enable & RAIL_ENABLES != RAIL_ENABLES
        || before.port0.input & PGOOD == 0
        || after.port0.input & PGOOD == 0
    {
        return Err(Error::RailsLost { pg, enable });
    }
    Ok(())
}

/// Monitored version of [`verify_bias`] for an armed IRQ-shadow session.
pub(crate) fn verify_bias_armed<I: I2c, L: IrqLine>(
    bus: &mut I,
    supervisor: &mut PgoodSupervisor<L>,
) -> Result<(), Error<I::Error>> {
    verify_live_armed(bus, supervisor, BIASED, MonitorPhase::BiasCheck)
}

/// Monitored version of [`verify_output`] for an armed IRQ-shadow session.
pub(crate) fn verify_output_armed<I: I2c, L: IrqLine>(
    bus: &mut I,
    supervisor: &mut PgoodSupervisor<L>,
) -> Result<(), Error<I::Error>> {
    verify_live_armed(bus, supervisor, BIASED | OE, MonitorPhase::OutputCheck)
}

fn line_event<E>(event: Option<super::supervision::EventEvidence>) -> Result<(), Error<E>> {
    match event {
        Some(evidence) => Err(Error::Supervision(SupervisionError::Monitor(
            MonitorFault::UnexpectedEvent(evidence),
        ))),
        None => Ok(()),
    }
}

fn transition_armed<I: I2c, L: IrqLine>(
    bus: &mut I,
    supervisor: &mut PgoodSupervisor<L>,
    from: u8,
    to: u8,
    require_good: bool,
    phase: MonitorPhase,
) -> Result<(), Error<I::Error>> {
    let before = supervised_snapshot(bus, supervisor, from, phase)?;
    if require_good && before.port0.input & PGOOD == 0 {
        return Err(Error::ControlMismatch);
    }
    let value = (before.port0.output & !DISPLAY0) | to;
    bus.write(EXPANDER_ADDRESS, &[2, value])
        .map_err(Error::Bus)?;
    line_event(supervisor.line_check(MonitorPhase::OutputCheck))?;
    let after = supervised_snapshot(bus, supervisor, to, phase)?;
    if after.port0.output != value || (require_good && after.port0.input & PGOOD == 0) {
        return Err(Error::ControlMismatch);
    }
    Ok(())
}

/// Monitored output activation for an armed IRQ-shadow session. The
/// supervisor must already be armed after verified stable bias.
pub(crate) fn enable_output_armed<I: I2c, L: IrqLine>(
    bus: &mut I,
    supervisor: &mut PgoodSupervisor<L>,
) -> Result<(), Error<I::Error>> {
    verify_bias_armed(bus, supervisor)?;
    transition_armed(
        bus,
        supervisor,
        BIASED,
        BIASED | OE,
        true,
        MonitorPhase::OutputCheck,
    )?;
    verify_output_armed(bus, supervisor)
}

/// Six-transaction SPV transition used only by the explicit optical frame
/// path. It validates the output latch, direction and input levels (including
/// gate and PGOOD) before the masked write and output/input readback after
/// it. Polarity, latch and PGOOD pull configuration are verified by the full
/// frame-boundary checks; a configuration change between boundaries may
/// therefore escape detection until the next check. All other transitions
/// retain the full checked `transition` sequence.
fn scan_spv_transition<I: I2c>(bus: &mut I, from: u8, to: u8) -> Result<(), Error<I::Error>> {
    let [output0, output1] = read_pair(bus, 0x02).map_err(Error::Bus)?;
    if output0 & DISPLAY0 != from || output1 & CLOCK_GATE != CLOCK_GATE {
        return Err(Error::ControlMismatch);
    }
    let [direction0, direction1] = read_pair(bus, 0x06).map_err(Error::Bus)?;
    if direction0 & (DISPLAY0 | PGOOD) != PGOOD || direction1 & CLOCK_GATE != 0 {
        return Err(Error::ControlMismatch);
    }
    let [input0, input1] = read_pair(bus, 0x00).map_err(Error::Bus)?;
    if input0 & DISPLAY0 != from || input0 & PGOOD == 0 || input1 & CLOCK_GATE != CLOCK_GATE {
        return Err(Error::ControlMismatch);
    }
    let value = (output0 & !DISPLAY0) | to;
    bus.write(EXPANDER_ADDRESS, &[2, value])
        .map_err(Error::Bus)?;
    let [output0, output1] = read_pair(bus, 0x02).map_err(Error::Bus)?;
    if output0 != value || output1 & CLOCK_GATE != CLOCK_GATE {
        return Err(Error::ControlMismatch);
    }
    let [input0, input1] = read_pair(bus, 0x00).map_err(Error::Bus)?;
    if input0 & DISPLAY0 != to || input0 & PGOOD == 0 || input1 & CLOCK_GATE != CLOCK_GATE {
        return Err(Error::ControlMismatch);
    }
    Ok(())
}

/// Only the owning frame scanner may toggle SPV in the fully enabled state.
/// Require the opposite starting level and preserve every other latch bit.
pub(super) fn set_scan_spv<I: I2c>(bus: &mut I, high: bool) -> Result<(), Error<I::Error>> {
    let full = BIASED | OE;
    let low = full & !0x04;
    let (from, to) = if high { (low, full) } else { (full, low) };
    scan_spv_transition(bus, from, to)
}

fn scan_spv_transition_armed<I: I2c, L: IrqLine>(
    bus: &mut I,
    supervisor: &mut PgoodSupervisor<L>,
    from: u8,
    to: u8,
) -> Result<(), Error<I::Error>> {
    line_event(supervisor.line_check(MonitorPhase::SpvPre))?;
    let [output0, output1] = read_pair(bus, 0x02).map_err(Error::Bus)?;
    if output0 & DISPLAY0 != from || output1 & CLOCK_GATE != CLOCK_GATE {
        return Err(Error::ControlMismatch);
    }
    let [direction0, direction1] = read_pair(bus, 0x06).map_err(Error::Bus)?;
    if direction0 & (DISPLAY0 | PGOOD) != PGOOD || direction1 & CLOCK_GATE != 0 {
        return Err(Error::ControlMismatch);
    }
    let input = supervisor
        .read_input_checked(bus, MonitorPhase::SpvInputPre)
        .map_err(Error::Supervision)?;
    if input[0] & DISPLAY0 != from || input[0] & PGOOD == 0 || input[1] & CLOCK_GATE != CLOCK_GATE {
        return Err(Error::ControlMismatch);
    }
    line_event(supervisor.line_check(MonitorPhase::SpvPre))?;
    let value = (output0 & !DISPLAY0) | to;
    bus.write(EXPANDER_ADDRESS, &[2, value])
        .map_err(Error::Bus)?;
    line_event(supervisor.line_check(MonitorPhase::SpvPost))?;
    let [output0, output1] = read_pair(bus, 0x02).map_err(Error::Bus)?;
    if output0 != value || output1 & CLOCK_GATE != CLOCK_GATE {
        return Err(Error::ControlMismatch);
    }
    let input = supervisor
        .read_input_checked(bus, MonitorPhase::SpvInputPost)
        .map_err(Error::Supervision)?;
    if input[0] & DISPLAY0 != to || input[0] & PGOOD == 0 || input[1] & CLOCK_GATE != CLOCK_GATE {
        return Err(Error::ControlMismatch);
    }
    line_event(supervisor.line_check(MonitorPhase::SpvPost))
}

/// Monitored SPV transition for an armed IRQ-shadow session. The baseline
/// six-transaction path remains unchanged for polled mode and comparisons.
pub(crate) fn set_scan_spv_armed<I: I2c, L: IrqLine>(
    bus: &mut I,
    supervisor: &mut PgoodSupervisor<L>,
    high: bool,
) -> Result<(), Error<I::Error>> {
    let full = BIASED | OE;
    let low = full & !0x04;
    let (from, to) = if high { (low, full) } else { (full, low) };
    scan_spv_transition_armed(bus, supervisor, from, to)
}

enum RampStage {
    Begin,
    AwaitPoll {
        start: u64,
        done: u32,
        last_pg: Option<u8>,
    },
    AwaitSettle {
        start: u64,
        last_pg: Option<u8>,
    },
    AwaitVerify {
        start: u64,
        last_pg: Option<u8>,
    },
    Finished,
}

/// Resumable checked bias ramp. Poll waits only at the existing 1 ms poll,
/// settle and final verify intervals; the absolute 500 ms startup deadline is
/// checked before and after sampling and again before VCOM and completion, so
/// a late wake cannot extend the energized deadline unnoticed. The blocking
/// driver and event/async drivers share this implementation.
pub(crate) struct RampMachine {
    stage: RampStage,
}

impl RampMachine {
    pub(crate) fn new() -> Self {
        Self {
            stage: RampStage::Begin,
        }
    }

    fn run_iteration<I: I2c>(
        bus: &mut I,
        requested: u8,
        start: u64,
        last_pg: &mut Option<u8>,
        now_ms: &mut impl FnMut() -> u64,
    ) -> Result<bool, Error<I::Error>> {
        check_deadline(start, now_ms(), *last_pg)?;
        let before = snapshot(bus, requested)?;
        let pg = read(bus, PG)?;
        *last_pg = Some(pg);
        faults(bus)?;
        let after = snapshot(bus, requested)?;
        check_deadline(start, now_ms(), *last_pg)?;
        Ok(pg == READY_PG && (before.port0.input & after.port0.input & PGOOD != 0))
    }

    pub(crate) fn poll<I: I2c>(
        &mut self,
        bus: &mut I,
        now_ms: &mut impl FnMut() -> u64,
    ) -> Step<Result<(), Error<I::Error>>> {
        let requested = WAKE | SCAN_MODE | REQUEST;
        match mem::replace(&mut self.stage, RampStage::Finished) {
            RampStage::Begin => {
                let prelude = (|| -> Result<u64, Error<I::Error>> {
                    logic::verify_refresh_logic(bus).map_err(Error::Logic)?;
                    faults(bus)?;
                    let mode = WAKE | SCAN_MODE;
                    transition(bus, WAKE, mode, false)?;
                    let start = now_ms();
                    transition(bus, mode, requested, false)?;
                    Ok(start)
                })();
                let start = match prelude {
                    Ok(start) => start,
                    Err(error) => return Step::Done(Err(error)),
                };
                let mut last_pg = None;
                match Self::run_iteration(bus, requested, start, &mut last_pg, now_ms) {
                    Ok(true) => {
                        self.stage = RampStage::AwaitSettle { start, last_pg };
                        Step::Wait(WaitRequest {
                            phase: WaitPhase::RampSettle,
                            milliseconds: 1,
                        })
                    }
                    Ok(false) => {
                        self.stage = RampStage::AwaitPoll {
                            start,
                            done: 1,
                            last_pg,
                        };
                        Step::Wait(WaitRequest {
                            phase: WaitPhase::RampPoll,
                            milliseconds: 1,
                        })
                    }
                    Err(error) => Step::Done(Err(error)),
                }
            }
            RampStage::AwaitPoll {
                start,
                done,
                mut last_pg,
            } => {
                if done >= STARTUP_MS as u32 {
                    return Step::Done(Err(Error::Timeout { last_pg }));
                }
                match Self::run_iteration(bus, requested, start, &mut last_pg, now_ms) {
                    Ok(true) => {
                        self.stage = RampStage::AwaitSettle { start, last_pg };
                        Step::Wait(WaitRequest {
                            phase: WaitPhase::RampSettle,
                            milliseconds: 1,
                        })
                    }
                    Ok(false) => {
                        self.stage = RampStage::AwaitPoll {
                            start,
                            done: done + 1,
                            last_pg,
                        };
                        Step::Wait(WaitRequest {
                            phase: WaitPhase::RampPoll,
                            milliseconds: 1,
                        })
                    }
                    Err(error) => Step::Done(Err(error)),
                }
            }
            RampStage::AwaitSettle { start, last_pg } => {
                let result = (|| -> Result<(), Error<I::Error>> {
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
                    check_deadline(start, now_ms(), last_pg)?;
                    transition(bus, requested, requested | VCOM, true)
                })();
                match result {
                    Ok(()) => {
                        self.stage = RampStage::AwaitVerify { start, last_pg };
                        Step::Wait(WaitRequest {
                            phase: WaitPhase::BiasVerify,
                            milliseconds: 1,
                        })
                    }
                    Err(error) => Step::Done(Err(error)),
                }
            }
            RampStage::AwaitVerify { start, last_pg } => {
                let result = (|| -> Result<(), Error<I::Error>> {
                    verify_bias(bus)?;
                    check_deadline(start, now_ms(), last_pg)?;
                    Ok(())
                })();
                Step::Done(result)
            }
            RampStage::Finished => Step::Done(Err(Error::ControlMismatch)),
        }
    }
}

/// Request bias only after verified refresh logic and direct-pin idle
/// establishment. The caller must handle *every* error as a possible live
/// power state, retain resources, and run transport quiescence/recovery.
/// This function never asserts OE or issues a scan clock.
pub(crate) fn ramp<I: I2c, D: DelayNs>(
    bus: &mut I,
    delay: &mut D,
    mut now_ms: impl FnMut() -> u64,
) -> Result<(), Error<I::Error>> {
    let mut machine = RampMachine::new();
    loop {
        match machine.poll(bus, &mut now_ms) {
            Step::Wait(wait) => delay.delay_ms(wait.milliseconds),
            Step::Done(result) => return result,
        }
    }
}

#[cfg(test)]
mod tests;
