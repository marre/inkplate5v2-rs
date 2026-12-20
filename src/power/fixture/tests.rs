// SPDX-License-Identifier: Apache-2.0

use super::*;
use core::cell::{Cell, RefCell};
use embedded_hal::i2c::{ErrorKind, ErrorType, Operation};

const GPB7: u8 = 0x80;

struct Shared {
    regs: RefCell<[u8; 0x4e]>,
    line_high: Cell<bool>,
    listening: Cell<bool>,
    sticky: Cell<u32>,
    first_cycles: Cell<u32>,
    tx: Cell<usize>,
    writes: Cell<usize>,
    fail_at: Cell<Option<usize>>,
}

impl Shared {
    fn new() -> Self {
        let mut regs = [0u8; 0x4e];
        regs[0x06] = 0x80;
        regs[0x07] = 0xfe;
        regs[0x46] = 0x00;
        regs[0x47] = 0x55;
        regs[0x48] = 0x00;
        regs[0x49] = 0x2a;
        regs[0x4a] = 0xff;
        regs[0x4b] = 0xff;
        Self {
            regs: RefCell::new(regs),
            line_high: Cell::new(true),
            listening: Cell::new(false),
            sticky: Cell::new(0),
            first_cycles: Cell::new(0),
            tx: Cell::new(0),
            writes: Cell::new(0),
            fail_at: Cell::new(None),
        }
    }

    fn update_pull_input(&self) {
        let mut regs = self.regs.borrow_mut();
        let enable = regs[PULL_ENABLE1 as usize] & GPB7 != 0;
        let select = regs[PULL_SELECT1 as usize] & GPB7 != 0;
        let old = regs[0x01] & GPB7 != 0;
        let new = enable && select;
        regs[0x01] = (regs[0x01] & !GPB7) | if new { GPB7 } else { 0 };
        let unmasked = regs[INTERRUPT_MASK1 as usize] & GPB7 == 0;
        if new != old && unmasked {
            self.line_high.set(false);
            if self.listening.get() {
                self.sticky.set(self.sticky.get().saturating_add(1));
                if self.first_cycles.get() == 0 {
                    self.first_cycles.set(100);
                }
            }
        }
    }
}

struct FixtureBus<'a>(&'a Shared);

impl ErrorType for FixtureBus<'_> {
    type Error = ErrorKind;
}

impl I2c for FixtureBus<'_> {
    fn transaction(
        &mut self,
        address: u8,
        operations: &mut [Operation<'_>],
    ) -> Result<(), Self::Error> {
        assert_eq!(address, 0x20);
        let count = self.0.tx.get() + 1;
        self.0.tx.set(count);
        if self.0.fail_at.get() == Some(count) {
            return Err(ErrorKind::Other);
        }
        match operations {
            [Operation::Write(pointer), Operation::Read(data)] => {
                assert_eq!(pointer.len(), 1);
                let start = pointer[0];
                for (i, value) in data.iter_mut().enumerate() {
                    let reg = usize::from(start) + i;
                    *value = match reg {
                        0x4c => 0,
                        0x4d => {
                            let regs = self.0.regs.borrow();
                            if regs[0x4b] & GPB7 == 0 && !self.0.line_high.get() {
                                GPB7
                            } else {
                                0
                            }
                        }
                        _ => self.0.regs.borrow()[reg],
                    };
                }
                if start == 0x00 {
                    self.0.line_high.set(true);
                }
                Ok(())
            }
            [Operation::Write(data)] => {
                assert_eq!(data.len(), 2);
                self.0.writes.set(self.0.writes.get() + 1);
                let register = data[0];
                let value = data[1];
                let mut regs = self.0.regs.borrow_mut();
                regs[usize::from(register)] = value;
                if register == PULL_ENABLE1 || register == PULL_SELECT1 {
                    drop(regs);
                    self.0.update_pull_input();
                } else if register == INTERRUPT_MASK1 && value & GPB7 != 0 {
                    self.0.line_high.set(true);
                }
                Ok(())
            }
            _ => panic!("unexpected transaction"),
        }
    }
}

struct FixtureLine<'a>(&'a Shared);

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
            high: self.0.line_high.get(),
            pending: false,
            sticky,
            first_edge_cycles: (sticky != 0 && first != 0).then_some(first),
            observed_cycles: (sticky != 0 && first != 0).then_some(first.wrapping_add(50)),
        }
    }

    fn disarm(&mut self) {
        self.0.listening.set(false);
        self.0.first_cycles.set(0);
    }
}

struct Delay;

impl DelayNs for Delay {
    fn delay_ns(&mut self, _: u32) {}
}

