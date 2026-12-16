// SPDX-License-Identifier: Apache-2.0

//! Standby-only read benchmark. No register data writes or PMIC accesses.

use super::{
    CLOCK_GATE, DISPLAY0, EXPANDER_ADDRESS, PGOOD, Port, Snapshot, cold_start, inspect,
    read_register,
};
use embedded_hal::i2c::{I2c, Operation};

const SAMPLES: usize = 16;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct I2cBenchReport {
    pub samples_per_trial: usize,
    /// Separate reads, then grouped repeated-start reads, in microseconds.
    pub times_us: [[u64; 2]; 3],
}

#[derive(Debug, Eq, PartialEq)]
pub(crate) enum Error<E> {
    Bus(E),
    UntrustedStandby,
    ChangedControls,
    Clock,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Sample {
    pull_enable: u8,
    pull_select: u8,
    snapshot: Snapshot,
}

impl Sample {
    fn prepared(&self) -> bool {
        cold_start::prepared(&self.snapshot) && self.pull_enable & PGOOD == 0
    }

    fn owned_bits(&self) -> [u8; 12] {
        let p0 = self.snapshot.port0;
        let p1 = self.snapshot.port1;
        let mask = DISPLAY0 | PGOOD;
        [
            self.pull_enable & PGOOD,
            self.pull_select & PGOOD,
            p0.output & mask,
            p1.output & CLOCK_GATE,
            p0.direction & mask,
            p1.direction & CLOCK_GATE,
            p0.polarity & mask,
            p1.polarity & CLOCK_GATE,
            p0.latch & mask,
            p1.latch & CLOCK_GATE,
            p0.input & mask,
            p1.input & CLOCK_GATE,
        ]
    }
}

fn separate<I: I2c>(bus: &mut I) -> Result<Sample, I::Error> {
    Ok(Sample {
        pull_enable: read_register(bus, 0x46)?,
        pull_select: read_register(bus, 0x48)?,
        snapshot: inspect(bus)?,
    })
}

fn grouped<I: I2c>(bus: &mut I) -> Result<Sample, I::Error> {
    let mut enabled = [0];
    let mut selected = [0];
    let mut output = [0; 2];
    let mut direction = [0; 2];
    let mut polarity = [0; 2];
    let mut latch = [0; 2];
    let mut input = [0; 2];
    // PCAL6416A Rev. 7.1, section 8.2: successive bytes alternate
    // within a pair. Explicitly address every pair; each read still
    // has its own pointer write, repeated START and final NACK.
    // No STOP between pairs in this experimental transaction.
    bus.transaction(
        EXPANDER_ADDRESS,
        &mut [
            Operation::Write(&[0x46]),
            Operation::Read(&mut enabled),
            Operation::Write(&[0x48]),
            Operation::Read(&mut selected),
            Operation::Write(&[0x02]),
            Operation::Read(&mut output),
            Operation::Write(&[0x06]),
            Operation::Read(&mut direction),
            Operation::Write(&[0x04]),
            Operation::Read(&mut polarity),
            Operation::Write(&[0x44]),
            Operation::Read(&mut latch),
            Operation::Write(&[0x00]),
            Operation::Read(&mut input),
        ],
    )?;
    let port = |i: usize| Port {
        input: input[i],
        output: output[i],
        direction: direction[i],
        polarity: polarity[i],
        latch: latch[i],
    };
    Ok(Sample {
        pull_enable: enabled[0],
        pull_select: selected[0],
        snapshot: Snapshot {
            port0: port(0),
            port1: port(1),
        },
    })
}

fn verify<E>(sample: Sample, before: Sample) -> Result<(), Error<E>> {
    if !sample.prepared() {
        return Err(Error::UntrustedStandby);
    }
    if sample.owned_bits() != before.owned_bits() {
        return Err(Error::ChangedControls);
    }
    Ok(())
}

/// The controller must already own a verified Idle, stopped and detached
/// board. Every observation must still indicate prepared standby. Do not
/// interpret this comparison as evidence that rails are physically off.
pub(crate) fn run<I: I2c>(
    bus: &mut I,
    mut now_us: impl FnMut() -> u64,
) -> Result<I2cBenchReport, Error<I::Error>> {
    let before = separate(bus).map_err(Error::Bus)?;
    verify(before, before)?;
    let mut times_us = [[0u64; 2]; 3];
    for (trial, totals) in times_us.iter_mut().enumerate() {
        for _ in 0..SAMPLES {
            for i in 0..2 {
                let mode = (trial + i) % 2;
                let start = now_us();
                let sample = if mode == 0 {
                    separate(bus)
                } else {
                    grouped(bus)
                }
                .map_err(Error::Bus)?;
                let elapsed = now_us().checked_sub(start).ok_or(Error::Clock)?;
                verify(sample, before)?;
                totals[mode] = totals[mode].checked_add(elapsed).ok_or(Error::Clock)?;
            }
        }
    }
    // Confirm with the ordinary read path, not the experimental transaction.
    verify(separate(bus).map_err(Error::Bus)?, before)?;
    Ok(I2cBenchReport {
        samples_per_trial: SAMPLES,
        times_us,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use embedded_hal::i2c::{ErrorKind, ErrorType};

    struct Bus {
        pairs: usize,
        calls: usize,
        fail_pair: Option<usize>,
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
            assert!(matches!(operations.len(), 2 | 14));
            self.calls += 1;
            for pair in operations.chunks_exact_mut(2) {
                let [Operation::Write(pointer), Operation::Read(data)] = pair else {
                    panic!("expected pointer-only write and read");
                };
                let (register, value): (u8, &[u8]) = match self.pairs % 7 {
                    0 => (0x46, &[0x55]),
                    1 => (0x48, &[0xaa]),
                    2 => (0x02, &[0xc0, 0xfe]),
                    3 => (0x06, &[0xc0, 0xfe]),
                    4 => (0x04, &[0x40, 0x20]),
                    5 => (0x44, &[0x40, 0x10]),
                    6 => (0x00, &[0x40, 0x04]),
                    _ => unreachable!(),
                };
                assert_eq!(*pointer, &[register]);
                assert_eq!(data.len(), value.len());
                data.copy_from_slice(value);
                if self.fail_pair == Some(self.pairs) {
                    return Err(ErrorKind::Other);
                }
                self.pairs += 1;
            }
            Ok(())
        }
    }

    #[test]
    fn grouped_reads_preserve_register_order_and_full_bytes() {
        let mut bus = Bus {
            pairs: 0,
            calls: 0,
            fail_pair: None,
        };
        let expected = separate(&mut bus).unwrap();
        assert_eq!(bus.calls, 7);
        assert!(expected.prepared());
        assert_eq!(grouped(&mut bus), Ok(expected));
        assert_eq!(bus.calls, 8);
        assert_eq!(bus.pairs, 14);
        for failure in 0..7 {
            let mut bus = Bus {
                pairs: 0,
                calls: 0,
                fail_pair: Some(failure),
            };
            assert_eq!(grouped(&mut bus), Err(ErrorKind::Other));
            assert_eq!(bus.calls, 1);
            assert_eq!(bus.pairs, failure);
        }
    }

    #[test]
    fn standby_comparison_rejects_changed_owned_bits_and_untrusted_state() {
        let mut bus = Bus {
            pairs: 0,
            calls: 0,
            fail_pair: None,
        };
        let original = separate(&mut bus).unwrap();
        let mut changed = original;
        changed.pull_select ^= PGOOD;
        assert_eq!(
            verify::<ErrorKind>(changed, original),
            Err(Error::ChangedControls)
        );
        changed = original;
        changed.snapshot.port0.input |= 0x10;
        assert_eq!(
            verify::<ErrorKind>(changed, original),
            Err(Error::UntrustedStandby)
        );
        changed = original;
        changed.snapshot.port0.input ^= 0x40;
        assert_eq!(verify::<ErrorKind>(changed, original), Ok(()));
    }
}
