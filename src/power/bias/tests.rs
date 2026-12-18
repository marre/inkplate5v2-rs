// SPDX-License-Identifier: Apache-2.0

use super::*;
use core::cell::Cell;
use embedded_hal::i2c::{ErrorKind, ErrorType, Operation};

struct Bus {
    out: u8,
    gate: u8,
    pull_enable: u8,
    writes: [u8; 4],
    count: usize,
    pg_ready: bool,
    pin_ready: bool,
    fault: u8,
    lose_on_vcom: bool,
    fail_request: bool,
    missing_enable: u8,
    fail_oe: bool,
    lose_on_oe: bool,
    allow_oe: bool,
}

impl Bus {
    fn new() -> Self {
        Self {
            out: 0xc8,
            gate: 0xff,
            pull_enable: PGOOD,
            writes: [0; 4],
            count: 0,
            pg_ready: true,
            pin_ready: true,
            fault: 0,
            lose_on_vcom: false,
            fail_request: false,
            missing_enable: 0,
            fail_oe: false,
            lose_on_oe: false,
            allow_oe: false,
        }
    }

    fn ramped(&self) -> bool {
        self.out & REQUEST != 0
            && !(self.lose_on_vcom && self.out & VCOM != 0)
            && !(self.lose_on_oe && self.out & OE != 0)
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
                        (0x20, 0) => {
                            (self.out & !PGOOD)
                                | if self.ramped() && self.pin_ready {
                                    PGOOD
                                } else {
                                    0
                                }
                        }
                        (0x20, 1 | 3) => self.gate,
                        (0x20, 2) => self.out,
                        (0x20, 6) => PGOOD,
                        (0x20, 7) => 0xfe,
                        (0x20, 0x46) => self.pull_enable,
                        (0x20, 0x48) => PGOOD,
                        (0x20, 4 | 5 | 0x44 | 0x45) => 0,
                        (ADDRESS, PG) => {
                            if self.ramped() && self.pg_ready {
                                READY_PG
                            } else {
                                0
                            }
                        }
                        (ADDRESS, ENABLE) => {
                            if self.ramped() {
                                RAIL_ENABLES & !self.missing_enable
                            } else {
                                0x20
                            }
                        }
                        (ADDRESS, INT1) => self.fault,
                        (ADDRESS, INT2) => 0,
                        _ => panic!("unexpected register read"),
                    };
                }
            }
            [Operation::Write(data)] => {
                assert_eq!(address, EXPANDER_ADDRESS);
                assert_eq!(data.len(), 2);
                assert_eq!(data[0], 2);
                assert_eq!(data[1] & !DISPLAY0, 0xc0);
                if !self.allow_oe {
                    assert_eq!(data[1] & OE, 0, "OE must remain disabled");
                }
                self.writes[self.count] = data[1];
                self.count += 1;
                self.out = data[1];
                if (self.fail_request && self.out & REQUEST != 0)
                    || (self.fail_oe && self.out & OE != 0)
                {
                    return Err(ErrorKind::Other);
                }
            }
            _ => panic!("unexpected transaction"),
        }
        Ok(())
    }
}

struct Delay<'a>(&'a Cell<u64>);

impl DelayNs for Delay<'_> {
    fn delay_ns(&mut self, ns: u32) {
        assert_eq!(ns, 1_000_000);
        self.0.set(self.0.get() + 1);
    }
}

fn run(bus: &mut Bus) -> Result<(), Error<ErrorKind>> {
    let time = Cell::new(0);
    ramp(bus, &mut Delay(&time), || time.get())
}

#[test]
fn bias_ramp_leaves_oe_low() {
    let mut bus = Bus::new();
    assert_eq!(run(&mut bus), Ok(()));
    assert_eq!(bus.writes, [0xce, 0xde, 0xfe, 0]);
    assert_eq!(verify_bias(&mut bus), Ok(()));
}

#[test]
fn gate_off_prevents_bias_request() {
    let mut bus = Bus::new();
    bus.gate = 0xfe;
    assert!(matches!(run(&mut bus), Err(Error::Logic(_))));
    assert_eq!(bus.count, 0);
}

#[test]
fn either_missing_power_good_indicator_times_out_before_vcom() {
    for pin_ready in [false, true] {
        let mut bus = Bus::new();
        bus.pin_ready = pin_ready;
        bus.pg_ready = !pin_ready;
        assert_eq!(
            run(&mut bus),
            Err(Error::Timeout {
                last_pg: Some(if pin_ready { 0 } else { READY_PG })
            })
        );
        assert_eq!(bus.count, 2);
        assert_eq!(bus.out & VCOM, 0);
    }
}

