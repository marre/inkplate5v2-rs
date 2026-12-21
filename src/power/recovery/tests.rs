// SPDX-License-Identifier: Apache-2.0

use super::*;
use core::cell::Cell;
use embedded_hal::i2c::{ErrorKind, ErrorType, Operation};
use std::{format, vec, vec::Vec};

struct Bus {
    out0: u8,
    pull_enable: u8,
    pull_select: u8,
    out1: u8,
    direction0: u8,
    enable: u8,
    pg: u8,
    high: bool,
    events: [u8; 8],
    event_count: usize,
    pmic_writes: usize,
    samples: usize,
    active_again: bool,
    ignore_logic_write: bool,
    fail_logic_write: bool,
    fail_sleep: bool,
}

impl Bus {
    fn active() -> Self {
        Self {
            out0: 0xff,
            pull_enable: 0x55,
            pull_select: 0x2a,
            out1: 0xff,
            direction0: PGOOD,
            enable: 0x20,
            pg: 0,
            high: false,
            events: [0; 8],
            event_count: 0,
            pmic_writes: 0,
            samples: 0,
            active_again: false,
            ignore_logic_write: false,
            fail_logic_write: false,
            fail_sleep: false,
        }
    }

    fn record(&mut self, event: u8) {
        self.events[self.event_count] = event;
        self.event_count += 1;
    }

    fn events(&self) -> &[u8] {
        &self.events[..self.event_count]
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
        match operations {
            [Operation::Write(pointer), Operation::Read(data)] => {
                let registers = crate::power::test_read_registers(address, pointer, data.len());
                for (value, register) in data.iter_mut().zip(registers) {
                    *value = match (address, register) {
                        (0x20, 0) => (self.out0 & !PGOOD) | if self.high { PGOOD } else { 0 },
                        (0x20, 1 | 3) => self.out1,
                        (0x20, 2) => self.out0,
                        (0x20, 6) => self.direction0,
                        (0x20, 0x46) => self.pull_enable,
                        (0x20, 0x48) => self.pull_select,
                        (0x20, 4 | 5 | 7 | 0x44 | 0x45) => 0,
                        (0x48, 0x0f) => {
                            assert_ne!(self.out0 & 8, 0);
                            self.samples += 1;
                            self.pg
                        }
                        (0x48, 1) => {
                            assert_ne!(self.out0 & 8, 0);
                            if self.active_again && self.samples >= 2 {
                                0x21
                            } else {
                                self.enable
                            }
                        }
                        _ => panic!("unexpected register read"),
                    };
                }
            }
            [Operation::Write(data)] => {
                assert_eq!(data.len(), 2);
                match (address, data[0]) {
                    (0x20, 0x46 | 0x48) => {
                        let target = if data[0] == 0x46 {
                            &mut self.pull_enable
                        } else {
                            &mut self.pull_select
                        };
                        assert_eq!(*target & 0x7f, data[1] & 0x7f);
                        *target = data[1];
                    }
                    (0x20, 2) => {
                        assert_eq!(data[1] & !self.out0, 0);
                        self.record(data[1]);
                        if self.fail_sleep && data[1] & 8 == 0 {
                            return Err(ErrorKind::Other);
                        }
                        self.out0 = data[1];
                    }
                    (0x20, 3) => {
                        assert_eq!(data[1], self.out1 & !1);
                        self.record(0x03);
                        self.out1 = data[1];
                    }
                    (0x48, 1) => {
                        assert_eq!(data[1], 0);
                        assert_eq!(self.enable, 0x20);
                        assert_eq!(self.out0 & DISPLAY0, 8);
                        self.record(0x48);
                        self.pmic_writes += 1;
                        if !self.ignore_logic_write {
                            self.enable = 0;
                        }
                        if self.fail_logic_write {
                            return Err(ErrorKind::Other);
                        }
                    }
                    _ => panic!("unexpected register data write"),
                }
            }
            _ => panic!("unexpected transaction"),
        }
        Ok(())
    }
}

struct Delay<'a> {
    clock: &'a Cell<u64>,
    settled: bool,
}

impl DelayNs for Delay<'_> {
    fn delay_ns(&mut self, ns: u32) {
        assert_eq!(ns % 1_000_000, 0);
        let ms = u64::from(ns / 1_000_000);
        if ms == 500 {
            self.settled = true;
        }
        self.clock.set(self.clock.get() + ms);
    }
}

