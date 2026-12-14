// SPDX-License-Identifier: Apache-2.0

use super::*;
use embedded_hal::i2c::{ErrorKind, ErrorType, Operation};

struct Bus {
    out0: u8,
    out1: u8,
    dir0: u8,
    dir1: u8,
    external0: u8,
    external1: u8,
    writes: [(u8, u8); 4],
    count: usize,
    calls: usize,
    fail_at: Option<usize>,
    ignore: Option<u8>,
}

impl Bus {
    fn reset() -> Self {
        Self {
            out0: 0xff,
            out1: 0xff,
            dir0: 0xff,
            dir1: 0xff,
            external0: 0,
            external1: 0,
            writes: [(0, 0); 4],
            count: 0,
            calls: 0,
            fail_at: None,
            ignore: None,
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
        assert_eq!(address, EXPANDER_ADDRESS);
        let fail = self.fail_at == Some(self.calls);
        self.calls += 1;
        match operations {
            [Operation::Write(pointer), Operation::Read(data)] => {
                if fail {
                    return Err(ErrorKind::Other);
                }
                let registers = crate::power::test_read_registers(address, pointer, data.len());
                for (value, register) in data.iter_mut().zip(registers) {
                    *value = match register {
                        0 => (self.out0 & !self.dir0) | self.external0,
                        1 => (self.out1 & !self.dir1) | self.external1,
                        2 => self.out0,
                        3 => self.out1,
                        6 => self.dir0,
                        7 => self.dir1,
                        4 | 5 | 0x44 | 0x45 => 0,
                        _ => panic!("unexpected register"),
                    };
                }
            }
            [Operation::Write(data)] => {
                assert_eq!(data.len(), 2);
                let (register, value) = (data[0], data[1]);
                self.writes[self.count] = (register, value);
                self.count += 1;
                // Direction writes must never drive a high display latch.
                if register == 6 || register == 7 {
                    assert_eq!(self.out0 & DISPLAY0, 0);
                    assert_eq!(self.out1 & CLOCK_GATE, 0);
                }
                if self.ignore != Some(register) {
                    match register {
                        2 => self.out0 = value,
                        3 => self.out1 = value,
                        6 => self.dir0 = value,
                        7 => self.dir1 = value,
                        _ => panic!("unexpected register write"),
                    }
                }
                // Failed writes may still have reached the device.
                if fail {
                    return Err(ErrorKind::Other);
                }
            }
            _ => panic!("unexpected transaction"),
        }
        Ok(())
    }
}

#[test]
fn reset_latches_are_cleared_before_directions_change() {
    let mut bus = Bus::reset();
    assert!(prepared(&prepare(&mut bus).unwrap()));
    assert_eq!(bus.writes, [(2, 0xc0), (3, 0xfe), (6, 0xc0), (7, 0xfe)]);
    assert_eq!(bus.count, 4);
}

#[test]
fn unrelated_bits_are_preserved() {
    let mut bus = Bus::reset();
    bus.out0 = 0x7f;
    bus.out1 = 0x55;
    bus.dir0 = 0xbf;
    bus.dir1 = 0xab;
    assert!(prepared(&prepare(&mut bus).unwrap()));
    assert_eq!(bus.out0, 0x40);
    assert_eq!(bus.out1, 0x54);
    assert_eq!(bus.dir0, 0x80);
    assert_eq!(bus.dir1, 0xaa);
}

#[test]
fn active_or_unreliable_state_is_read_only() {
    for pin in [1, 2, 4, 8, 16, 32, 128] {
        let mut bus = Bus::reset();
        bus.external0 = pin;
        assert_eq!(prepare(&mut bus), Err(Error::NotInactive));
        assert_eq!(bus.count, 0);
    }
    let mut bus = Bus::reset();
    bus.external1 = 1;
    assert_eq!(prepare(&mut bus), Err(Error::NotInactive));
    assert_eq!(bus.count, 0);

    let mut bus = Bus::reset();
    bus.dir0 &= !PGOOD;
    assert_eq!(prepare(&mut bus), Err(Error::NotInactive));
    assert_eq!(bus.count, 0);
}

#[test]
fn every_transaction_failure_stops_preparation() {
    let mut bus = Bus::reset();
    prepare(&mut bus).unwrap();
    let calls = bus.calls;
    for fail_at in 0..calls {
        let mut bus = Bus::reset();
        bus.fail_at = Some(fail_at);
        assert_eq!(prepare(&mut bus), Err(Error::Bus(ErrorKind::Other)));
        assert_eq!(bus.calls, fail_at + 1);
    }
}

#[test]
fn ignored_latch_write_never_reaches_direction_writes() {
    for register in [2, 3] {
        let mut bus = Bus::reset();
        bus.ignore = Some(register);
        assert!(matches!(prepare(&mut bus), Err(Error::Readback { .. })));
        assert_eq!(bus.dir0, 0xff);
        assert_eq!(bus.dir1, 0xff);
    }
}

#[test]
fn already_prepared_state_requires_no_writes() {
    let mut bus = Bus::reset();
    prepare(&mut bus).unwrap();
    bus.count = 0;
    assert!(prepared(&prepare(&mut bus).unwrap()));
    assert_eq!(bus.count, 0);
}
