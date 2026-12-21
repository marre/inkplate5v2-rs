// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::power::supervision::LineObservation;
use core::cell::Cell;
use embedded_hal::i2c::{ErrorKind, ErrorType, Operation};

pub(crate) struct FixtureShared {
    pub(crate) high: Cell<bool>,
    pub(crate) listening: Cell<bool>,
    pub(crate) sticky: Cell<u32>,
    pub(crate) first_cycles: Cell<u32>,
}

impl FixtureShared {
    pub(crate) fn new() -> Self {
        Self {
            high: Cell::new(true),
            listening: Cell::new(false),
            sticky: Cell::new(0),
            first_cycles: Cell::new(0),
        }
    }

    fn event(&self) {
        self.high.set(false);
        if self.listening.get() {
            self.sticky.set(self.sticky.get().saturating_add(1));
            if self.first_cycles.get() == 0 {
                self.first_cycles.set(100);
            }
        }
    }

    fn ack(&self) {
        self.high.set(true);
    }
}

pub(crate) struct FixtureLine<'a>(pub(crate) &'a FixtureShared);

impl IrqLine for FixtureLine<'_> {
    fn arm(&mut self) {
        self.0.listening.set(true);
        self.0.sticky.set(0);
        self.0.first_cycles.set(0);
    }

    fn observe(&mut self) -> LineObservation {
        let sticky = self.0.sticky.get();
        let first = self.0.first_cycles.get();
        LineObservation {
            high: self.0.high.get(),
            pending: false,
            sticky,
            first_edge_cycles: (sticky != 0 && first != 0).then_some(first),
            observed_cycles: (sticky != 0 && first != 0).then_some(first.wrapping_add(50)),
        }
    }

    fn disarm(&mut self) {
        self.0.listening.set(false);
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Event {
    Idle,
    Scan,
    Stop,
}

struct TestScan<'a> {
    event: &'a Cell<Option<Event>>,
    stops: usize,
    fail_prepare: bool,
}

impl ScanControl for TestScan<'_> {
    type Error = ErrorKind;

    fn prepare(&mut self) -> Result<(), Self::Error> {
        if self.fail_prepare {
            Err(ErrorKind::Other)
        } else {
            Ok(())
        }
    }

    fn quiesce(&mut self) -> Result<(), Self::Error> {
        self.stops += 1;
        self.event.set(Some(Event::Stop));
        Ok(())
    }
}

#[allow(dead_code)]
pub(crate) struct Bus<'a> {
    event: &'a Cell<Option<Event>>,
    pub(crate) out: u8,
    pub(crate) pull_enable: u8,
    pub(crate) pull_select: u8,
    pub(crate) pull_enable1: u8,
    pub(crate) pull_select1: u8,
    input1: u8,
    fixture: Option<&'a FixtureShared>,
    fail_read_on: Option<&'a Cell<bool>>,
    fail_output_write_on: Option<&'a Cell<bool>>,
    pub(crate) gate: u8,
    pub(crate) mask0: u8,
    pub(crate) mask1: u8,
    pub(crate) latch0: u8,
    regs: [u8; 16],
    writes: usize,
    fail_read: bool,
    lose_pg: bool,
    force_pg_low: Option<&'a Cell<bool>>,
    pub(crate) forbid_bias: bool,
    pub(crate) forbid_oe: bool,
    fail_after_pwrup: bool,
    bias_requests: usize,
    vcom_requests: usize,
}

impl<'a> Bus<'a> {
    pub(crate) fn new(event: &'a Cell<Option<Event>>) -> Self {
        Self {
            event,
            out: 0xc0,
            pull_enable: 0x55,
            pull_select: 0x2a,
            pull_enable1: 0x55,
            pull_select1: 0x2a,
            input1: 0x80,
            fixture: None,
            fail_read_on: None,
            fail_output_write_on: None,
            gate: 0xfe,
            mask0: 0x80,
            mask1: 0xff,
            latch0: 0,
            regs: [0; 16],
            writes: 0,
            fail_read: false,
            lose_pg: false,
            force_pg_low: None,
            forbid_bias: false,
            forbid_oe: false,
            fail_after_pwrup: false,
            bias_requests: 0,
            vcom_requests: 0,
        }
    }

    fn pg(&self) -> bool {
        self.out & 0x10 != 0 && !self.lose_pg && !self.force_pg_low.is_some_and(|flag| flag.get())
    }

