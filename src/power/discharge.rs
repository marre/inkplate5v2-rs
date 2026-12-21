// SPDX-License-Identifier: Apache-2.0

//! Read-only verification of the PMIC's digital discharge indicators.
//!
//! TI TPS65186 SLVSB04A, sections 8.3.2, 8.6.2 and 8.6.13.
//! This is not a measurement of rail voltage or a permission to rearm.

use super::{
    DISPLAY0, Observation, PGOOD, Snapshot, inspect, pgood,
    resume::{Step, WaitPhase, WaitRequest},
};
use core::mem;
use embedded_hal::{delay::DelayNs, i2c::I2c};

const ADDRESS: u8 = 0x48;
const ENABLE: u8 = 0x01;
const PG: u8 = 0x0f;
const V3P3: u8 = 0x20;
const WAKEUP: u8 = 0x08;

// Maximum programmed strobe delay: 6 + 3 * 48 * 16 = 2310 ms.
// Add the 50 ms VN interval and margin. Do not rely on cached factory
// settings following a processor reset.
pub(super) const BUDGET_MS: u64 = 2500;
pub(super) const POLL_MS: u32 = 5;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct RailStatus {
    pub(crate) enable: u8,
    pub(crate) pg: u8,
    pub(crate) pin_high: bool,
}

impl RailStatus {
    pub(crate) fn inactive_candidate(self) -> bool {
        self.enable & !V3P3 == 0 && self.pg == 0 && !self.pin_high
    }
}

#[derive(Debug, Eq, PartialEq)]
pub(crate) enum Error<E> {
    Bus(E),
    UntrustedControl,
    Pull(pgood::Error<E>),
    ClockRegressed,
    Timeout { last: Option<RailStatus> },
    RailsNotInactive(RailStatus),
    LogicWrite(E),
    LogicOffUnverified(RailStatus),
}

fn awake_with_controls_low(s: &Snapshot) -> bool {
    s.observation() != Observation::Unreliable
        && s.port0.direction & (DISPLAY0 | PGOOD) == PGOOD
        && s.port0.input & DISPLAY0 == WAKEUP
        && s.port0.output & DISPLAY0 == WAKEUP
}

fn read<I: I2c>(bus: &mut I, register: u8) -> Result<u8, Error<I::Error>> {
    let mut value = [0];
    bus.write_read(ADDRESS, &[register], &mut value)
        .map_err(Error::Bus)?;
    Ok(value[0])
}

/// Sample only an already-awake PMIC with all other display controls low.
/// Inspect before and after the PMIC reads. Never assert WAKEUP or write
/// ENABLE here, even if a failed transaction makes the state uncertain.
pub(crate) fn sample<I: I2c>(bus: &mut I) -> Result<RailStatus, Error<I::Error>> {
    let before = inspect(bus).map_err(Error::Bus)?;
    if !awake_with_controls_low(&before) {
        return Err(Error::UntrustedControl);
    }
    pgood::verify(bus).map_err(Error::Pull)?;
    let pg = read(bus, PG)?;
    let enable = read(bus, ENABLE)?;
    let after = inspect(bus).map_err(Error::Bus)?;
    if !awake_with_controls_low(&after) {
        return Err(Error::UntrustedControl);
    }
    pgood::verify(bus).map_err(Error::Pull)?;
    Ok(RailStatus {
        enable,
        pg,
        pin_high: (before.port0.input | after.port0.input) & PGOOD != 0,
    })
}

fn elapsed<E>(start: u64, now: u64) -> Result<u64, Error<E>> {
    now.checked_sub(start).ok_or(Error::ClockRegressed)
}

enum DischargeWaitStage {
    Begin,
    Polling {
        start: u64,
        polls_left: u32,
        last: Option<RailStatus>,
    },
    Finished,
}

/// Resumable bounded discharge polling. `Begin` captures the absolute
/// monotonic start time and requests the first poll wait; each resume checks
/// the absolute budget before and after the I2C sample, preserving the finite
/// iteration cap when the clock stalls and rejecting a late wake past the
/// deadline without accepting its sample. A regressing clock fails closed.
pub(crate) struct DischargeWaitMachine {
    stage: DischargeWaitStage,
}

impl DischargeWaitMachine {
    pub(crate) fn new() -> Self {
        Self {
            stage: DischargeWaitStage::Begin,
        }
    }