fn run(bus: &mut Bus) -> RecoveryReport<ErrorKind> {
    let clock = Cell::new(0);
    let mut delay = Delay {
        clock: &clock,
        settled: false,
    };
    let report = recover(bus, &mut delay, || clock.get()).unwrap();
    if report.logic.is_some() && report.rails.is_ok() && bus.pmic_writes != 0 {
        assert!(delay.settled);
    }
    report
}

#[test]
fn complete_recovery_preserves_unrelated_pins() {
    let mut bus = Bus::active();
    let report = run(&mut bus);
    assert!(report.digital_shutdown_verified());
    assert_eq!(bus.events(), &[0xf8, 0xd8, 0xc8, 0x48, 0xc0, 0x03]);
    assert_eq!(bus.out0, 0xc0);
    assert_eq!(bus.out1, 0xfe);
    assert_eq!(bus.enable, 0);
    assert_eq!(bus.pull_enable, 0x55);
    assert_eq!(bus.pull_select, 0xaa);
}

#[test]
fn timeout_never_disables_logic_but_still_attempts_containment() {
    let mut bus = Bus::active();
    bus.pg = 1;
    let report = run(&mut bus);
    assert_eq!(
        report.rails,
        Err(discharge::Error::Timeout {
            last: Some(discharge::RailStatus {
                pg: 1,
                enable: 0x20,
                pin_high: false
            })
        })
    );
    assert!(report.logic.is_none());
    assert_eq!(bus.pmic_writes, 0);
    assert_eq!(bus.events(), &[0xf8, 0xd8, 0xc8, 0xc0, 0x03]);
    assert!(!report.digital_shutdown_verified());
}

#[test]
fn fresh_sample_after_settling_blocks_unsafe_enable_write() {
    let mut bus = Bus::active();
    bus.active_again = true;
    let report = run(&mut bus);
    assert!(matches!(
        report.logic,
        Some(Err(discharge::Error::RailsNotInactive(_)))
    ));
    assert_eq!(bus.pmic_writes, 0);
    assert_eq!(bus.out0 & DISPLAY0, 0);
    assert!(!report.digital_shutdown_verified());
}

#[test]
fn unsuccessful_or_uncertain_enable_write_is_not_verified() {
    for fail_write in [false, true] {
        let mut bus = Bus::active();
        bus.ignore_logic_write = !fail_write;
        bus.fail_logic_write = fail_write;
        let report = run(&mut bus);
        if fail_write {
            assert_eq!(
                report.logic,
                Some(Err(discharge::Error::LogicWrite(ErrorKind::Other)))
            );
        } else {
            assert!(matches!(
                report.logic,
                Some(Err(discharge::Error::LogicOffUnverified(_)))
            ));
        }
        assert_eq!(bus.pmic_writes, 1);
        assert_eq!(bus.out0 & DISPLAY0, 0);
        assert_eq!(bus.out1 & CLOCK_GATE, 0);
        assert!(!report.digital_shutdown_verified());
    }
}

#[test]
fn failed_sleep_does_not_prevent_clock_gate_attempt() {
    let mut bus = Bus::active();
    bus.fail_sleep = true;
    let report = run(&mut bus);
    assert_eq!(report.sleep, Err(LatchError::Write(ErrorKind::Other)));
    assert!(report.clock.is_ok());
    assert_eq!(bus.out1 & CLOCK_GATE, 0);
    assert!(!report.digital_shutdown_verified());
}

#[test]
fn sleeping_pmic_is_not_woken_by_recovery() {
    let mut bus = Bus::active();
    bus.out0 &= !8;
    let report = run(&mut bus);
    assert_eq!(report.rails, Err(discharge::Error::UntrustedControl));
    assert_eq!(bus.samples, 0);
    assert_eq!(bus.pmic_writes, 0);
    assert!(!report.digital_shutdown_verified());
}