    pub(crate) fn attach_fixture(&mut self, fixture: &'a FixtureShared) {
        self.fixture = Some(fixture);
    }

    pub(crate) fn fail_read_when(&mut self, flag: &'a Cell<bool>) {
        self.fail_read_on = Some(flag);
    }

    pub(crate) fn fail_all_reads(&mut self, fail: bool) {
        self.fail_read = fail;
    }

    pub(crate) fn fail_output_write_when(&mut self, flag: &'a Cell<bool>) {
        self.fail_output_write_on = Some(flag);
    }

    fn update_fixture_input(&mut self) {
        let new = self.pull_enable1 & 0x80 != 0 && self.pull_select1 & 0x80 != 0;
        let old = self.input1 & 0x80 != 0;
        let high = self.input1 & 0x7f | if new { 0x80 } else { 0 };
        self.input1 = high;
        if new != old
            && self.mask1 & 0x80 == 0
            && let Some(fixture) = self.fixture
        {
            fixture.event();
        }
    }

    pub(crate) fn force_pg_low_on(&mut self, flag: &'a Cell<bool>) {
        self.force_pg_low = Some(flag);
    }
}

impl ErrorType for Bus<'_> {
    type Error = ErrorKind;
}

impl I2c for Bus<'_> {
    fn transaction(
        &mut self,
        address: u8,
        operations: &mut [Operation<'_>],
    ) -> Result<(), Self::Error> {
        match operations {
            [Operation::Write(pointer), Operation::Read(data)] => {
                if self.fail_read || self.fail_read_on.is_some_and(Cell::get) {
                    return Err(ErrorKind::Other);
                }
                let registers = crate::power::test_read_registers(address, pointer, data.len());
                for (value, register) in data.iter_mut().zip(registers) {
                    *value = match (address, register) {
                        (0x20, 0) => (self.out & 0x7f) | if self.pg() { 0x80 } else { 0 },
                        (0x20, 2) => self.out,
                        (0x20, 1) => (self.gate & 0x7f) | (self.input1 & 0x80),
                        (0x20, 3) => self.gate,
                        (0x20, 6) => 0x80,
                        (0x20, 7) => 0xfe,
                        (0x20, 0x46) => self.pull_enable,
                        (0x20, 0x47) => self.pull_enable1,
                        (0x20, 0x48) => self.pull_select,
                        (0x20, 0x49) => self.pull_select1,
                        (0x20, 0x44) => self.latch0,
                        (0x20, 0x45) => 0,
                        (0x20, 0x4a) => self.mask0,
                        (0x20, 0x4b) => self.mask1,
                        (0x20, 0x4c) => 0,
                        (0x20, 0x4d) => {
                            if self.mask1 & 0x80 == 0
                                && self.fixture.is_some_and(|fixture| !fixture.high.get())
                            {
                                0x80
                            } else {
                                0
                            }
                        }
                        (0x20, 4 | 5) => 0,
                        (0x48, 0x0f) => {
                            assert_ne!(self.out & 8, 0);
                            if self.pg() { 0xfa } else { 0 }
                        }
                        (0x48, 1) if self.out & 0x10 != 0 => 0x3f,
                        (0x48, register) => {
                            assert_ne!(self.out & 8, 0);
                            self.regs[usize::from(register)]
                        }
                        _ => panic!("unexpected register read"),
                    };
                }
                if address == 0x20
                    && pointer.first() == Some(&0x00)
                    && let Some(fixture) = self.fixture
                {
                    fixture.ack();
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
                    (0x20, 0x47) => {
                        assert_eq!(self.pull_enable1 & 0x7f, data[1] & 0x7f);
                        self.pull_enable1 = data[1];
                        self.update_fixture_input();
                    }
                    (0x20, 0x49) => {
                        assert_eq!(self.pull_select1 & 0x7f, data[1] & 0x7f);
                        self.pull_select1 = data[1];
                        self.update_fixture_input();
                    }
                    (0x20, 0x4b) => {
                        assert_eq!(self.mask1 & 0x7f, data[1] & 0x7f);
                        self.mask1 = data[1];
                        if self.mask1 & 0x80 != 0
                            && let Some(fixture) = self.fixture
                        {
                            fixture.ack();
                        }
                    }
                    (0x20, 2) => {
                        if let Some(flag) = self.fail_output_write_on
                            && flag.get()
                        {
                            flag.set(false);
                            return Err(ErrorKind::Other);
                        }
                        if self.forbid_bias {
                            assert_eq!(data[1] & 0x37, 0, "logic test asserted panel controls");
                        }
                        if self.forbid_oe {
                            assert_eq!(data[1] & 1, 0, "bias check asserted OE");
                        }
                        if data[1] & !self.out & 0x20 != 0 {
                            // VCOM request only after bias enable.
                            self.vcom_requests += 1;
                        }
                        let request = data[1] & !self.out & 0x10 != 0;
                        if request {
                            self.bias_requests += 1;
                            assert_eq!(self.pull_enable & self.pull_select & 0x80, 0x80);
                            assert_eq!(self.event.get(), Some(Event::Idle));
                        }
                        if data[1] & 1 != 0 && self.out & 1 == 0 && self.mask0 & 0x80 == 0 {
                            // Supervised output activation must be armed first.
                            assert_eq!(self.latch0 & 0x80, 0x80);
                        }
                        if self.out & !data[1] & 0x10 != 0 {
                            assert_eq!(self.event.get(), Some(Event::Stop));
                        }
                        self.out = data[1];
                        if request && self.fail_after_pwrup {
                            return Err(ErrorKind::Other);
                        }
                    }
                    (0x20, 0x3) => self.gate = data[1],
                    (0x20, 0x44) => {
                        assert_eq!(self.latch0 & !0x80, data[1] & !0x80);
                        self.latch0 = data[1];
                    }
                    (0x20, 0x4a) => {
                        if self.mask0 & 0x80 != 0 && data[1] & 0x80 == 0 {
                            // Unmasking PGOOD only occurs while OE is low.
                            assert_eq!(self.out & 1, 0, "armed after OE");
                        }
                        assert_eq!(self.mask0 & !0x80, data[1] & !0x80);
                        self.mask0 = data[1];
                    }
                    (0x48, register @ (1 | 9 | 11)) => {
                        assert_eq!(self.out & 0x3f, 8);
                        self.regs[usize::from(register)] = data[1];
                    }
                    _ => panic!("unexpected register write"),
                }
            }
            _ => panic!("unexpected transaction"),
        }
        Ok(())
    }
}