    pub(crate) fn poll<I: I2c>(
        &mut self,
        bus: &mut I,
        now_ms: &mut impl FnMut() -> u64,
    ) -> Step<Result<RailStatus, Error<I::Error>>> {
        match mem::replace(&mut self.stage, DischargeWaitStage::Finished) {
            DischargeWaitStage::Begin => {
                let start = now_ms();
                self.stage = DischargeWaitStage::Polling {
                    start,
                    polls_left: (BUDGET_MS / u64::from(POLL_MS)) as u32,
                    last: None,
                };
                Step::Wait(WaitRequest {
                    phase: WaitPhase::DischargePoll,
                    milliseconds: POLL_MS,
                })
            }
            DischargeWaitStage::Polling {
                start,
                polls_left,
                last,
            } => {
                // Also provides the minimum wake-to-I2C guard on the first sample.
                let elapsed_before = match elapsed::<I::Error>(start, now_ms()) {
                    Ok(ms) => ms,
                    Err(error) => return Step::Done(Err(error)),
                };
                if elapsed_before >= BUDGET_MS {
                    return Step::Done(Err(Error::Timeout { last }));
                }
                let status = match sample(bus) {
                    Ok(status) => status,
                    Err(error) => return Step::Done(Err(error)),
                };
                let last = Some(status);
                let elapsed_after = match elapsed::<I::Error>(start, now_ms()) {
                    Ok(ms) => ms,
                    Err(error) => return Step::Done(Err(error)),
                };
                if elapsed_after >= BUDGET_MS {
                    return Step::Done(Err(Error::Timeout { last }));
                }
                if status.inactive_candidate() {
                    return Step::Done(Ok(status));
                }
                let polls_left = polls_left - 1;
                if polls_left == 0 {
                    return Step::Done(Err(Error::Timeout { last }));
                }
                self.stage = DischargeWaitStage::Polling {
                    start,
                    polls_left,
                    last,
                };
                Step::Wait(WaitRequest {
                    phase: WaitPhase::DischargePoll,
                    milliseconds: POLL_MS,
                })
            }
            DischargeWaitStage::Finished => Step::Done(Err(Error::UntrustedControl)),
        }
    }
}

/// Poll after the shutdown request, with a monotonic millisecond clock.
///
/// The finite iteration limit also prevents endless polling if the clock
/// stalls. The I2C driver must independently bound each bus transaction;
/// an elapsed-time check cannot interrupt an in-flight transaction.
/// The caller still owes settling, fresh verification, logic-supply off,
/// PMIC sleep and final control checks. Prior errors remain faults.
pub(crate) fn wait<I: I2c, D: DelayNs>(
    bus: &mut I,
    delay: &mut D,
    mut now_ms: impl FnMut() -> u64,
) -> Result<RailStatus, Error<I::Error>> {
    let mut machine = DischargeWaitMachine::new();
    loop {
        match machine.poll(bus, &mut now_ms) {
            Step::Wait(wait) => delay.delay_ms(wait.milliseconds),
            Step::Done(result) => return result,
        }
    }
}

enum SettleLogicStage {
    Begin(RailStatus),
    Waiting,
    Finished,
}

/// Resumable settling wait and logic-supply removal. The 500 ms wait is
/// requested only after the candidate check; the fresh sample and full
/// enable/readback verification run after the wait, so a late wake cannot
/// skip the reverification before the ENABLE clear.
pub(crate) struct SettleLogicMachine {
    stage: SettleLogicStage,
}

impl SettleLogicMachine {
    pub(crate) fn new(before: RailStatus) -> Self {
        Self {
            stage: SettleLogicStage::Begin(before),
        }
    }

