// SPDX-License-Identifier: Apache-2.0

//! Inspection and restricted output-latch containment primitives.
//!
//! The board owns the shared I2C bus. This module does not cache expander
//! registers. Reading input registers
//! can acknowledge expander interrupts, so this must remain coordinated with
//! any future expander interrupt consumer.

use embedded_hal::i2c::I2c;

const EXPANDER_ADDRESS: u8 = 0x20;
const DISPLAY0: u8 = 0x3f;
const PGOOD: u8 = 0x80;
const CLOCK_GATE: u8 = 0x01;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Port {
    input: u8,
    output: u8,
    direction: u8,
    polarity: u8,
    latch: u8,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Snapshot {
    port0: Port,
    port1: Port,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Observation {
    /// Display-related digital signals appear inactive at this instant.
    /// This does not establish that the panel is safe or ready to scan.
    InactiveCandidate,
    /// An asserted signal or an actively driven high latch was observed.
    PossiblyActive,
    /// Input interpretation is unreliable or PGOOD is configured as output.
    Unreliable,
}

impl Snapshot {
    pub(crate) fn observation(&self) -> Observation {
        self.observation_mode(false)
    }

    /// Monitored-session observation. Only the owned PGOOD input latch may be
    /// set, and only when the caller has verified an armed supervision
    /// session; every other display latch/polarity inversion stays rejected.
    pub(crate) fn observation_armed(&self) -> Observation {
        self.observation_mode(true)
    }

    fn observation_mode(&self, armed: bool) -> Observation {
        let p0 = self.port0;
        let p1 = self.port1;
        let latch_unreliable = if armed {
            p0.latch & DISPLAY0 != 0 || p0.latch & PGOOD != PGOOD
        } else {
            p0.latch & (DISPLAY0 | PGOOD) != 0
        };

        // Only board display signals are relevant; unrelated expander pins
        // must not prevent a valid observation.
        if p0.polarity & (DISPLAY0 | PGOOD) != 0
            || latch_unreliable
            || (p1.polarity | p1.latch) & CLOCK_GATE != 0
            || p0.direction & PGOOD == 0
        {
            return Observation::Unreliable;
        }

        // Configuration bits are 1 for inputs. An unused high output latch
        // behind an input is not evidence that the pad is driven high.
        if (p0.input | (p0.output & !p0.direction)) & (DISPLAY0 | PGOOD) != 0
            || (p1.input | (p1.output & !p1.direction)) & CLOCK_GATE != 0
        {
            return Observation::PossiblyActive;
        }

        Observation::InactiveCandidate
    }

    /// Minimal trust check for urgent output suppression during cleanup.
    /// It ignores PGOOD latch/input state (which may be armed or uncertain)
    /// but requires display controls still configured as outputs and no
    /// display polarity/latch inversion or clock-gate inversion.
    pub(crate) fn cleanup_trusted(&self) -> bool {
        let p0 = self.port0;
        let p1 = self.port1;
        p0.polarity & (DISPLAY0 | PGOOD) == 0
            && p0.latch & DISPLAY0 == 0
            && (p1.polarity | p1.latch) & CLOCK_GATE == 0
            && p0.direction & (DISPLAY0 | PGOOD) == PGOOD
    }
}

fn read_register<I: I2c>(bus: &mut I, register: u8) -> Result<u8, I::Error> {
    let mut value = [0];
    bus.write_read(EXPANDER_ADDRESS, &[register], &mut value)?;
    Ok(value[0])
}

// PCAL6416A Rev. 7.1, section 8.2: the second byte is the other
// register in the selected pair, not the next arbitrary register.
// Start at the port-0 address so results are ordered port 0, port 1.
fn read_pair<I: I2c>(bus: &mut I, port0_register: u8) -> Result<[u8; 2], I::Error> {
    let mut values = [0; 2];
    bus.write_read(EXPANDER_ADDRESS, &[port0_register], &mut values)?;
    Ok(values)
}

#[cfg(test)]
fn test_read_registers(address: u8, pointer: &[u8], len: usize) -> impl Iterator<Item = u8> {
    assert_eq!(pointer.len(), 1);
    let first = pointer[0];
    assert!(
        len == 1
            || (address == 0x20
                && len == 2
                && matches!(first, 0 | 2 | 4 | 6 | 0x44 | 0x46 | 0x48 | 0x4a | 0x4c))
    );
    (0..len).map(move |offset| first + offset as u8)
}

/// Inspect configuration before reading pin levels. All transactions are
/// register-pointer writes followed by reads, never register data writes.
/// This is not an atomic snapshot; a caller must exclusively own the bus
/// and recheck state during subsequent recovery and initialization.
pub(crate) fn inspect<I: I2c>(bus: &mut I) -> Result<Snapshot, I::Error> {
    let [output0, output1] = read_pair(bus, 0x02)?;
    let [direction0, direction1] = read_pair(bus, 0x06)?;
    let [polarity0, polarity1] = read_pair(bus, 0x04)?;
    let [latch0, latch1] = read_pair(bus, 0x44)?;
    let [input0, input1] = read_pair(bus, 0x00)?;

    Ok(Snapshot {
        port0: Port {
            input: input0,
            output: output0,
            direction: direction0,
            polarity: polarity0,
            latch: latch0,
        },
        port1: Port {
            input: input1,
            output: output1,
            direction: direction1,
            polarity: polarity1,
            latch: latch1,
        },
    })
}

/// Display-owned output signals only. PGOOD, battery, SD and expansion pins
/// cannot be selected by this helper.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Control {
    PanelSignals,
    QuiesceSignals,
    Oe,
    Gmode,
    Spv,
    Wakeup,
    Pwrup,
    Vcom,
    ClockGate,
}

impl Control {
    const fn latch(self) -> (u8, u8) {
        match self {
            Self::PanelSignals => (0x02, 0x07),
            Self::QuiesceSignals => (0x02, 0x03),
            Self::Oe => (0x02, 0x01),
            Self::Gmode => (0x02, 0x02),
            Self::Spv => (0x02, 0x04),
            Self::Wakeup => (0x02, 0x08),
            Self::Pwrup => (0x02, 0x10),
            Self::Vcom => (0x02, 0x20),
            Self::ClockGate => (0x03, CLOCK_GATE),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum LatchError<E> {
    InitialRead(E),
    Write(E),
    VerifyRead(E),
    Mismatch { expected: u8, actual: u8 },
}

/// Clear the selected display-owned output latch(s), preserving other bits.
///
/// This does not change direction or assert a signal. It requires exclusive
/// shared-bus ownership. A successful readback proves only the latch value,
/// not the pad level or rail voltage. This is not a shutdown sequence:
/// the future recovery controller must choose the safe ordering and handle
/// uncertain writes, timing, PMIC state and verification.
pub(crate) fn deassert_latch<I: I2c>(
    bus: &mut I,
    control: Control,
) -> Result<(), LatchError<I::Error>> {
    let (register, mask) = control.latch();
    let before = read_register(bus, register).map_err(LatchError::InitialRead)?;
    let expected = before & !mask;
    if expected != before {
        bus.write(EXPANDER_ADDRESS, &[register, expected])
            .map_err(LatchError::Write)?;
    }
    let actual = read_register(bus, register).map_err(LatchError::VerifyRead)?;
    if actual != expected {
        return Err(LatchError::Mismatch { expected, actual });
    }
    Ok(())
}

#[cfg(test)]
mod latch_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use embedded_hal::i2c::{ErrorKind, ErrorType, Operation};

    const RESET_PORT: Port = Port {
        input: 0,
        output: 0xff,
        direction: 0xff,
        polarity: 0,
        latch: 0,
    };
    const IDLE: Snapshot = Snapshot {
        port0: RESET_PORT,
        port1: RESET_PORT,
    };

    #[test]
    fn reset_latches_do_not_imply_active_power() {
        assert_eq!(IDLE.observation(), Observation::InactiveCandidate);
    }

    #[test]
    fn every_display_signal_blocks_inactive_candidate_when_asserted() {
        for mask in [1, 2, 4, 8, 16, 32, 128] {
            let mut s = IDLE;
            s.port0.input = mask;
            assert_eq!(s.observation(), Observation::PossiblyActive);
        }
        let mut s = IDLE;
        s.port1.input = CLOCK_GATE;
        assert_eq!(s.observation(), Observation::PossiblyActive);
    }

    #[test]
    fn high_output_latch_blocks_even_if_pin_reads_low() {
        let mut s = IDLE;
        s.port0.direction &= !0x10;
        assert_eq!(s.observation(), Observation::PossiblyActive);
        s.port0.output &= !0x10;
        assert_eq!(s.observation(), Observation::InactiveCandidate);
        s.port1.direction &= !CLOCK_GATE;
        assert_eq!(s.observation(), Observation::PossiblyActive);
    }

    #[test]
    fn unreliable_input_configuration_is_not_inactive() {
        let mut s = IDLE;
        s.port0.direction &= !PGOOD;
        assert_eq!(s.observation(), Observation::Unreliable);
        s = IDLE;
        s.port0.polarity = PGOOD;
        assert_eq!(s.observation(), Observation::Unreliable);
        s = IDLE;
        s.port0.latch = PGOOD;
        assert_eq!(s.observation(), Observation::Unreliable);
        s = IDLE;
        s.port1.latch = CLOCK_GATE;
        assert_eq!(s.observation(), Observation::Unreliable);
    }

    #[test]
    fn unrelated_board_signals_are_ignored() {
        let s = Snapshot {
            port0: Port {
                input: 0x40,
                output: 0x40,
                direction: 0x80,
                polarity: 0x40,
                latch: 0x40,
            },
            port1: Port {
                input: 0xfe,
                output: 0xfe,
                direction: 0,
                polarity: 0xfe,
                latch: 0xfe,
            },
        };
        assert_eq!(s.observation(), Observation::InactiveCandidate);
    }

    struct Mock {
        position: usize,
        fail_at: Option<usize>,
    }

    impl ErrorType for Mock {
        type Error = ErrorKind;
    }

    impl I2c for Mock {
        fn transaction(
            &mut self,
            address: u8,
            operations: &mut [Operation<'_>],
        ) -> Result<(), Self::Error> {
            const REGISTERS: [u8; 5] = [2, 6, 4, 0x44, 0];
            const VALUES: [[u8; 2]; 5] = [
                [0x12, 0x34],
                [0x56, 0x78],
                [0x9a, 0xbc],
                [0xde, 0xf0],
                [0x11, 0x22],
            ];
            assert_eq!(address, EXPANDER_ADDRESS);
            let [Operation::Write(pointer), Operation::Read(value)] = operations else {
                panic!("unexpected register data write or transaction");
            };
            assert_eq!(*pointer, &[REGISTERS[self.position]]);
            assert_eq!(value.len(), 2);
            let position = self.position;
            self.position += 1;
            // A failed transaction may already have returned its first byte.
            value[0] = VALUES[position][0];
            if self.fail_at == Some(position) {
                return Err(ErrorKind::Other);
            }
            value[1] = VALUES[position][1];
            Ok(())
        }
    }

    #[test]
    fn inspection_only_reads_and_propagates_each_bus_failure() {
        let mut bus = Mock {
            position: 0,
            fail_at: None,
        };
        assert_eq!(
            inspect(&mut bus),
            Ok(Snapshot {
                port0: Port {
                    input: 0x11,
                    output: 0x12,
                    direction: 0x56,
                    polarity: 0x9a,
                    latch: 0xde,
                },
                port1: Port {
                    input: 0x22,
                    output: 0x34,
                    direction: 0x78,
                    polarity: 0xbc,
                    latch: 0xf0,
                },
            })
        );
        assert_eq!(bus.position, 5);
        for position in 0..5 {
            let mut bus = Mock {
                position: 0,
                fail_at: Some(position),
            };
            assert_eq!(inspect(&mut bus), Err(ErrorKind::Other));
            assert_eq!(bus.position, position + 1);
        }
    }
}

pub(crate) mod containment;

pub(crate) mod discharge;

pub(crate) mod recovery;

mod cold_start;

mod standby;

mod logic;

mod bias;

// Error values retain complete primary and cleanup evidence; the crate is
// allocation-free, so boxing the large no_std error enums is not available.
#[allow(clippy::result_large_err)]
pub(crate) mod lifecycle;

mod pgood;

mod expander;

pub(crate) mod resume;

#[cfg(any(test, feature = "diagnostics"))]
pub(crate) mod fixture;

pub(crate) mod supervision;

// The ISR clears only the owned GPIO34 status bit through the pinned PAC;
// that narrow W1TC write is the sole unsafe operation in this module.
#[cfg(all(feature = "esp32", target_arch = "xtensa"))]
#[allow(unsafe_code)]
pub(crate) mod supervision_irq;

pub(crate) use expander::Expander;
