// SPDX-License-Identifier: Apache-2.0

use super::*;
use core::cell::Cell;
use embedded_hal::i2c::{ErrorKind, ErrorType, Operation};

struct Bus {
    out: u8,
    pull_enable: u8,
    pull_select: u8,
    gate: u8,
    regs: [u8; 16],
    writes: usize,
    logic_writes: usize,
    ignore_order: bool,
    fail_enable: bool,
    ignore_enable: bool,
    refresh: bool,
    ignore_gate: bool,
}

impl Bus {
    fn new() -> Self {
        let mut regs = [0; 16];
        regs[usize::from(VCOM2)] = 1;
        regs[usize::from(UP_DELAY)] = 0xa5;
        regs[usize::from(DOWN_DELAY)] = 0x5a;
        Self {
            out: 0xc0,
            pull_enable: 0x55,
            pull_select: 0x2a,
            gate: 0xfe,
            regs,
            writes: 0,
            logic_writes: 0,
            ignore_order: false,
            fail_enable: false,
            ignore_enable: false,
            refresh: false,
            ignore_gate: false,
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
                        (0x20, 1 | 3) => self.gate,
                        (0x20, 2) => self.out,
                        (0x20, 6) => 0x80,
                        (0x20, 7) => 0xfe,
                        (0x20, 0x46) => self.pull_enable,
                        (0x20, 0x48) => self.pull_select,
                        (0x20, 4 | 5 | 0x44 | 0x45) => 0,
                        (ADDRESS, register) => {
                            assert_eq!(self.out & 0x3f, 8);
                            self.regs[usize::from(register)]
                        }
                        _ => panic!("unexpected register read"),
                    };
                }
            }
            [Operation::Write(data)] => {
                assert_eq!(data.len(), 2);
                self.writes += 1;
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
                        assert_eq!(data[1] & !8, 0xc0);
                        if data[1] & 8 != 0 && self.refresh {
                            assert_eq!(self.gate & CLOCK_GATE, CLOCK_GATE);
                        }
                        self.out = data[1];
                    }
                    (0x20, 3) => {
                        assert!(data[1] == 0xfe || (self.refresh && data[1] == 0xff));
                        if !self.ignore_gate {
                            self.gate = data[1];
                        }
                    }
                    (ADDRESS, UP_ORDER | DOWN_ORDER) => {
                        assert_eq!(self.out & 0x3f, 8);
                        if !self.ignore_order {
                            self.regs[usize::from(data[0])] = data[1];
                        }
                    }
                    (ADDRESS, ENABLE) => {
                        assert_eq!(self.out & 0x3f, 8);
                        if data[1] == LOGIC_ONLY {
                            assert_eq!(self.gate & CLOCK_GATE, u8::from(self.refresh));
                        }
                        assert!(data[1] == 0 || data[1] == LOGIC_ONLY);
                        if data[1] == LOGIC_ONLY {
                            self.logic_writes += 1;
                            assert_eq!(self.regs[usize::from(UP_ORDER)], 0xe4);
                            assert_eq!(self.regs[usize::from(DOWN_ORDER)], 0x1b);
                            if !self.ignore_enable {
                                self.regs[usize::from(ENABLE)] = data[1];
                            }
                            if self.fail_enable {
                                return Err(ErrorKind::Other);
                            }
                        } else {
                            self.regs[usize::from(ENABLE)] = 0;
                        }
                    }
                    _ => panic!("unexpected register write"),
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
        self.0.set(self.0.get() + u64::from(ns / 1_000_000));
    }
}

fn run(bus: &mut Bus) -> Result<discharge::RailStatus, EnableError<ErrorKind>> {
    let clock = Cell::new(0);
    enable(bus, &mut Delay(&clock), || clock.get())
}

#[test]
fn logic_only_preserves_factory_values_and_leaves_scan_disabled() {
    let mut bus = Bus::new();
    let result = run(&mut bus);
    assert!(matches!(result, Ok(status) if status.enable == LOGIC_ONLY));
    assert_eq!(bus.out, 0xc8);
    assert_eq!(bus.gate, 0xfe);
    assert_eq!(bus.regs[usize::from(VCOM2)], 1);
    assert_eq!(bus.regs[usize::from(UP_DELAY)], 0xa5);
    assert_eq!(bus.regs[usize::from(DOWN_DELAY)], 0x5a);
    assert_eq!(bus.logic_writes, 1);
    assert_eq!(bus.pull_enable, 0xd5);
    assert_eq!(bus.pull_select, 0xaa);
}

#[test]
fn active_initial_state_is_not_modified() {
    let mut bus = Bus::new();
    bus.out |= 0x10;
    assert!(matches!(
        run(&mut bus),
        Err(EnableError::BeforeWake(Error::NotPrepared))
    ));
    assert_eq!(bus.writes, 0);
}

#[test]
fn invalid_vcom_mode_or_ignored_order_blocks_logic_enable() {
    for invalid_mode in [false, true] {
        let mut bus = Bus::new();
        if invalid_mode {
            bus.regs[usize::from(VCOM2)] = 0x81;
        } else {
            bus.ignore_order = true;
        }
        match run(&mut bus) {
            Err(EnableError::AfterWake { primary, cleanup }) => {
                assert!(matches!(
                    primary,
                    Error::VcomMode(_) | Error::SequencerReadback { .. }
                ));
                assert!(cleanup.is_ok_and(|r| r.digital_shutdown_verified()));
            }
            _ => panic!("expected failed setup and recovery"),
        }
        assert_eq!(bus.logic_writes, 0);
        assert_eq!(bus.out, 0xc0);
    }
}

#[test]
fn failed_or_ignored_enable_is_contained_and_never_reported_ready() {
    for uncertain in [false, true] {
        let mut bus = Bus::new();
        bus.ignore_enable = !uncertain;
        bus.fail_enable = uncertain;
        match run(&mut bus) {
            Err(EnableError::AfterWake { primary, cleanup }) => {
                assert!(matches!(primary, Error::Bus(_) | Error::UnexpectedRails(_)));
                assert!(cleanup.is_ok_and(|r| r.digital_shutdown_verified()));
            }
            _ => panic!("expected failed activation and recovery"),
        }
        assert_eq!(bus.logic_writes, 1);
        assert_eq!(bus.regs[usize::from(ENABLE)], 0);
        assert_eq!(bus.out, 0xc0);
    }
}

#[test]
fn refresh_gate_is_enabled_before_wake_and_logic() {
    let mut bus = Bus::new();
    bus.refresh = true;
    let clock = Cell::new(0);
    let result = enable_for_refresh(&mut bus, &mut Delay(&clock), || clock.get());
    assert!(matches!(result, Ok(status) if status.enable == LOGIC_ONLY));
    assert_eq!(bus.gate, 0xff);
    assert!(verify_refresh_logic(&mut bus).is_ok());
}

#[test]
fn ignored_gate_write_prevents_wake_and_logic() {
    let mut bus = Bus::new();
    bus.refresh = true;
    bus.ignore_gate = true;
    let clock = Cell::new(0);
    let result = enable_for_refresh(&mut bus, &mut Delay(&clock), || clock.get());
    assert!(matches!(
        result,
        Err(EnableError::AfterWake {
            primary: Error::GateReadback { .. },
            ..
        })
    ));
    assert_eq!(bus.out, 0xc0);
    assert_eq!(bus.logic_writes, 0);
    assert_eq!(bus.gate, 0xfe);
}