    pub(crate) fn poll<I: I2c>(&mut self, bus: &mut I) -> Step<Result<(), Error<I::Error>>> {
        let stage = mem::replace(&mut self.stage, SettleLogicStage::Finished);
        match stage {
            SettleLogicStage::Begin(before) => {
                if !before.inactive_candidate() {
                    return Step::Done(Err(Error::RailsNotInactive(before)));
                }
                self.stage = SettleLogicStage::Waiting;
                Step::Wait(WaitRequest {
                    phase: WaitPhase::DischargeSettle,
                    milliseconds: 500,
                })
            }
            SettleLogicStage::Waiting => {
                let settled = match sample(bus) {
                    Ok(status) => status,
                    Err(error) => return Step::Done(Err(error)),
                };
                if !settled.inactive_candidate() {
                    return Step::Done(Err(Error::RailsNotInactive(settled)));
                }
                if settled.enable == V3P3
                    && let Err(error) = bus.write(ADDRESS, &[ENABLE, 0])
                {
                    return Step::Done(Err(Error::LogicWrite(error)));
                }
                let off = match sample(bus) {
                    Ok(status) => status,
                    Err(error) => return Step::Done(Err(error)),
                };
                if off.enable != 0 || !off.inactive_candidate() {
                    return Step::Done(Err(Error::LogicOffUnverified(off)));
                }
                Step::Done(Ok(()))
            }
            SettleLogicStage::Finished => Step::Done(Err(Error::UntrustedControl)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use embedded_hal::i2c::{ErrorKind, ErrorType, Operation};

    struct Bus {
        controls: u8,
        pg: u8,
        enable: u8,
        pin_high: bool,
        pull_enabled: bool,
        pmic_reads: usize,
        fail_pmic: bool,
        lose_wake: bool,
    }

    impl Bus {
        fn new() -> Self {
            Self {
                controls: WAKEUP,
                pg: 0,
                enable: V3P3,
                pin_high: false,
                pull_enabled: true,
                pmic_reads: 0,
                fail_pmic: false,
                lose_wake: false,
            }
        }
    }

    impl ErrorType for Bus {
        type Error = ErrorKind;
    }

    impl I2c for Bus {
        fn transaction(
            &mut self,
            address: u8,
            operations: &mut [Operation<'_>],
        ) -> Result<(), Self::Error> {
            let [Operation::Write(pointer), Operation::Read(data)] = operations else {
                panic!("unexpected register data write");
            };
            let registers = crate::power::test_read_registers(address, pointer, data.len());
            for (value, register) in data.iter_mut().zip(registers) {
                *value = match (address, register) {
                    (0x20, 0) => self.controls | if self.pin_high { PGOOD } else { 0 },
                    (0x20, 2) => self.controls,
                    (0x20, 6) => PGOOD,
                    (0x20, 1 | 3 | 4 | 5 | 7 | 0x44 | 0x45) => 0,
                    (0x20, 0x46) => {
                        if self.pull_enabled {
                            PGOOD
                        } else {
                            0
                        }
                    }
                    (0x20, 0x48) => PGOOD,
                    (ADDRESS, register) => {
                        self.pmic_reads += 1;
                        if self.fail_pmic {
                            return Err(ErrorKind::Other);
                        }
                        if self.lose_wake {
                            self.controls = 0;
                        }
                        match register {
                            PG => self.pg,
                            ENABLE => self.enable,
                            _ => panic!("unexpected PMIC register"),
                        }
                    }
                    _ => panic!("unexpected register"),
                };
            }
            Ok(())
        }
    }

    struct Delay;

    impl DelayNs for Delay {
        fn delay_ns(&mut self, ns: u32) {
            assert_eq!(ns, POLL_MS * 1_000_000);
        }
    }

    #[test]
    fn all_enable_bits_except_logic_supply_block_inactive_candidate() {
        for enable in 0..=u8::MAX {
            let mut bus = Bus::new();
            bus.enable = enable;
            assert_eq!(
                sample(&mut bus).unwrap().inactive_candidate(),
                enable == 0 || enable == V3P3
            );
        }
    }

    #[test]
    fn both_power_good_indicators_must_be_low() {
        let mut bus = Bus::new();
        bus.pg = 1;
        assert!(!sample(&mut bus).unwrap().inactive_candidate());
        bus.pg = 0;
        bus.pin_high = true;
        assert!(!sample(&mut bus).unwrap().inactive_candidate());
        bus.pin_high = false;
        assert!(sample(&mut bus).unwrap().inactive_candidate());
    }

    #[test]
    fn unqualified_input_is_not_discharge_evidence() {
        let mut bus = Bus::new();
        bus.pull_enabled = false;
        assert_eq!(
            sample(&mut bus),
            Err(Error::Pull(pgood::Error::Unqualified))
        );
        assert_eq!(bus.pmic_reads, 0);
    }

    #[test]
    fn never_access_sleeping_or_active_control_configuration() {
        for controls in [0, WAKEUP | 0x10, WAKEUP | 0x20, WAKEUP | 1] {
            let mut bus = Bus::new();
            bus.controls = controls;
            assert_eq!(sample(&mut bus), Err(Error::UntrustedControl));
            assert_eq!(bus.pmic_reads, 0);
        }
    }

    #[test]
    fn failed_bus_or_lost_wake_cannot_confirm_discharge() {
        let mut bus = Bus::new();
        bus.fail_pmic = true;
        assert_eq!(sample(&mut bus), Err(Error::Bus(ErrorKind::Other)));
        bus.fail_pmic = false;
        bus.lose_wake = true;
        assert_eq!(sample(&mut bus), Err(Error::UntrustedControl));
    }

    #[test]
    fn polling_is_bounded_even_if_clock_stalls() {
        let mut bus = Bus::new();
        bus.enable = 0xff;
        assert_eq!(
            wait(&mut bus, &mut Delay, || 0),
            Err(Error::Timeout {
                last: Some(RailStatus {
                    enable: 0xff,
                    pg: 0,
                    pin_high: false
                })
            })
        );
        assert_eq!(bus.pmic_reads, 1000);
    }

    #[test]
    fn candidate_after_deadline_is_not_accepted() {
        let mut bus = Bus::new();
        let mut times = [0, 5, BUDGET_MS].into_iter();
        assert_eq!(
            wait(&mut bus, &mut Delay, || times.next().unwrap()),
            Err(Error::Timeout {
                last: Some(RailStatus {
                    enable: V3P3,
                    pg: 0,
                    pin_high: false
                })
            })
        );
        assert_eq!(bus.pmic_reads, 2);
    }

    #[test]
    fn successful_poll_and_regressing_clock() {
        let mut bus = Bus::new();
        assert!(
            wait(&mut bus, &mut Delay, || 10)
                .unwrap()
                .inactive_candidate()
        );
        let mut times = [10, 9].into_iter();
        assert_eq!(
            wait(&mut bus, &mut Delay, || times.next().unwrap()),
            Err(Error::ClockRegressed)
        );
    }
}