#[test]
fn panel_off_fixture_verifies_events_ack_arm_disarm_and_restoration() {
    let shared = Shared::new();
    let mut bus = FixtureBus(&shared);
    let mut line = FixtureLine(&shared);
    let mut delay = Delay;
    let report = run_fixture(&mut bus, &mut delay, &mut line, || 0).unwrap();
    assert_eq!(report.low_status_before, [0, GPB7]);
    assert_eq!(report.low_input[1] & GPB7, 0);
    assert_eq!(report.low_status_after, [0, 0]);
    assert!(report.low_sticky_retained >= 1);
    assert_eq!(report.low_edge_to_observe_cycles, Some(50));
    assert_eq!(report.high_status_before, [0, GPB7]);
    assert_eq!(report.high_input[1] & GPB7, GPB7);
    assert_eq!(report.high_status_after, [0, 0]);
    assert!(report.high_sticky_retained >= 1);
    assert_eq!(report.high_edge_to_observe_cycles, Some(50));
    assert!(report.disarm_active_high);
    assert!(report.disarm_active_sticky >= 1);
    assert!(report.disarm_post_high);
    assert_eq!(report.disarm_post_sticky, report.disarm_active_sticky);
    let regs = shared.regs.borrow();
    assert_eq!(regs[PULL_ENABLE1 as usize], 0x55);
    assert_eq!(regs[PULL_SELECT1 as usize], 0x2a);
    assert_eq!(regs[INTERRUPT_MASK0 as usize], 0xff);
    assert_eq!(regs[INTERRUPT_MASK1 as usize], 0xff);
    drop(regs);
    assert!(!shared.listening.get());
    assert!(shared.line_high.get());
    assert!(report.line_arm_us == 0 && report.line_disarm_us == 0);
}

#[test]
fn preflight_rejects_unsafe_or_unprepared_configuration_without_writes() {
    for case in 0..6 {
        let shared = Shared::new();
        {
            let mut regs = shared.regs.borrow_mut();
            match case {
                0 => regs[INTERRUPT_MASK0 as usize] = 0x7f,
                1 => regs[INTERRUPT_MASK1 as usize] = 0x7f,
                2 => regs[PULL_ENABLE1 as usize] |= GPB7,
                3 => regs[PULL_ENABLE1 as usize] = 0xd5,
                4 => regs[0x07] &= !GPB7,
                5 => regs[0x45] = GPB7,
                _ => unreachable!(),
            }
        }
        if case == 5 {
            shared.regs.borrow_mut()[0x45] = GPB7;
        }
        let mut bus = FixtureBus(&shared);
        let mut line = FixtureLine(&shared);
        let mut delay = Delay;
        let writes_before = shared.writes.get();
        let error = run_fixture(&mut bus, &mut delay, &mut line, || 0).unwrap_err();
        assert!(
            matches!(error.primary, FixtureFault::Precondition(_)),
            "case {case}: {:?}",
            error.primary
        );
        assert!(error.restore.is_ok());
        assert_eq!(shared.writes.get(), writes_before);
        assert!(!shared.listening.get());
    }
}

#[test]
fn fixture_bus_failure_leaves_restoration_result_and_attempts_cleanup() {
    let max = {
        let shared = Shared::new();
        let mut bus = FixtureBus(&shared);
        let mut line = FixtureLine(&shared);
        let mut delay = Delay;
        run_fixture(&mut bus, &mut delay, &mut line, || 0).unwrap();
        shared.tx.get()
    };
    for fail_at in 1..=max {
        let shared = Shared::new();
        shared.fail_at.set(Some(fail_at));
        let mut bus = FixtureBus(&shared);
        let mut line = FixtureLine(&shared);
        let mut delay = Delay;
        let error = run_fixture(&mut bus, &mut delay, &mut line, || 0).unwrap_err();
        assert!(
            matches!(error.primary, FixtureFault::Bus(ErrorKind::Other))
                || matches!(error.primary, FixtureFault::RestoreFailed),
            "fail_at {fail_at}: {:?}",
            error.primary
        );
        assert!(!shared.listening.get());
        if error.restore.is_ok() {
            let regs = shared.regs.borrow();
            assert_eq!(regs[PULL_ENABLE1 as usize], 0x55);
            assert_eq!(regs[PULL_SELECT1 as usize], 0x2a);
            assert_eq!(regs[INTERRUPT_MASK1 as usize], 0xff);
            drop(regs);
            assert!(shared.line_high.get());
        } else {
            assert!(
                matches!(
                    error.restore,
                    Err(FixtureFault::Bus(ErrorKind::Other))
                        | Err(FixtureFault::Readback { .. })
                        | Err(FixtureFault::StatusMismatch { .. })
                        | Err(FixtureFault::Precondition(_))
                        | Err(FixtureFault::LineState { .. })
                ),
                "fail_at {fail_at}: {:?}",
                error.restore
            );
        }
    }
}