pub(crate) struct Delay<'a>(pub(crate) &'a Cell<u64>);

impl DelayNs for Delay<'_> {
    fn delay_ns(&mut self, ns: u32) {
        self.0.set(self.0.get() + u64::from(ns / 1_000_000));
    }
}

fn controller(event: &Cell<Option<Event>>) -> Controller<Bus<'_>, TestScan<'_>> {
    Controller::new(
        Bus::new(event),
        TestScan {
            event,
            stops: 0,
            fail_prepare: false,
        },
    )
}

#[test]
fn initialize_reaches_idle_and_blocks_double_initialization() {
    let event = Cell::new(None);
    let time = Cell::new(0);
    let mut c = controller(&event);
    let mut delay = Delay(&time);
    assert!(c.initialize(&mut delay, || time.get()).is_ok());
    assert_eq!(c.state(), State::Idle);
    assert!(matches!(
        c.initialize(&mut delay, || time.get()),
        Err(InitError::InvalidState(State::Idle))
    ));
}

#[test]
fn failed_initialization_retains_resources_and_blocks_restart() {
    let event = Cell::new(None);
    let time = Cell::new(0);
    let mut c = controller(&event);
    c.bus.fail_read = true;
    assert!(matches!(
        c.initialize(&mut Delay(&time), || time.get()),
        Err(InitError::Inspect(ErrorKind::Other))
    ));
    assert_eq!(c.state(), State::Faulted);
    assert_eq!(c.bus.writes, 0);
    assert!(matches!(
        c.initialize(&mut Delay(&time), || time.get()),
        Err(InitError::InvalidState(State::Faulted))
    ));
}

#[test]
fn failed_scan_preparation_retains_faulted_state() {
    let event = Cell::new(None);
    let time = Cell::new(0);
    let mut c = controller(&event);
    c.scan.fail_prepare = true;
    assert!(matches!(
        c.initialize(&mut Delay(&time), || time.get()),
        Err(InitError::Scan(ErrorKind::Other))
    ));
    assert_eq!(c.state(), State::Faulted);
}
