// SPDX-License-Identifier: Apache-2.0

//! Qualify the open-drain PWR_GOOD input on Inkplate 5 Gen 2.
//! NXP PCAL6416A sections 7.4.7 and 7.4.8; TI TPS65186 section 8.3.8.
//! Only the owned P0.7 pull configuration may be changed.

use super::{DISPLAY0, EXPANDER_ADDRESS, Observation, PGOOD, inspect, read_register};
use embedded_hal::i2c::I2c;

const PULL_ENABLE: u8 = 0x46;
const PULL_SELECT: u8 = 0x48;
const WAKE: u8 = 0x08;

#[derive(Debug, Eq, PartialEq)]
pub(crate) enum Error<E> {
    Bus(E),
    Untrusted,
    Readback {
        register: u8,
        expected: u8,
        actual: u8,
    },
    Unqualified,
}

fn bit<I: I2c>(bus: &mut I, register: u8, high: bool) -> Result<(), Error<I::Error>> {
    let old = read_register(bus, register).map_err(Error::Bus)?;
    let expected = if high { old | PGOOD } else { old & !PGOOD };
    if old != expected {
        bus.write(EXPANDER_ADDRESS, &[register, expected])
            .map_err(Error::Bus)?;
    }
    let actual = read_register(bus, register).map_err(Error::Bus)?;
    if actual != expected {
        return Err(Error::Readback {
            register,
            expected,
            actual,
        });
    }
    Ok(())
}

/// Verify pull configuration, not the physical pin voltage. The caller
/// must independently verify direction, polarity, latching and PMIC state.
pub(super) fn verify<I: I2c>(bus: &mut I) -> Result<(), Error<I::Error>> {
    let enabled = read_register(bus, PULL_ENABLE).map_err(Error::Bus)?;
    let selected = read_register(bus, PULL_SELECT).map_err(Error::Bus)?;
    if enabled & selected & PGOOD != PGOOD {
        return Err(Error::Unqualified);
    }
    Ok(())
}

/// Change only PGOOD's pull bits in a known low-control configuration.
/// Enable only while awake. Never assert WAKEUP or any panel control.
/// A retained pull-down is disabled before changing its selection.
pub(super) fn configure<I: I2c>(bus: &mut I, enable: bool) -> Result<(), Error<I::Error>> {
    let snapshot = inspect(bus).map_err(Error::Bus)?;
    let controls = snapshot.port0.output & DISPLAY0;
    if snapshot.observation() == Observation::Unreliable
        || snapshot.port0.direction & (DISPLAY0 | PGOOD) != PGOOD
        || snapshot.port0.input & DISPLAY0 != controls
        || (controls != WAKE && (enable || controls != 0))
    {
        return Err(Error::Untrusted);
    }

    if enable {
        if read_register(bus, PULL_SELECT).map_err(Error::Bus)? & PGOOD == 0 {
            bit(bus, PULL_ENABLE, false)?;
            bit(bus, PULL_SELECT, true)?;
        }
        bit(bus, PULL_ENABLE, true)?;
        verify(bus)
    } else {
        // Normalize to disabled; leave the selection harmlessly unchanged.
        bit(bus, PULL_ENABLE, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use embedded_hal::i2c::{ErrorKind, ErrorType, Operation};

    struct Bus {
        enable: u8,
        select: u8,
        controls: u8,
        direction: u8,
        writes: usize,
        ignore: bool,
    }

    impl Bus {
        fn new() -> Self {
            Self {
                enable: 0x55,
                select: 0x2a,
                controls: WAKE,
                direction: PGOOD,
                writes: 0,
                ignore: false,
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
            match operations {
                [Operation::Write(pointer), Operation::Read(data)] => {
                    let registers = crate::power::test_read_registers(address, pointer, data.len());
                    for (value, register) in data.iter_mut().zip(registers) {
                        *value = match register {
                            0 | 2 => self.controls,
                            6 => self.direction,
                            1 | 3 | 4 | 5 | 7 | 0x44 | 0x45 => 0,
                            PULL_ENABLE => self.enable,
                            PULL_SELECT => self.select,
                            _ => panic!("unexpected register read"),
                        };
                    }
                }
                [Operation::Write(data)] => {
                    let target = match data[0] {
                        PULL_ENABLE => &mut self.enable,
                        PULL_SELECT => &mut self.select,
                        _ => panic!("unexpected write"),
                    };
                    assert_eq!(*target & !PGOOD, data[1] & !PGOOD);
                    self.writes += 1;
                    if !self.ignore {
                        *target = data[1];
                    }
                }
                _ => panic!("unexpected transaction"),
            }
            Ok(())
        }
    }

    #[test]
    fn normalizes_only_owned_bit_and_disables_before_sleep() {
        for initial in [0x55, 0xd5] {
            let mut bus = Bus::new();
            bus.enable = initial;
            assert_eq!(configure(&mut bus, true), Ok(()));
            assert_eq!(bus.enable, 0xd5);
            assert_eq!(bus.select, 0xaa);
            assert_eq!(verify(&mut bus), Ok(()));
            assert_eq!(configure(&mut bus, false), Ok(()));
            assert_eq!(bus.enable, 0x55);
            assert_eq!(verify(&mut bus), Err(Error::Unqualified));
        }
    }

    #[test]
    fn rejects_sleep_active_controls_and_output_direction() {
        for controls in [0, WAKE | 0x10, WAKE | 1] {
            let mut bus = Bus::new();
            bus.controls = controls;
            assert_eq!(configure(&mut bus, true), Err(Error::Untrusted));
            assert_eq!(bus.writes, 0);
        }
        let mut bus = Bus::new();
        bus.direction = 0;
        assert_eq!(configure(&mut bus, true), Err(Error::Untrusted));
        assert_eq!(bus.writes, 0);
    }

    #[test]
    fn ignored_write_cannot_qualify_input() {
        let mut bus = Bus::new();
        bus.ignore = true;
        assert!(matches!(
            configure(&mut bus, true),
            Err(Error::Readback { .. })
        ));
        assert_eq!(verify(&mut bus), Err(Error::Unqualified));
    }
}
