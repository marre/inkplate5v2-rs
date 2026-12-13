// SPDX-License-Identifier: Apache-2.0

use super::*;
use embedded_hal::i2c::{ErrorKind, ErrorType, Operation};

const CONTROLS: [(Control, u8, u8); 7] = [
    (Control::Oe, 2, 1),
    (Control::Gmode, 2, 2),
    (Control::Spv, 2, 4),
    (Control::Wakeup, 2, 8),
    (Control::Pwrup, 2, 16),
    (Control::Vcom, 2, 32),
    (Control::ClockGate, 3, 1),
];

struct Bus {
    register: u8,
    value: u8,
    calls: usize,
    writes: usize,
    fail_at: Option<usize>,
    ignore_write: bool,
}

impl Bus {
    fn new(register: u8, value: u8) -> Self {
        Self {
            register,
            value,
            calls: 0,
            writes: 0,
            fail_at: None,
            ignore_write: false,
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
        assert_eq!(address, 0x20);
        let fail = self.fail_at == Some(self.calls);
        self.calls += 1;
        match operations {
            [Operation::Write(pointer), Operation::Read(data)] => {
                assert_eq!(*pointer, &[self.register]);
                assert_eq!(data.len(), 1);
                if fail {
                    return Err(ErrorKind::Other);
                }
                data[0] = self.value;
            }
            [Operation::Write(data)] => {
                assert_eq!(data.len(), 2);
                assert_eq!(data[0], self.register);
                self.writes += 1;
                // Even a failed write may have reached the device.
                if !self.ignore_write {
                    self.value = data[1];
                }
                if fail {
                    return Err(ErrorKind::Other);
                }
            }
            _ => panic!("unexpected I2C transaction"),
        }
        Ok(())
    }
}

#[test]
fn every_control_preserves_every_other_bit() {
    for (control, register, mask) in CONTROLS {
        for initial in 0..=u8::MAX {
            let mut bus = Bus::new(register, initial);
            assert_eq!(deassert_latch(&mut bus, control), Ok(()));
            assert_eq!(bus.value, initial & !mask);
            let changed = usize::from(initial & mask != 0);
            assert_eq!(bus.writes, changed);
            assert_eq!(bus.calls, 2 + changed);
        }
    }
}

#[test]
fn errors_distinguish_initial_read_write_and_verification() {
    for (fail_at, error) in [
        (0, LatchError::InitialRead(ErrorKind::Other)),
        (1, LatchError::Write(ErrorKind::Other)),
        (2, LatchError::VerifyRead(ErrorKind::Other)),
    ] {
        let mut bus = Bus::new(2, 0xff);
        bus.fail_at = Some(fail_at);
        assert_eq!(deassert_latch(&mut bus, Control::Pwrup), Err(error));
        assert_eq!(bus.calls, fail_at + 1);
        assert_eq!(bus.value, if fail_at == 0 { 0xff } else { 0xef });
    }
}

#[test]
fn ignored_write_is_not_reported_as_success() {
    let mut bus = Bus::new(2, 0xff);
    bus.ignore_write = true;
    assert_eq!(
        deassert_latch(&mut bus, Control::Vcom),
        Err(LatchError::Mismatch {
            expected: 0xdf,
            actual: 0xff,
        })
    );
}

#[test]
fn already_low_still_requires_successful_readback() {
    let mut bus = Bus::new(3, 0xfe);
    bus.fail_at = Some(1);
    assert_eq!(
        deassert_latch(&mut bus, Control::ClockGate),
        Err(LatchError::VerifyRead(ErrorKind::Other))
    );
    assert_eq!(bus.writes, 0);
}