#[test]
fn partial_power_with_clear_enable_requires_supply_removal() {
    let mut bus = Bus::active();
    bus.pg = 0xa0;
    bus.enable = 0;
    let report = run(&mut bus);
    assert_eq!(
        report.rails,
        Err(discharge::Error::Timeout {
            last: Some(discharge::RailStatus {
                pg: 0xa0,
                enable: 0,
                pin_high: false
            })
        })
    );
    assert!(report.logic.is_none());
    assert_eq!(bus.pmic_writes, 0);
    assert_eq!(bus.events(), &[0xf8, 0xd8, 0xc8, 0xc0, 0x03]);
    assert!(!report.digital_shutdown_verified());
}

fn run_blocking_result(
    bus: &mut Bus,
) -> (
    Result<RecoveryReport<ErrorKind>, StartError<ErrorKind>>,
    u64,
) {
    let clock = Cell::new(0);
    let mut delay = Delay {
        clock: &clock,
        settled: false,
    };
    let result = recover(bus, &mut delay, || clock.get());
    (result, clock.get())
}

fn event_run(
    bus: &mut Bus,
    clock: &Cell<u64>,
    mut on_wait: impl FnMut(&WaitRequest, &mut Bus, &Cell<u64>),
) -> (
    Result<RecoveryReport<ErrorKind>, StartError<ErrorKind>>,
    Vec<WaitRequest>,
) {
    let mut machine = RecoveryMachine::new();
    let mut waits = Vec::new();
    loop {
        let mut now = || clock.get();
        match machine.poll(bus, &mut now) {
            Step::Wait(wait) => {
                waits.push(wait);
                on_wait(&wait, bus, clock);
            }
            Step::Done(result) => return (result, waits),
        }
    }
}

fn advance_wait(wait: &WaitRequest, _: &mut Bus, clock: &Cell<u64>) {
    clock.set(clock.get() + u64::from(wait.milliseconds));
}

#[test]
fn blocking_and_event_drivers_are_equivalent_across_lifecycle_outcomes() {
    let scenarios: &[fn(&mut Bus)] = &[
        |_| {},
        |bus| bus.pg = 1,
        |bus| bus.active_again = true,
        |bus| bus.fail_logic_write = true,
        |bus| bus.ignore_logic_write = true,
        |bus| bus.fail_sleep = true,
        |bus| bus.out0 &= !8,
        |bus| {
            bus.pg = 0xa0;
            bus.enable = 0;
        },
    ];
    for setup in scenarios {
        let mut blocking_bus = Bus::active();
        setup(&mut blocking_bus);
        let (blocking_result, blocking_clock) = run_blocking_result(&mut blocking_bus);

        let mut event_bus = Bus::active();
        setup(&mut event_bus);
        let clock = Cell::new(0);
        let (event_result, waits) = event_run(&mut event_bus, &clock, advance_wait);

        assert_eq!(format!("{blocking_result:?}"), format!("{event_result:?}"));
        assert_eq!(blocking_bus.events(), event_bus.events());
        assert_eq!(blocking_bus.out0, event_bus.out0);
        assert_eq!(blocking_bus.out1, event_bus.out1);
        assert_eq!(blocking_bus.enable, event_bus.enable);
        assert_eq!(blocking_bus.pull_enable, event_bus.pull_enable);
        assert_eq!(blocking_bus.pull_select, event_bus.pull_select);
        assert_eq!(blocking_bus.samples, event_bus.samples);
        assert_eq!(
            blocking_clock,
            waits
                .iter()
                .map(|wait| u64::from(wait.milliseconds))
                .sum::<u64>()
        );
    }
}

#[test]
fn event_wait_sequence_uses_only_qualified_shutdown_phases() {
    let mut bus = Bus::active();
    let clock = Cell::new(0);
    let (result, waits) = event_run(&mut bus, &clock, advance_wait);
    assert!(result.unwrap().digital_shutdown_verified());
    assert_eq!(
        waits,
        vec![
            WaitRequest {
                phase: WaitPhase::ContainmentPanelGap,
                milliseconds: 1,
            },
            WaitRequest {
                phase: WaitPhase::ContainmentVcomGap,
                milliseconds: 1,
            },
            WaitRequest {
                phase: WaitPhase::DischargePoll,
                milliseconds: discharge::POLL_MS,
            },
            WaitRequest {
                phase: WaitPhase::DischargeSettle,
                milliseconds: 500,
            },
            WaitRequest {
                phase: WaitPhase::SleepGuard,
                milliseconds: 50,
            },
        ]
    );
    assert_eq!(clock.get(), 557);
}

