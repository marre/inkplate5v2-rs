// SPDX-License-Identifier: Apache-2.0

use super::*;
use embedded_hal::i2c::{ErrorKind, ErrorType, Operation};

/// Script the five independent transactions, including potentially effective
/// failed writes. No hidden reads or writes are accepted by this mock.
struct SpvBus {
    before: u8,
    after: u8,
    latch: u8,
    calls: usize,
    writes: usize,
    fail_at: Option<usize>,
    corrupt: Option<(usize, usize, u8)>,
    ignore_write: bool,
}

impl SpvBus {
    fn new(high: bool, unrelated: u8) -> Self {
        let before = unrelated | if high { 0x3b } else { 0x3f };
        let after = before ^ 0x04;
        Self {
            before,
            after,
            latch: before,
            calls: 0,
            writes: 0,
            fail_at: None,
            corrupt: None,
            ignore_write: false,
        }
    }
}

impl ErrorType for SpvBus {
    type Error = ErrorKind;
}

impl I2c for SpvBus {
    fn transaction(
        &mut self,
        address: u8,
        operations: &mut [Operation<'_>],
    ) -> Result<(), Self::Error> {
        assert_eq!(address, 0x20);
        let index = self.calls;
        self.calls += 1;
        match (index, operations) {
            (0 | 3, [Operation::Write(pointer), Operation::Read(data)]) => {
                assert_eq!(*pointer, [2]);
                assert_eq!(data.len(), 2);
                data.copy_from_slice(&[self.latch, 0x81]);
                if let Some((at, port, mask)) = self.corrupt
                    && at == index
                {
                    data[port] ^= mask;
                }
            }
            (1 | 4, [Operation::Write(pointer), Operation::Read(data)]) => {
                assert_eq!(*pointer, [0]);
                assert_eq!(data.len(), 2);
                data.copy_from_slice(&[(self.latch & 0x3f) | 0x80, 0x41]);
                if let Some((at, port, mask)) = self.corrupt
                    && at == index
                {
                    data[port] ^= mask;
                }
            }
            (2, [Operation::Write(data)]) => {
                assert_eq!(*data, [2, self.after]);
                self.writes += 1;
                if !self.ignore_write {
                    self.latch = self.after;
                }
            }
            _ => panic!("unexpected SPV transaction at {index}"),
        }
        if self.fail_at == Some(index) {
            Err(ErrorKind::Other)
        } else {
            Ok(())
        }
    }
}

#[test]
fn five_transactions_preserve_every_other_latch_bit_in_both_directions() {
    for high in [false, true] {
        for unrelated in [0, 0x40, 0x80, 0xc0] {
            let mut bus = SpvBus::new(high, unrelated);
            assert_eq!(set_scan_spv(&mut bus, high), Ok(()));
            assert_eq!(bus.calls, 5);
            assert_eq!(bus.writes, 1);
            assert_eq!(bus.latch, bus.before ^ 4);
        }
    }
}

#[test]
fn every_bus_failure_is_terminal_even_after_an_effective_write() {
    for high in [false, true] {
        for index in 0..5 {
            let mut bus = SpvBus::new(high, 0xc0);
            bus.fail_at = Some(index);
            assert_eq!(
                set_scan_spv(&mut bus, high),
                Err(Error::Bus(ErrorKind::Other))
            );
            assert_eq!(bus.calls, index + 1);
            assert_eq!(bus.writes, usize::from(index >= 2));
            assert_eq!(bus.latch, if index >= 2 { bus.after } else { bus.before });
        }
    }
}

#[test]
fn rejects_bad_control_or_gate_readback_and_pgood_at_each_boundary() {
    for high in [false, true] {
        for (index, port, masks) in [
            (0, 0, 0x3f),
            (0, 1, 0x01),
            (1, 0, 0xbf),
            (1, 1, 0x01),
            (3, 0, 0xff),
            (3, 1, 0x01),
            (4, 0, 0xbf),
            (4, 1, 0x01),
        ] {
            for bit in 0..8 {
                let mask = 1 << bit;
                if masks & mask == 0 {
                    continue;
                }
                let mut bus = SpvBus::new(high, 0xc0);
                bus.corrupt = Some((index, port, mask));
                assert_eq!(
                    set_scan_spv(&mut bus, high),
                    Err(Error::ControlMismatch)
                );
                assert_eq!(bus.calls, index + 1);
                assert_eq!(bus.writes, usize::from(index >= 2));
            }
        }
    }
}

#[test]
fn ignored_write_is_not_success() {
    for high in [false, true] {
        let mut bus = SpvBus::new(high, 0xc0);
        bus.ignore_write = true;
        assert_eq!(set_scan_spv(&mut bus, high), Err(Error::ControlMismatch));
        assert_eq!(bus.calls, 4);
        assert_eq!(bus.latch, bus.before);
    }
}