#[test]
fn power_fault_blocks_ramp() {
    let mut bus = Bus::new();
    bus.fault = 0x04;
    assert_eq!(run(&mut bus), Err(Error::Fault { int1: 4, int2: 0 }));
    assert_eq!(bus.count, 0);
}

#[test]
fn loss_of_rails_after_vcom_is_not_success() {
    let mut bus = Bus::new();
    bus.lose_on_vcom = true;
    assert!(matches!(run(&mut bus), Err(Error::ControlMismatch)));
    assert_eq!(bus.count, 3);
    assert_eq!(bus.out & 1, 0);
}

#[test]
fn uncertain_request_is_an_error_not_an_off_state() {
    let mut bus = Bus::new();
    bus.fail_request = true;
    assert_eq!(run(&mut bus), Err(Error::Bus(ErrorKind::Other)));
    assert_ne!(bus.out & REQUEST, 0);
    assert_eq!(bus.out & VCOM, 0);
}

#[test]
fn stalled_clock_cannot_poll_forever() {
    let mut bus = Bus::new();
    bus.pg_ready = false;
    let time = Cell::new(0);
    assert_eq!(
        ramp(&mut bus, &mut Delay(&time), || 0),
        Err(Error::Timeout { last_pg: Some(0) })
    );
    assert_eq!(time.get(), STARTUP_MS);
}

#[test]
fn output_activation_requires_verified_bias() {
    let mut bus = Bus::new();
    bus.allow_oe = true;
    assert_eq!(enable_output(&mut bus), Err(Error::ControlMismatch));
    assert_eq!(bus.count, 0);
    assert_eq!(run(&mut bus), Ok(()));
    assert_eq!(enable_output(&mut bus), Ok(()));
    assert_eq!(bus.writes, [0xce, 0xde, 0xfe, 0xff]);
    assert_eq!(verify_output(&mut bus), Ok(()));
}

#[test]
fn loss_of_good_before_oe_prevents_write() {
    let mut bus = Bus::new();
    assert_eq!(run(&mut bus), Ok(()));
    bus.pg_ready = false;
    assert!(matches!(
        enable_output(&mut bus),
        Err(Error::RailsLost { .. })
    ));
    assert_eq!(bus.count, 3);
    assert_eq!(bus.out & OE, 0);
}

#[test]
fn uncertain_output_write_and_post_write_rail_loss_fail_closed() {
    for uncertain in [false, true] {
        let mut bus = Bus::new();
        assert_eq!(run(&mut bus), Ok(()));
        bus.allow_oe = true;
        bus.fail_oe = uncertain;
        bus.lose_on_oe = !uncertain;
        assert!(enable_output(&mut bus).is_err());
        assert_ne!(bus.out & OE, 0);
        assert_eq!(bus.count, 4);
    }
}

#[test]
fn live_checks_detect_lost_gate_control_or_power() {
    let mut bus = Bus::new();
    assert_eq!(run(&mut bus), Ok(()));
    bus.allow_oe = true;
    assert_eq!(enable_output(&mut bus), Ok(()));
    bus.gate = 0xfe;
    assert_eq!(verify_output(&mut bus), Err(Error::ControlMismatch));
    bus.gate = 0xff;
    bus.pin_ready = false;
    assert!(matches!(
        verify_output(&mut bus),
        Err(Error::RailsLost { .. })
    ));
    bus.pin_ready = true;
    bus.fault = 0x04;
    assert_eq!(
        verify_output(&mut bus),
        Err(Error::Fault { int1: 4, int2: 0 })
    );
    bus.fault = 0;
    bus.out &= !OE;
    assert_eq!(verify_output(&mut bus), Err(Error::ControlMismatch));
    assert_eq!(bus.count, 4);
}

#[test]
fn missing_logic_or_bias_enable_blocks_vcom_even_with_both_pg_good() {
    for bit in [0x20, 0x08, 0x04, 0x02, 0x01] {
        let mut bus = Bus::new();
        bus.missing_enable = bit;
        assert_eq!(
            run(&mut bus),
            Err(Error::RailsLost {
                pg: READY_PG,
                enable: RAIL_ENABLES & !bit,
            })
        );
        assert_eq!(bus.count, 2);
        assert_eq!(bus.out & VCOM, 0);
    }
}

#[test]
fn unqualified_pull_blocks_bias_and_live_checks() {
    let mut bus = Bus::new();
    bus.pull_enable = 0;
    assert!(matches!(run(&mut bus), Err(Error::Logic(_))));
    assert_eq!(bus.count, 0);

    bus.pull_enable = PGOOD;
    assert_eq!(run(&mut bus), Ok(()));
    bus.pull_enable = 0;
    assert_eq!(
        verify_bias(&mut bus),
        Err(Error::Pull(pgood::Error::Unqualified))
    );
}
