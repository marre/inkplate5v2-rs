// SPDX-License-Identifier: Apache-2.0

//! Standby-only read benchmark. No register data writes or PMIC accesses.

use super::{
    CLOCK_GATE, DISPLAY0, EXPANDER_ADDRESS, PGOOD, Port, Snapshot, cold_start,
};
use embedded_hal::i2c::{I2c, Operation};

const SAMPLES: usize = 16;
const TRIALS: usize = 3;
const POINTERS: [[u8; 1]; 7] = [[0x46], [0x48], [0x02], [0x06], [0x04], [0x44], [0x00]];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct I2cBenchReport {
    pub samples_per_trial: usize,
    /// Per trial: group sizes 1 through 7, in microseconds.
    /// Group 1 is the ordinary seven independent reads. Larger groups
    /// combine the first N reads, then complete the remaining reads separately.
    pub times_us: [[u64; 7]; TRIALS],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Stage {
    Initial,
    Measure {
        group_size: usize,
        trial: usize,
        sample: usize,
    },
    Final,
}

#[derive(Debug, Eq, PartialEq)]
pub(crate) struct ReadFailure<E> {
    pub(crate) source: E,
    pub(crate) first_register: u8,
    pub(crate) register_count: usize,
}

#[derive(Debug, Eq, PartialEq)]
pub(crate) enum Error<E> {
    Bus {
        stage: Stage,
        failure: ReadFailure<E>,
        // Sum of all 48 samples per fully completed group size.
        // Entries for incomplete/unattempted sizes remain zero.
        completed_totals_us: [u64; 7],
    },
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

fn read_sample<I: I2c>(
    bus: &mut I,
    group_size: usize,
) -> Result<Sample, ReadFailure<I::Error>> {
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
    let mut operations = [
        Operation::Write(&POINTERS[0]),
        Operation::Read(&mut enabled),
        Operation::Write(&POINTERS[1]),
        Operation::Read(&mut selected),
        Operation::Write(&POINTERS[2]),
        Operation::Read(&mut output),
        Operation::Write(&POINTERS[3]),
        Operation::Read(&mut direction),
        Operation::Write(&POINTERS[4]),
        Operation::Read(&mut polarity),
        Operation::Write(&POINTERS[5]),
        Operation::Read(&mut latch),
        Operation::Write(&POINTERS[6]),
        Operation::Read(&mut input),
    ];
    // Only called with sizes 1..=7. Size 1 uses the ordinary transaction
    // pattern for every register; larger sizes group just the prefix.
    let (prefix, rest) = operations.split_at_mut(group_size * 2);
    bus.transaction(EXPANDER_ADDRESS, prefix)
        .map_err(|source| ReadFailure {
            source,
            first_register: POINTERS[0][0],
            register_count: group_size,
        })?;
    for (index, pair) in rest.as_chunks_mut::<2>().0.iter_mut().enumerate() {
        bus.transaction(EXPANDER_ADDRESS, pair)
            .map_err(|source| ReadFailure {
                source,
                first_register: POINTERS[group_size + index][0],
                register_count: 1,
            })?;
    }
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
    let mut completed_totals_us = [0; 7];
    let before = read_sample(bus, 1).map_err(|failure| Error::Bus {
        stage: Stage::Initial,
        failure,
        completed_totals_us,
    })?;
    verify(before, before)?;
    let mut times_us = [[0u64; 7]; TRIALS];
    // Finish each smaller group before attempting a larger one. Stop on
    // the first failure; never retry a transaction in an uncertain state.
    for group_size in 1..=7 {
        let mut group_total = 0u64;
        for (trial, totals) in times_us.iter_mut().enumerate() {
            for sample in 0..SAMPLES {
                let start = now_us();
                let result = read_sample(bus, group_size).map_err(|failure| Error::Bus {
                    stage: Stage::Measure {
                        group_size,
                        trial,
                        sample,
                    },
                    failure,
                    completed_totals_us,
                })?;
                let elapsed = now_us().checked_sub(start).ok_or(Error::Clock)?;
                verify(result, before)?;
                totals[group_size - 1] = totals[group_size - 1]
                    .checked_add(elapsed)
                    .ok_or(Error::Clock)?;
                group_total = group_total.checked_add(elapsed).ok_or(Error::Clock)?;
            }
        }
        completed_totals_us[group_size - 1] = group_total;
    }
    // Confirm with the ordinary read path, not the experimental transaction.
    let after = read_sample(bus, 1).map_err(|failure| Error::Bus {
        stage: Stage::Final,
        failure,
        completed_totals_us,
    })?;
    verify(after, before)?;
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
        fail_group_size: Option<usize>,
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
            assert!((2..=14).contains(&operations.len()));
            assert_eq!(operations.len() % 2, 0);
            self.calls += 1;
            if self.fail_group_size == Some(operations.len() / 2) {
                return Err(ErrorKind::Other);
            }
            for pair in operations.as_chunks_mut::<2>().0 {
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
            fail_group_size: None,
        };
        let expected = read_sample(&mut bus, 1).unwrap();
        assert_eq!(bus.calls, 7);
        assert!(expected.prepared());
        for group_size in 2..=7 {
            let previous_calls = bus.calls;
            assert_eq!(read_sample(&mut bus, group_size), Ok(expected));
            assert_eq!(bus.calls - previous_calls, 8 - group_size);
        }
        assert_eq!(bus.pairs, 49);
        for group_size in 1..=7 {
            for failure in 0..7 {
                let mut bus = Bus {
                    pairs: 0,
                    calls: 0,
                    fail_pair: Some(failure),
                    fail_group_size: None,
                };
                let (register, count) = if failure < group_size {
                    (0x46, group_size)
                } else {
                    ([0x46, 0x48, 0x02, 0x06, 0x04, 0x44, 0x00][failure], 1)
                };
                assert_eq!(
                    read_sample(&mut bus, group_size),
                    Err(ReadFailure {
                        source: ErrorKind::Other,
                        first_register: register,
                        register_count: count,
                    })
                );
                assert_eq!(bus.pairs, failure);
            }
        }
    }

    #[test]
    fn staged_benchmark_stops_at_first_failing_group_and_retains_timings() {
        let mut bus = Bus {
            pairs: 0,
            calls: 0,
            fail_pair: None,
            fail_group_size: Some(2),
        };
        let mut time = 0;
        assert_eq!(
            run(&mut bus, || {
                time += 1;
                time
            }),
            Err(Error::Bus {
                stage: Stage::Measure {
                    group_size: 2,
                    trial: 0,
                    sample: 0,
                },
                failure: ReadFailure {
                    source: ErrorKind::Other,
                    first_register: 0x46,
                    register_count: 2,
                },
                completed_totals_us: [48, 0, 0, 0, 0, 0, 0],
            })
        );
        assert_eq!(bus.calls, 344);
    }

    #[test]
    fn standby_comparison_rejects_changed_owned_bits_and_untrusted_state() {
        let mut bus = Bus {
            pairs: 0,
            calls: 0,
            fail_pair: None,
            fail_group_size: None,
        };
        let original = read_sample(&mut bus, 1).unwrap();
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
