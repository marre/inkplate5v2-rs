// SPDX-License-Identifier: Apache-2.0

use super::*;
use embedded_hal::i2c::{ErrorKind, ErrorType, Operation};

struct Bus {
    out: u8,
    pull_enable: u8,
    pull_select: u8,
    gate: u8,
    enable: u8,
    pg: u8,
    writes: usize,
    pmic_reads: usize,
    fail_wake: bool,
    ignore_wake: bool,
    fail_sleep: bool,
    fail_pmic: bool,
}

impl Bus {
    fn new() -> Self {
        Self {
            out: 0xc0,
            pull_enable: 0x55,
            pull_select: 0x2a,
            gate: 0xfe,
            enable: 0,
            pg: 0,
            writes: 0,
            pmic_reads: 0,
            fail_wake: false,
            ignore_wake: false,
            fail_sleep: false,
            fail_pmic: false,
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
        match operations {
            [Operation::Write(pointer), Operation::Read(data)] => {
                let registers = crate::power::test_read_registers(address, pointer, data.len());
                for (value, register) in data.iter_mut().zip(registers) {
                    *value = match (address, register) {
                        (0x20, 0) => self.out & 0x7f,
                        (0x20, 2) => self.out,
                        (0x20, 1 | 3) => self.gate,
                        (0x20, 6) => 0x80,
                        (0x20, 7) => 0xfe,
                        (0x20, 0x46) => self.pull_enable,
                        (0x20, 0x48) => self.pull_select,
                        (0x20, 4 | 5 | 0x44 | 0x45) => 0,
                        (0x48, register) => {
                            assert_eq!(self.out & 0x3f, WAKEUP);
                            self.pmic_reads += 1;
                            if self.fail_pmic {
                                return Err(ErrorKind::Other);
                            }
                            match register {
                                1 => self.enable,
                                0x0f => self.pg,
                                _ => panic!("unexpected PMIC register"),
                            }
                        }
                        _ => panic!("unexpected register"),
                    };
                }
            }
            [Operation::Write(data)] => {
                assert_eq!(address, 0x20);
                assert_eq!(data.len(), 2);
                if data[0] == 0x46 || data[0] == 0x48 {
                    let target = if data[0] == 0x46 {
                        &mut self.pull_enable
                    } else {
                        &mut self.pull_select
                    };
                    assert_eq!(*target & 0x7f, data[1] & 0x7f);
                    *target = data[1];
                    return Ok(());
                }
                assert_eq!(data[0], 2);
                assert_eq!(data[1] & !WAKEUP, self.out & !WAKEUP);
                self.writes += 1;
                if data[1] & WAKEUP != 0 {
                    if !self.ignore_wake {
                        self.out = data[1];
                    }
                    if self.fail_wake {
                        return Err(ErrorKind::Other);
                    }
                } else {
                    if self.fail_sleep {
                        return Err(ErrorKind::Other);
                    }
                    self.out = data[1];
                }
            }
            _ => panic!("unexpected transaction"),
        }
        Ok(())
    }
}

#[derive(Default)]
struct Delay {
    guards: u8,
}

impl DelayNs for Delay {
    fn delay_ns(&mut self, ns: u32) {
        self.guards |= match ns {
            5_000_000 => 1,
            50_000_000 => 2,
            _ => panic!("unexpected guard"),
        };
    }
}

#[test]
fn standby_returns_to_sleep_without_pmic_writes() {
    let mut bus = Bus::new();
    let mut delay = Delay::default();
    let report = verify(&mut bus, &mut delay).unwrap();
    assert!(report.digital_standby_verified());
    assert_eq!(bus.out, 0xc0);
    assert_eq!(bus.gate, 0xfe);
    assert_eq!(bus.writes, 2);
    assert_eq!(bus.pmic_reads, 2);
    assert_eq!(bus.pull_enable, 0x55);
    assert_eq!(bus.pull_select, 0xaa);
    assert_eq!(delay.guards, 3);
}

#[test]
fn unprepared_controls_are_not_modified() {
    for signal in [1, 2, 4, 8, 16, 32] {
        let mut bus = Bus::new();
        bus.out |= signal;
        assert!(matches!(
            verify(&mut bus, &mut Delay::default()),
            Err(Error::NotPrepared)
        ));
        assert_eq!(bus.writes, 0);
        assert_eq!(bus.pmic_reads, 0);
    }
    let mut bus = Bus::new();
    bus.gate |= 1;
    assert!(matches!(
        verify(&mut bus, &mut Delay::default()),
        Err(Error::NotPrepared)
    ));
    assert_eq!(bus.writes, 0);
}

#[test]
fn any_enabled_rail_prevents_standby_confirmation() {
    for enable in 1..=u8::MAX {
        let mut bus = Bus::new();
        bus.enable = enable;
        let report = verify(&mut bus, &mut Delay::default()).unwrap();
        assert!(matches!(report.standby, Err(Error::UnexpectedRails(_))));
        assert!(!report.digital_standby_verified());
        assert_eq!(bus.out, 0xc0);
    }
}

#[test]
fn uncertain_wake_is_followed_by_sleep() {
    let mut bus = Bus::new();
    bus.fail_wake = true;
    let report = verify(&mut bus, &mut Delay::default()).unwrap();
    assert_eq!(report.standby, Err(Error::Bus(ErrorKind::Other)));
    assert!(report.sleep.is_ok());
    assert_eq!(bus.writes, 2);
    assert_eq!(bus.pmic_reads, 0);
    assert_eq!(bus.out, 0xc0);
    assert!(!report.digital_standby_verified());
}

#[test]
fn ignored_wake_does_not_access_pmic() {
    let mut bus = Bus::new();
    bus.ignore_wake = true;
    let report = verify(&mut bus, &mut Delay::default()).unwrap();
    assert!(matches!(report.standby, Err(Error::WakeReadback { .. })));
    assert_eq!(bus.pmic_reads, 0);
    assert!(!report.digital_standby_verified());
}

#[test]
fn pmic_read_failure_still_attempts_sleep() {
    let mut bus = Bus::new();
    bus.fail_pmic = true;
    let report = verify(&mut bus, &mut Delay::default()).unwrap();
    assert_eq!(
        report.standby,
        Err(Error::Sample(discharge::Error::Bus(ErrorKind::Other)))
    );
    assert_eq!(bus.out, 0xc0);
    assert!(!report.digital_standby_verified());
}

#[test]
fn sleep_failure_prevents_standby_confirmation() {
    let mut bus = Bus::new();
    bus.fail_sleep = true;
    let report = verify(&mut bus, &mut Delay::default()).unwrap();
    assert!(report.standby.is_ok());
    assert_eq!(report.sleep, Err(LatchError::Write(ErrorKind::Other)));
    assert!(!report.digital_standby_verified());
}