#[test]
fn late_discharge_wake_past_deadline_is_not_accepted() {
    let mut bus = Bus::active();
    let clock = Cell::new(0);
    let (result, waits) = event_run(&mut bus, &clock, |wait, _, clock| {
        if wait.phase == WaitPhase::DischargePoll {
            clock.set(clock.get() + discharge::BUDGET_MS);
        } else {
            clock.set(clock.get() + u64::from(wait.milliseconds));
        }
    });
    let report = result.unwrap();
    assert_eq!(report.rails, Err(discharge::Error::Timeout { last: None }));
    assert!(report.logic.is_none());
    assert_eq!(bus.samples, 0);
    assert_eq!(bus.events(), &[0xf8, 0xd8, 0xc8, 0xc0, 0x03]);
    assert_eq!(
        waits.iter().map(|wait| wait.phase).collect::<Vec<_>>(),
        vec![
            WaitPhase::ContainmentPanelGap,
            WaitPhase::ContainmentVcomGap,
            WaitPhase::DischargePoll,
            WaitPhase::SleepGuard,
        ]
    );
    assert!(!report.digital_shutdown_verified());
}

#[test]
fn late_settling_wake_still_reverifies_before_enable_clear() {
    let mut bus = Bus::active();
    bus.active_again = true;
    let clock = Cell::new(0);
    let (result, _) = event_run(&mut bus, &clock, |wait, _, clock| {
        if wait.phase == WaitPhase::DischargeSettle {
            clock.set(clock.get() + 5_000);
        } else {
            clock.set(clock.get() + u64::from(wait.milliseconds));
        }
    });
    let report = result.unwrap();
    assert!(matches!(
        report.logic,
        Some(Err(discharge::Error::RailsNotInactive(_)))
    ));
    assert_eq!(bus.pmic_writes, 0);
    assert_eq!(bus.events(), &[0xf8, 0xd8, 0xc8, 0xc0, 0x03]);
    assert_eq!(clock.get(), 5_057);
    assert!(!report.digital_shutdown_verified());
}

#[test]
fn stalled_event_clock_still_bounds_polling() {
    let mut bus = Bus::active();
    bus.enable = 0xff;
    let clock = Cell::new(0);
    let (result, waits) = event_run(&mut bus, &clock, |_, _, _| {});
    let report = result.unwrap();
    assert_eq!(
        report.rails,
        Err(discharge::Error::Timeout {
            last: Some(discharge::RailStatus {
                enable: 0xff,
                pg: 0,
                pin_high: false,
            })
        })
    );
    assert_eq!(bus.samples, 500);
    assert_eq!(waits.len(), 503);
    assert_eq!(waits[0].phase, WaitPhase::ContainmentPanelGap);
    assert_eq!(waits[1].phase, WaitPhase::ContainmentVcomGap);
    assert!(
        waits[2..502]
            .iter()
            .all(|wait| wait.phase == WaitPhase::DischargePoll && wait.milliseconds == 5)
    );
    assert_eq!(waits[502].phase, WaitPhase::SleepGuard);
    assert!(!report.digital_shutdown_verified());
}

#[test]
fn clock_regression_and_rollover_fail_closed_with_cleanup() {
    for start in [100u64, u64::MAX - 3] {
        let mut bus = Bus::active();
        let clock = Cell::new(start);
        let (result, _) = event_run(&mut bus, &clock, |wait, _, clock| {
            if wait.phase == WaitPhase::DischargePoll {
                if start == 100 {
                    clock.set(clock.get() - 3);
                } else {
                    clock.set(clock.get().wrapping_add(u64::from(wait.milliseconds)));
                }
            } else {
                clock.set(clock.get().wrapping_add(u64::from(wait.milliseconds)));
            }
        });
        let report = result.unwrap();
        assert_eq!(report.rails, Err(discharge::Error::ClockRegressed));
        assert!(report.logic.is_none());
        assert_eq!(bus.samples, 0);
        assert_eq!(bus.events(), &[0xf8, 0xd8, 0xc8, 0xc0, 0x03]);
        assert_eq!(report.clock, Ok(()));
        assert!(!report.digital_shutdown_verified());
    }
}
