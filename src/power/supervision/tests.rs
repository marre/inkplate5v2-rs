// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::power::{
    bias,
    expander::{self, CachedSpvError, Expander, SpvPlan},
};
use core::cell::{Cell, RefCell};
use embedded_hal::i2c::{ErrorKind, ErrorType, I2c, Operation};

const BIASED: u8 = 0x3e;
const BIASED_OE: u8 = 0x3f;
const EXPANDER: u8 = 0x20;
const PMIC: u8 = 0x48;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum FaultKind {
    #[default]
    Por,
    StaleLatch,
    MismatchedDirection,
    MismatchedInput,
    ConcurrentOutput,
    PgoodPulse,
}

struct Shared {
    regs: RefCell<[u8; 0x4e]>,
    pmic: RefCell<[u8; 0x10]>,
    pgood_high: Cell<bool>,
    line_high: Cell<bool>,
    listening: Cell<bool>,
    pending: Cell<bool>,
    sticky: Cell<u32>,
    first_cycles: Cell<u32>,
    tx_count: Cell<usize>,
    trigger_at: Cell<Option<usize>>,
    fail_at: Cell<Option<usize>>,
    fault_at: Cell<Option<usize>>,
    fault_kind: Cell<FaultKind>,
    apply_failed_write: Cell<bool>,
    ignore_write: Cell<bool>,
    writes: Cell<usize>,
    input_reads: Cell<usize>,
    status_reads: Cell<usize>,
}

impl Shared {
    fn new() -> Self {
        let shared = Self {
            regs: RefCell::new([0; 0x4e]),
            pmic: RefCell::new([0; 0x10]),
            pgood_high: Cell::new(true),
            line_high: Cell::new(true),
            listening: Cell::new(false),
            pending: Cell::new(false),
            sticky: Cell::new(0),
            first_cycles: Cell::new(0),
            tx_count: Cell::new(0),
            trigger_at: Cell::new(None),
            fail_at: Cell::new(None),
            fault_at: Cell::new(None),
            fault_kind: Cell::new(FaultKind::default()),
            apply_failed_write: Cell::new(false),
            ignore_write: Cell::new(false),
            writes: Cell::new(0),
            input_reads: Cell::new(0),
            status_reads: Cell::new(0),
        };
        shared.set_biased(false);
        shared
    }

    fn set_biased(&self, oe: bool) {
        let mut regs = self.regs.borrow_mut();
        let out = if oe { BIASED_OE } else { BIASED };
        regs[0x00] = out | PGOOD;
        regs[0x01] = 0xff;
        regs[0x02] = out;
        regs[0x03] = 0xff;
        regs[0x04] = 0;
        regs[0x05] = 0;
        regs[0x06] = PGOOD;
        regs[0x07] = 0xfe;
        regs[PGOOD_INPUT_LATCH as usize] = 0;
        regs[PGOOD_PULL_ENABLE as usize] = PGOOD;
        regs[PGOOD_PULL_SELECT as usize] = PGOOD;
        regs[PGOOD_INTERRUPT_MASK as usize] = PGOOD;
        regs[(PGOOD_INTERRUPT_MASK + 1) as usize] = 0xff;
        regs[PGOOD_INTERRUPT_STATUS as usize] = 0;
        regs[(PGOOD_INTERRUPT_STATUS + 1) as usize] = 0;
        drop(regs);
        let mut pmic = self.pmic.borrow_mut();
        pmic[0x0f] = 0xfa;
        pmic[0x01] = 0x3f;
        pmic[0x07] = 0;
        pmic[0x08] = 0;
        drop(pmic);
        self.pgood_high.set(true);
        self.line_high.set(true);
        self.pending.set(false);
        self.sticky.set(0);
        self.first_cycles.set(0);
        self.listening.set(false);
    }

    fn sync_display_input(&self) {
        let regs = self.regs.borrow();
        let out = regs[0x02] & !PGOOD;
        let pgood = if self.pgood_high.get() { PGOOD } else { 0 };
        drop(regs);
        self.regs.borrow_mut()[0x00] = out | pgood;
    }

    fn trigger_event(&self) {
        self.pgood_high.set(false);
        let mut regs = self.regs.borrow_mut();
        regs[0x00] &= !PGOOD;
        regs[PGOOD_INTERRUPT_STATUS as usize] |= PGOOD;
        drop(regs);
        self.line_high.set(false);
        if self.listening.get() {
            self.pending.set(true);
            self.sticky.set(self.sticky.get().saturating_add(1));
            if self.first_cycles.get() == 0 {
                self.first_cycles.set(0x1234);
            }
        }
    }

    fn apply_fault(&self, kind: FaultKind) {
        match kind {
            FaultKind::Por => self.set_por(),
            FaultKind::StaleLatch => self.regs.borrow_mut()[PGOOD_INPUT_LATCH as usize] = PGOOD,
            FaultKind::MismatchedDirection => self.regs.borrow_mut()[0x06] = 0x7f,
            FaultKind::MismatchedInput => self.regs.borrow_mut()[0x00] ^= 0x01,
            FaultKind::ConcurrentOutput => self.regs.borrow_mut()[0x02] |= 0x80,
            FaultKind::PgoodPulse => {
                self.regs.borrow_mut()[PGOOD_INTERRUPT_STATUS as usize] |= PGOOD;
                if self.listening.get() {
                    self.pending.set(true);
                    self.sticky.set(self.sticky.get().saturating_add(1));
                    if self.first_cycles.get() == 0 {
                        self.first_cycles.set(0x1234);
                    }
                }
            }
        }
    }

    fn set_por(&self) {
        let mut regs = self.regs.borrow_mut();
        *regs = [0; 0x4e];
        for r in &mut regs[0..8] {
            *r = 0xff;
        }
        regs[0x04] = 0;
        regs[0x05] = 0;
        regs[0x44] = 0;
        regs[0x45] = 0;
        regs[0x46] = 0;
        regs[0x47] = 0;
        regs[0x48] = 0;
        regs[0x49] = 0;
        regs[0x4a] = 0xff;
        regs[0x4b] = 0xff;
        regs[0x4c] = 0;
        regs[0x4d] = 0;
        regs[0x00] = 0xff;
        regs[0x01] = 0xff;
    }
}

struct TestBus<'a>(&'a Shared);

impl ErrorType for TestBus<'_> {
    type Error = ErrorKind;
}

impl I2c for TestBus<'_> {
    fn transaction(
        &mut self,
        address: u8,
        operations: &mut [Operation<'_>],
    ) -> Result<(), Self::Error> {
        let count = self.0.tx_count.get() + 1;
        self.0.tx_count.set(count);
        if self.0.trigger_at.get() == Some(count) {
            self.0.trigger_event();
        }
        if self.0.fault_at.get() == Some(count) {
            self.0.apply_fault(self.0.fault_kind.get());
        }
        if self.0.fail_at.get() == Some(count) && !matches!(operations, [Operation::Write(_)]) {
            return Err(ErrorKind::Other);
        }
        match operations {
            [Operation::Write(pointer), Operation::Read(data)] => {
                assert_eq!(pointer.len(), 1);
                let start = pointer[0];
                if address == PMIC {
                    let pmic = self.0.pmic.borrow();
                    for (i, value) in data.iter_mut().enumerate() {
                        *value = pmic[usize::from(start) + i];
                    }
                    return Ok(());
                }
                assert_eq!(address, EXPANDER);
                if start == 0x00 {
                    self.0.input_reads.set(self.0.input_reads.get() + 1);
                }
                if start == PGOOD_INTERRUPT_STATUS {
                    self.0.status_reads.set(self.0.status_reads.get() + 1);
                }
                let regs = self.0.regs.borrow();
                for (i, value) in data.iter_mut().enumerate() {
                    let reg = usize::from(start) + i;
                    assert!(reg < 0x4e, "register out of range: {reg:#x}");
                    *value = match reg {
                        0x4c => regs[reg] & !regs[PGOOD_INTERRUPT_MASK as usize],
                        0x4d => regs[reg] & !regs[(PGOOD_INTERRUPT_MASK + 1) as usize],
                        _ => regs[reg],
                    };
                }
                drop(regs);
                if start == 0x00 {
                    // Input read acknowledges expander interrupt status.
                    let mut regs = self.0.regs.borrow_mut();
                    regs[PGOOD_INTERRUPT_STATUS as usize] = 0;
                    regs[(PGOOD_INTERRUPT_STATUS + 1) as usize] = 0;
                }
                Ok(())
            }
            [Operation::Write(data)] => {
                assert_eq!(data.len(), 2);
                let register = data[0];
                let value = data[1];
                self.0.writes.set(self.0.writes.get() + 1);
                let failed = self.0.fail_at.get() == Some(count);
                if failed && !self.0.apply_failed_write.get() {
                    return Err(ErrorKind::Other);
                }
                if !self.0.ignore_write.get() {
                    if address == EXPANDER {
                        self.0.regs.borrow_mut()[usize::from(register)] = value;
                        if register == 0x02 {
                            self.0.sync_display_input();
                        }
                    } else if address == PMIC {
                        self.0.pmic.borrow_mut()[usize::from(register)] = value;
                    }
                }
                if failed {
                    Err(ErrorKind::Other)
                } else {
                    Ok(())
                }
            }
            _ => panic!("unexpected transaction"),
        }
    }
}

struct TestLine<'a>(&'a Shared);

impl IrqLine for TestLine<'_> {
    fn arm(&mut self) {
        self.0.listening.set(true);
        self.0.pending.set(false);
        self.0.sticky.set(0);
        self.0.first_cycles.set(0);
    }

    fn observe(&mut self) -> LineObservation {
        let cycles = self.0.first_cycles.get();
        LineObservation {
            high: self.0.line_high.get(),
            pending: self.0.pending.get(),
            sticky: self.0.sticky.get(),
            first_edge_cycles: (cycles != 0).then_some(cycles),
            observed_cycles: (cycles != 0).then_some(cycles.wrapping_add(10)),
        }
    }

    fn disarm(&mut self) {
        self.0.listening.set(false);
        self.0.pending.set(false);
        // Retain sticky/first-cycle evidence until the next controlled arm.
    }
}

fn with_fixture(f: impl FnOnce(&Shared, &mut PgoodSupervisor<TestLine<'_>>)) {
    let shared = Shared::new();
    let mut supervisor = PgoodSupervisor::new(TestLine(&shared));
    f(&shared, &mut supervisor);
}

fn armed_fixture(
    f: impl FnOnce(&Shared, &mut PgoodSupervisor<TestLine<'_>>, &mut Expander<TestBus<'_>>),
) {
    let shared = Shared::new();
    shared.set_biased(true);
    let mut supervisor = PgoodSupervisor::new(TestLine(&shared));
    let mut bus = Expander::new(TestBus(&shared));
    let report = supervisor.arm(&mut bus).unwrap();
    assert!(report.line.high);
    assert_eq!(report.config_latch, PGOOD);
    assert_eq!(report.config_mask, 0);
    f(&shared, &mut supervisor, &mut bus);
}

#[test]
fn arm_programs_only_owned_bits_and_disarm_restores_unarmed_config() {
    with_fixture(|shared, supervisor| {
        {
            let mut regs = shared.regs.borrow_mut();
            regs[PGOOD_INPUT_LATCH as usize] = 0x40;
            regs[(PGOOD_INPUT_LATCH + 1) as usize] = 0x22;
            regs[PGOOD_INTERRUPT_MASK as usize] = 0xd5;
            regs[(PGOOD_INTERRUPT_MASK + 1) as usize] = 0x5a;
        }
        let mut bus = Expander::new(TestBus(shared));
        let report = supervisor.arm(&mut bus).unwrap();
        assert_eq!(report.config_latch, 0xc0);
        assert_eq!(report.config_mask, 0x55);
        assert!(supervisor.is_armed());
        {
            let regs = shared.regs.borrow();
            assert_eq!(regs[PGOOD_INPUT_LATCH as usize], 0xc0);
            assert_eq!(regs[(PGOOD_INPUT_LATCH + 1) as usize], 0x22);
            assert_eq!(regs[PGOOD_INTERRUPT_MASK as usize], 0x55);
            assert_eq!(regs[(PGOOD_INTERRUPT_MASK + 1) as usize], 0x5a);
        }
        assert!(matches!(
            supervisor.arm(&mut bus),
            Err(SupervisionError::Monitor(MonitorFault::AlreadyArmed))
        ));
        let disarm = supervisor.disarm(&mut bus);
        assert!(disarm.restored());
        assert!(disarm.events_clean());
        assert!(!supervisor.is_armed());
        let regs = shared.regs.borrow();
        assert_eq!(regs[PGOOD_INPUT_LATCH as usize], 0x40);
        assert_eq!(regs[PGOOD_INTERRUPT_MASK as usize], 0xd5);
        assert_eq!(regs[(PGOOD_INTERRUPT_MASK + 1) as usize], 0x5a);
    });
}

#[test]
fn arm_rejects_stale_state_and_untrusted_configuration_without_writing() {
    for case in 0..9 {
        with_fixture(|shared, supervisor| {
            match case {
                0 => shared.line_high.set(false),
                1 => shared.pending.set(true),
                2 => shared.sticky.set(1),
                3 => shared.regs.borrow_mut()[PGOOD_INTERRUPT_STATUS as usize] = 0x01,
                4 => shared.pgood_high.set(false),
                5 => shared.regs.borrow_mut()[PGOOD_INTERRUPT_MASK as usize] = 0,
                6 => shared.regs.borrow_mut()[PGOOD_PULL_ENABLE as usize] = 0,
                7 => shared.regs.borrow_mut()[0x06] = 0x7f,
                8 => shared.regs.borrow_mut()[0x44] = PGOOD,
                _ => unreachable!(),
            }
            if case == 4 {
                shared.sync_display_input();
            }
            let mut bus = Expander::new(TestBus(shared));
            assert!(supervisor.arm(&mut bus).is_err(), "case {case}");
            assert!(!supervisor.is_armed());
            assert_eq!(shared.writes.get(), 0, "case {case}");
        });
    }
}

#[test]
fn arm_bus_failure_at_every_transaction_restores_unarmed_configuration() {
    let max = {
        let shared = Shared::new();
        let mut supervisor = PgoodSupervisor::new(TestLine(&shared));
        let mut bus = Expander::new(TestBus(&shared));
        supervisor.arm(&mut bus).unwrap();
        shared.tx_count.get()
    };
    for apply_failed_write in [false, true] {
        for fail_at in 1..=max {
            let shared = Shared::new();
            {
                let mut regs = shared.regs.borrow_mut();
                regs[PGOOD_INPUT_LATCH as usize] = 0x40;
                regs[PGOOD_INTERRUPT_MASK as usize] = 0xd5;
            }
            shared.fail_at.set(Some(fail_at));
            shared.apply_failed_write.set(apply_failed_write);
            let mut supervisor = PgoodSupervisor::new(TestLine(&shared));
            let mut bus = Expander::new(TestBus(&shared));
            let result = supervisor.arm(&mut bus);
            assert!(
                result.is_err(),
                "fail_at {fail_at} apply {apply_failed_write}"
            );
            assert!(!supervisor.is_armed());
            assert!(
                matches!(
                    result,
                    Err(SupervisionError::ArmFailed { .. })
                        | Err(SupervisionError::Monitor(MonitorFault::Bus(_)))
                ),
                "unexpected {result:?}"
            );
            let regs = shared.regs.borrow();
            assert_eq!(regs[PGOOD_INPUT_LATCH as usize] & PGOOD, 0, "latch");
            assert_eq!(regs[PGOOD_INTERRUPT_MASK as usize] & PGOOD, PGOOD, "mask");
            assert_eq!(regs[PGOOD_INPUT_LATCH as usize] & !PGOOD, 0x40 & !PGOOD);
            assert_eq!(regs[PGOOD_INTERRUPT_MASK as usize] & !PGOOD, 0xd5 & !PGOOD);
        }
    }
}

#[test]
fn checkpoint_validates_armed_configuration_and_rejects_por_or_layout_faults() {
    armed_fixture(|_shared, supervisor, bus| {
        let report = supervisor
            .checkpoint(bus, MonitorPhase::FrameBoundary)
            .unwrap();
        assert_eq!(report.status_before, [0, 0]);
        assert_eq!(report.status_after, [0, 0]);
        assert_eq!(report.input[0] & PGOOD, PGOOD);
        assert_eq!(report.config_latch & PGOOD, PGOOD);
        assert_eq!(report.config_mask & PGOOD, 0);
        // One checkpoint from arm publication plus this explicit check.
        assert_eq!(supervisor.checkpoint_count(), 2);

        for case in 0..8 {
            let shared2 = Shared::new();
            shared2.set_biased(true);
            let mut sup = PgoodSupervisor::new(TestLine(&shared2));
            let mut exp = Expander::new(TestBus(&shared2));
            sup.arm(&mut exp).unwrap();
            match case {
                0 => shared2.set_por(),
                1 => shared2.regs.borrow_mut()[PGOOD_INPUT_LATCH as usize] &= !PGOOD,
                2 => shared2.regs.borrow_mut()[PGOOD_INTERRUPT_MASK as usize] |= PGOOD,
                3 => shared2.regs.borrow_mut()[PGOOD_PULL_SELECT as usize] &= !PGOOD,
                4 => shared2.regs.borrow_mut()[PGOOD_INPUT_LATCH as usize] |= 0x01,
                5 => shared2.regs.borrow_mut()[0x04] = 0x01,
                6 => shared2.regs.borrow_mut()[0x06] = 0x7f,
                7 => shared2.regs.borrow_mut()[0x04] |= PGOOD,
                _ => unreachable!(),
            }
            let result = sup.checkpoint(&mut exp, MonitorPhase::FrameBoundary);
            assert!(
                matches!(
                    result,
                    Err(SupervisionError::Monitor(
                        MonitorFault::UnexpectedConfig(_) | MonitorFault::UnexpectedEvent(_)
                    ))
                ),
                "case {case}: {result:?}"
            );
        }
    });
}

#[test]
fn checkpoint_rejects_events_and_bus_errors_at_every_transaction_boundary() {
    let max = {
        let shared = Shared::new();
        shared.set_biased(true);
        let mut supervisor = PgoodSupervisor::new(TestLine(&shared));
        let mut bus = Expander::new(TestBus(&shared));
        supervisor.arm(&mut bus).unwrap();
        let before = shared.tx_count.get();
        supervisor
            .checkpoint(&mut bus, MonitorPhase::FrameBoundary)
            .unwrap();
        shared.tx_count.get() - before
    };
    for trigger in 1..=max {
        let shared = Shared::new();
        shared.set_biased(true);
        let mut supervisor = PgoodSupervisor::new(TestLine(&shared));
        let mut bus = Expander::new(TestBus(&shared));
        supervisor.arm(&mut bus).unwrap();
        shared.trigger_at.set(Some(shared.tx_count.get() + trigger));
        let result = supervisor.checkpoint(&mut bus, MonitorPhase::FrameBoundary);
        assert!(
            matches!(
                result,
                Err(SupervisionError::Monitor(MonitorFault::UnexpectedEvent(_)))
            ),
            "trigger {trigger}: {result:?}"
        );
        assert!(supervisor.first_event().is_some());
    }
    for fail_at in 1..=max {
        let shared = Shared::new();
        shared.set_biased(true);
        let mut supervisor = PgoodSupervisor::new(TestLine(&shared));
        let mut bus = Expander::new(TestBus(&shared));
        supervisor.arm(&mut bus).unwrap();
        shared.fail_at.set(Some(shared.tx_count.get() + fail_at));
        let result = supervisor.checkpoint(&mut bus, MonitorPhase::FrameBoundary);
        assert!(
            matches!(result, Err(SupervisionError::Monitor(MonitorFault::Bus(_)))),
            "fail {fail_at}: {result:?}"
        );
    }
}

#[test]
fn event_before_input_ack_preserves_status_and_does_not_read_input() {
    armed_fixture(|shared, supervisor, bus| {
        shared.regs.borrow_mut()[PGOOD_INTERRUPT_STATUS as usize] = PGOOD;
        shared.pgood_high.set(false);
        shared.sync_display_input();
        shared.line_high.set(false);
        let input_reads = shared.input_reads.get();
        let result = supervisor.checkpoint(bus, MonitorPhase::SpvInputPre);
        match result {
            Err(SupervisionError::Monitor(MonitorFault::UnexpectedEvent(evidence))) => {
                assert_eq!(evidence.status_before, Some([PGOOD, 0]));
                assert_eq!(evidence.input, None);
                assert!(!evidence.line_before.high);
            }
            other => panic!("unexpected {other:?}"),
        }
        assert_eq!(shared.input_reads.get(), input_reads);
        assert_eq!(shared.regs.borrow()[PGOOD_INTERRUPT_STATUS as usize], PGOOD);

        // A second read may clear status, but the first cause stays latched.
        let second = supervisor.read_input_checked(bus, MonitorPhase::SpvInputPre);
        assert!(second.is_err());
        assert_eq!(
            supervisor.first_event().unwrap().phase,
            MonitorPhase::SpvInputPre
        );
        assert_eq!(
            supervisor.first_event().unwrap().status_before,
            Some([PGOOD, 0])
        );
    });
}

#[test]
fn event_during_input_ack_and_failed_input_read_fail_closed() {
    let base = {
        let shared = Shared::new();
        shared.set_biased(true);
        let mut supervisor = PgoodSupervisor::new(TestLine(&shared));
        let mut bus = Expander::new(TestBus(&shared));
        supervisor.arm(&mut bus).unwrap();
        let start = shared.tx_count.get();
        supervisor
            .read_input_checked(&mut bus, MonitorPhase::SpvInputPre)
            .unwrap();
        let total = shared.tx_count.get() - start;
        (start, total)
    };
    for offset in 1..=base.1 {
        let shared = Shared::new();
        shared.set_biased(true);
        let mut supervisor = PgoodSupervisor::new(TestLine(&shared));
        let mut bus = Expander::new(TestBus(&shared));
        supervisor.arm(&mut bus).unwrap();
        shared.trigger_at.set(Some(shared.tx_count.get() + offset));
        let result = supervisor.read_input_checked(&mut bus, MonitorPhase::SpvInputPre);
        assert!(
            matches!(
                result,
                Err(SupervisionError::Monitor(MonitorFault::UnexpectedEvent(_)))
            ),
            "offset {offset}: {result:?}"
        );
    }
    for offset in 1..=base.1 {
        let shared = Shared::new();
        shared.set_biased(true);
        let mut supervisor = PgoodSupervisor::new(TestLine(&shared));
        let mut bus = Expander::new(TestBus(&shared));
        supervisor.arm(&mut bus).unwrap();
        shared.fail_at.set(Some(shared.tx_count.get() + offset));
        let result = supervisor.read_input_checked(&mut bus, MonitorPhase::SpvInputPre);
        assert!(matches!(
            result,
            Err(SupervisionError::Monitor(MonitorFault::Bus(_)))
        ));
    }
}

#[test]
fn first_event_is_retained_across_later_events() {
    armed_fixture(|shared, supervisor, bus| {
        shared.trigger_at.set(Some(shared.tx_count.get() + 1));
        let _ = supervisor.checkpoint(bus, MonitorPhase::FrameBoundary);
        let first = supervisor.first_event().unwrap();
        assert_eq!(first.phase, MonitorPhase::FrameBoundary);
        shared.trigger_at.set(Some(shared.tx_count.get() + 1));
        let _ = supervisor.checkpoint(bus, MonitorPhase::OutputCheck);
        assert_eq!(supervisor.first_event().unwrap(), first);
    });
}

#[test]
fn disarm_restores_configuration_after_event_and_retains_evidence() {
    armed_fixture(|shared, supervisor, bus| {
        shared.trigger_event();
        shared.line_high.set(false);
        let disarm = supervisor.disarm(bus);
        assert!(disarm.restored());
        assert!(disarm.new_event);
        assert!(disarm.first_event.is_some());
        assert!(!disarm.events_clean());
        let regs = shared.regs.borrow();
        assert_eq!(regs[PGOOD_INPUT_LATCH as usize] & PGOOD, 0);
        assert_eq!(regs[PGOOD_INTERRUPT_MASK as usize] & PGOOD, PGOOD);
        assert!(!shared.listening.get());
    });
}

#[test]
fn disarm_attempts_every_restore_after_uncertain_writes_and_reports_failure() {
    let armed_tx = {
        let shared = Shared::new();
        shared.set_biased(true);
        let mut supervisor = PgoodSupervisor::new(TestLine(&shared));
        let mut bus = Expander::new(TestBus(&shared));
        supervisor.arm(&mut bus).unwrap();
        let start = shared.tx_count.get();
        supervisor.disarm(&mut bus);
        shared.tx_count.get() - start
    };
    for apply_failed_write in [false, true] {
        for fail_offset in 1..=armed_tx {
            let shared = Shared::new();
            shared.set_biased(true);
            let mut supervisor = PgoodSupervisor::new(TestLine(&shared));
            let mut bus = Expander::new(TestBus(&shared));
            supervisor.arm(&mut bus).unwrap();
            shared
                .fail_at
                .set(Some(shared.tx_count.get() + fail_offset));
            shared.apply_failed_write.set(apply_failed_write);
            let report = supervisor.disarm(&mut bus);
            assert!(
                !report.restored(),
                "fail {fail_offset} apply {apply_failed_write}"
            );
            // Both independent masked updates were attempted, each with its
            // own readback; the final verification reflects actual state.
            assert!(!supervisor.is_armed());
            assert!(!shared.listening.get());
        }
    }
}

#[test]
fn cleanup_snapshot_preserves_status_read_failure_while_suppression_can_proceed() {
    armed_fixture(|shared, supervisor, bus| {
        let status_read_tx = shared.tx_count.get() + 8;
        shared.fail_at.set(Some(status_read_tx));
        let view = supervisor.cleanup_snapshot(bus).unwrap();
        assert!(view.snapshot.cleanup_trusted());
        assert_eq!(view.status_error, Some(RestoreError::Bus(ErrorKind::Other)));
        assert!(supervisor.first_event().is_some());
        let mut report = supervisor.disarm(bus);
        report.cleanup_status_error = view.status_error;
        assert!(!report.restored());
        assert_eq!(
            report.cleanup_status_error,
            Some(RestoreError::Bus(ErrorKind::Other))
        );
    });
}

#[test]
fn polled_supervision_never_touches_bus() {
    struct PanicBus;
    impl ErrorType for PanicBus {
        type Error = ErrorKind;
    }
    impl I2c for PanicBus {
        fn transaction(&mut self, _: u8, _: &mut [Operation<'_>]) -> Result<(), Self::Error> {
            panic!("polled path must not access supervision bus");
        }
    }
    let mut selected: SelectedSupervision<NoIrq> = SelectedSupervision::polled();
    assert!(!selected.selected());
    let mut bus = PanicBus;
    let report = selected.disarm(&mut bus);
    assert!(!report.mode_irq);
    assert!(report.restored());
    assert!(report.events_clean());
}

#[test]
fn armed_bias_and_spv_paths_reject_events_and_preserve_unrelated_bits() {
    let shared = Shared::new();
    let mut supervisor = PgoodSupervisor::new(TestLine(&shared));
    let mut bus = Expander::new(TestBus(&shared));
    supervisor.arm(&mut bus).unwrap();
    bias::enable_output_armed(&mut bus, &mut supervisor).unwrap();
    {
        let regs = shared.regs.borrow();
        assert_eq!(regs[0x02] & 0x3f, BIASED_OE);
        assert_eq!(regs[0x03], 0xff);
    }
    // Set an unrelated output bit; SPV transitions must preserve it.
    shared.regs.borrow_mut()[0x02] |= 0x40;
    bias::set_scan_spv_armed(&mut bus, &mut supervisor, false).unwrap();
    assert_eq!(shared.regs.borrow()[0x02], 0x40 | (BIASED_OE & !0x04));
    bias::set_scan_spv_armed(&mut bus, &mut supervisor, true).unwrap();
    assert_eq!(shared.regs.borrow()[0x02], 0x40 | BIASED_OE);

    shared.trigger_event();
    shared.line_high.set(false);
    let result = bias::set_scan_spv_armed(&mut bus, &mut supervisor, false);
    assert!(matches!(result, Err(bias::Error::Supervision(_))));
    let report = supervisor.disarm(&mut bus);
    assert!(!report.events_clean());
    let regs = shared.regs.borrow();
    assert_eq!(regs[PGOOD_INPUT_LATCH as usize] & PGOOD, 0);
    assert_eq!(regs[PGOOD_INTERRUPT_MASK as usize] & PGOOD, PGOOD);
}

#[test]
fn disarm_retains_pgood_pulse_during_configuration_restore() {
    let dis_txs = {
        let shared = Shared::new();
        shared.set_biased(true);
        let mut supervisor = PgoodSupervisor::new(TestLine(&shared));
        let mut bus = Expander::new(TestBus(&shared));
        supervisor.arm(&mut bus).unwrap();
        let start = shared.tx_count.get();
        let report = supervisor.disarm(&mut bus);
        assert!(report.restored());
        assert!(report.events_clean());
        shared.tx_count.get() - start
    };
    for offset in 1..=dis_txs {
        let shared = Shared::new();
        shared.set_biased(true);
        let mut supervisor = PgoodSupervisor::new(TestLine(&shared));
        let mut bus = Expander::new(TestBus(&shared));
        supervisor.arm(&mut bus).unwrap();
        shared.fault_at.set(Some(shared.tx_count.get() + offset));
        shared.fault_kind.set(FaultKind::PgoodPulse);
        let report = supervisor.disarm(&mut bus);
        assert!(report.restored(), "offset {offset}");
        assert!(!report.events_clean(), "offset {offset}");
        assert!(report.new_event, "offset {offset}");
        assert!(report.first_event.is_some(), "offset {offset}");
        assert!(
            report.line_after.event_against(0),
            "offset {offset}: {:?}",
            report.line_after
        );
        let regs = shared.regs.borrow();
        assert_eq!(regs[PGOOD_INPUT_LATCH as usize] & PGOOD, 0);
        assert_eq!(regs[PGOOD_INTERRUPT_MASK as usize] & PGOOD, PGOOD);
    }
}

#[test]
fn event_during_arm_after_unmask_restores_unarmed_state() {
    let arm_txs = {
        let shared = Shared::new();
        let mut supervisor = PgoodSupervisor::new(TestLine(&shared));
        let mut bus = Expander::new(TestBus(&shared));
        supervisor.arm(&mut bus).unwrap();
        shared.tx_count.get()
    };
    assert!(arm_txs >= 15);
    for offset in 1..=arm_txs {
        let shared = Shared::new();
        {
            let mut regs = shared.regs.borrow_mut();
            regs[PGOOD_INPUT_LATCH as usize] = 0x40;
            regs[PGOOD_INTERRUPT_MASK as usize] = 0xd5;
        }
        let mut supervisor = PgoodSupervisor::new(TestLine(&shared));
        let mut bus = Expander::new(TestBus(&shared));
        shared.trigger_at.set(Some(offset));
        let result = supervisor.arm(&mut bus);
        assert!(
            result.is_err(),
            "event at arm tx {offset} must not publish armed state: {result:?}"
        );
        assert!(!supervisor.is_armed(), "offset {offset}");
        let regs = shared.regs.borrow();
        assert_eq!(
            regs[PGOOD_INPUT_LATCH as usize] & PGOOD,
            0,
            "offset {offset}"
        );
        assert_eq!(
            regs[PGOOD_INTERRUPT_MASK as usize] & PGOOD,
            PGOOD,
            "offset {offset}"
        );
        assert_eq!(regs[PGOOD_INPUT_LATCH as usize] & !PGOOD, 0x40);
        assert_eq!(regs[PGOOD_INTERRUPT_MASK as usize] & !PGOOD, 0x55);
    }
}

#[test]
fn line_observation_event_against_compares_baseline_and_clears() {
    let clear = LineObservation {
        high: true,
        pending: false,
        sticky: 0,
        first_edge_cycles: None,
        observed_cycles: None,
    };
    assert!(!clear.event_against(0));
    assert!(clear.event_against(1));
    for line in [
        LineObservation {
            high: false,
            ..clear
        },
        LineObservation {
            pending: true,
            ..clear
        },
        LineObservation { sticky: 1, ..clear },
    ] {
        assert!(line.event_against(0));
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SpvVariant {
    Baseline,
    CachedWrite,
    CachedGuarded,
}

fn planned_spv() -> (Shared, SpvPlan) {
    let shared = Shared::new();
    shared.set_biased(true);
    shared.regs.borrow_mut()[0x02] |= 0x40;
    shared.sync_display_input();
    let plan = {
        let mut bus = Expander::new(TestBus(&shared));
        let mut out = [0; 2];
        bus.write_read(EXPANDER, &[0x02], &mut out).unwrap();
        bus.mark_verified();
        SpvPlan::from_verified(&bus).unwrap()
    };
    (shared, plan)
}

fn run_spv(shared: &Shared, plan: SpvPlan, variant: SpvVariant, high: bool) -> Result<(), u8> {
    let mut bus = Expander::new(TestBus(shared));
    match variant {
        SpvVariant::Baseline => bias::set_scan_spv(&mut bus, high).map_err(|_| 1),
        SpvVariant::CachedWrite => {
            expander::spv_cached_write(&mut bus, &plan, high).map_err(|error| match error {
                CachedSpvError::Bus(_) => 2,
                CachedSpvError::ControlMismatch => 3,
            })
        }
        SpvVariant::CachedGuarded => {
            expander::spv_cached_guarded(&mut bus, &plan, high).map_err(|error| match error {
                CachedSpvError::Bus(_) => 2,
                CachedSpvError::ControlMismatch => 3,
            })
        }
    }
}

fn spv_tx_count(variant: SpvVariant) -> usize {
    let (shared, plan) = planned_spv();
    let before = shared.tx_count.get();
    assert_eq!(run_spv(&shared, plan, variant, false), Ok(()));
    shared.tx_count.get() - before
}

#[test]
fn cached_spv_plan_requires_verified_confirmed_session_only() {
    let shared = Shared::new();
    shared.set_biased(true);
    let mut bus = Expander::new(TestBus(&shared));
    assert_eq!(SpvPlan::from_verified(&bus), None);
    let mut out = [0; 2];
    bus.write_read(EXPANDER, &[0x02], &mut out).unwrap();
    assert_eq!(SpvPlan::from_verified(&bus), None);
    bus.mark_verified();
    let plan = SpvPlan::from_verified(&bus).unwrap();
    assert_eq!(plan.value(true) & 0x3f, bias::READY_DISPLAY);
    assert_eq!(
        plan.value(false) & 0x3f,
        bias::READY_DISPLAY & !bias::SPV_BIT
    );
    bus.mark_uncertain();
    assert_eq!(SpvPlan::from_verified(&bus), None);
}

#[test]
fn cached_write_overwrites_concurrent_change_while_guarded_and_baseline_preserve_it() {
    for variant in [
        SpvVariant::Baseline,
        SpvVariant::CachedGuarded,
        SpvVariant::CachedWrite,
    ] {
        let (shared, plan) = planned_spv();
        // Concurrent independent change of an unrelated output bit.
        shared.regs.borrow_mut()[0x02] = (plan.value(true) & !0x40) | 0x80;
        shared.sync_display_input();
        let result = run_spv(&shared, plan, variant, false);
        match variant {
            SpvVariant::Baseline => {
                assert_eq!(result, Ok(()));
                assert_eq!(
                    shared.regs.borrow()[0x02],
                    0x80 | (bias::READY_DISPLAY & !bias::SPV_BIT)
                );
            }
            SpvVariant::CachedGuarded => {
                assert_eq!(result, Err(3));
                // Guarded pre-read detects the full-byte mismatch without writing.
                assert_eq!(shared.regs.borrow()[0x02], 0x80 | bias::READY_DISPLAY);
            }
            SpvVariant::CachedWrite => {
                // Cached write does not read before writing and overwrites the
                // intervening unrelated bit with its stale precomputed byte.
                assert_eq!(result, Ok(()));
                assert_eq!(shared.regs.borrow()[0x02], plan.value(false));
            }
        }
    }
}

#[test]
fn spv_variants_fail_closed_on_bus_error_and_pgood_drop_at_every_boundary() {
    let variants = [
        SpvVariant::Baseline,
        SpvVariant::CachedWrite,
        SpvVariant::CachedGuarded,
    ];
    for variant in variants {
        let txs = spv_tx_count(variant);
        assert_eq!(
            (variant, txs),
            match variant {
                SpvVariant::Baseline => (variant, 6),
                SpvVariant::CachedWrite => (variant, 3),
                SpvVariant::CachedGuarded => (variant, 5),
            }
        );
        for offset in 1..=txs {
            let (shared, plan) = planned_spv();
            shared.fail_at.set(Some(shared.tx_count.get() + offset));
            let result = run_spv(&shared, plan, variant, false);
            let expected = match variant {
                SpvVariant::Baseline => 1,
                SpvVariant::CachedWrite | SpvVariant::CachedGuarded => 2,
            };
            assert_eq!(result, Err(expected), "{variant:?} i2c offset {offset}");
        }
        for offset in 1..=txs {
            let (shared, plan) = planned_spv();
            shared.trigger_at.set(Some(shared.tx_count.get() + offset));
            let result = run_spv(&shared, plan, variant, false);
            let expected = match (variant, offset) {
                // Cached guarded omits the post-write input read; a PGOOD drop
                // on the write or final output read escapes until the next
                // checkpoint. Baseline has both post-write checks.
                (SpvVariant::CachedGuarded, 4 | 5) => Ok(()),
                (SpvVariant::Baseline, _) => Err(1),
                _ => Err(3),
            };
            assert_eq!(result, expected, "{variant:?} pgood offset {offset}");
        }
    }
}

#[test]
fn spv_variant_coverage_matrix_for_por_input_direction_and_stale_configuration() {
    for variant in [
        SpvVariant::Baseline,
        SpvVariant::CachedWrite,
        SpvVariant::CachedGuarded,
    ] {
        // POR resets output, direction, latch, pull and mask registers.
        let (shared, plan) = planned_spv();
        shared.set_por();
        let por = run_spv(&shared, plan, variant, false);
        match variant {
            SpvVariant::Baseline | SpvVariant::CachedGuarded => assert!(por.is_err()),
            SpvVariant::CachedWrite => {
                // No pre-write configuration check: stale cached write and
                // post readback/input can report success over a POR state.
                assert_eq!(por, Ok(()));
            }
        }

        // Mismatched PGOOD/direction configuration.
        let (shared, plan) = planned_spv();
        shared.regs.borrow_mut()[0x06] = 0x7f;
        let direction = run_spv(&shared, plan, variant, false);
        match variant {
            SpvVariant::Baseline | SpvVariant::CachedGuarded => assert!(direction.is_err()),
            SpvVariant::CachedWrite => assert_eq!(direction, Ok(())),
        }

        // Mismatched pre-write input display levels.
        let (shared, plan) = planned_spv();
        shared.regs.borrow_mut()[0x00] ^= 0x01;
        let input = run_spv(&shared, plan, variant, false);
        match variant {
            SpvVariant::Baseline | SpvVariant::CachedGuarded => assert!(input.is_err()),
            SpvVariant::CachedWrite => assert_eq!(input, Ok(())),
        }

        // Stale latch/pull/mask configuration is intentionally left to the
        // frame-boundary full checks retained by the production lifecycle.
        let (shared, plan) = planned_spv();
        shared.regs.borrow_mut()[PGOOD_INPUT_LATCH as usize] = PGOOD;
        assert_eq!(run_spv(&shared, plan, variant, false), Ok(()));
    }
}

#[test]
fn spv_fault_matrix_at_every_transaction_boundary() {
    let expectations: &[(SpvVariant, FaultKind, &[bool])] = &[
        (
            SpvVariant::Baseline,
            FaultKind::Por,
            &[false, false, true, true, false, false],
        ),
        (SpvVariant::Baseline, FaultKind::StaleLatch, &[true; 6]),
        (
            SpvVariant::Baseline,
            FaultKind::MismatchedDirection,
            &[false, false, true, true, true, true],
        ),
        (
            SpvVariant::Baseline,
            FaultKind::MismatchedInput,
            &[false, false, false, true, false, false],
        ),
        (
            SpvVariant::Baseline,
            FaultKind::ConcurrentOutput,
            &[true, true, true, true, false, true],
        ),
        (
            SpvVariant::CachedWrite,
            FaultKind::Por,
            &[true, false, false],
        ),
        (SpvVariant::CachedWrite, FaultKind::StaleLatch, &[true; 3]),
        (
            SpvVariant::CachedWrite,
            FaultKind::MismatchedDirection,
            &[true; 3],
        ),
        (
            SpvVariant::CachedWrite,
            FaultKind::MismatchedInput,
            &[true, false, false],
        ),
        (
            SpvVariant::CachedWrite,
            FaultKind::ConcurrentOutput,
            &[true, false, true],
        ),
        (
            SpvVariant::CachedGuarded,
            FaultKind::Por,
            &[false, false, true, true, false],
        ),
        (SpvVariant::CachedGuarded, FaultKind::StaleLatch, &[true; 5]),
        (
            SpvVariant::CachedGuarded,
            FaultKind::MismatchedDirection,
            &[false, false, true, true, true],
        ),
        (
            SpvVariant::CachedGuarded,
            FaultKind::MismatchedInput,
            &[false, false, false, true, true],
        ),
        (
            SpvVariant::CachedGuarded,
            FaultKind::ConcurrentOutput,
            &[false, true, true, true, false],
        ),
    ];

    for &(variant, kind, expected) in expectations {
        assert_eq!(
            expected.len(),
            spv_tx_count(variant),
            "{variant:?} {kind:?} matrix length"
        );
        for (offset, &ok) in expected.iter().enumerate() {
            let (shared, plan) = planned_spv();
            shared
                .fault_at
                .set(Some(shared.tx_count.get() + offset + 1));
            shared.fault_kind.set(kind);
            let result = run_spv(&shared, plan, variant, false);
            assert_eq!(
                result.is_ok(),
                ok,
                "{variant:?} {kind:?} offset {}: {result:?}",
                offset + 1
            );
        }
    }
}

#[test]
fn default_board_selection_uses_simple_irq_with_tokens_and_polled_without() {
    let selected = SelectedSupervision::from_optional_irq(Some(NoIrq));
    assert!(selected.selected());
    assert!(selected.simple_scan());
    let polled = SelectedSupervision::from_optional_irq(None::<NoIrq>);
    assert!(!polled.selected());
    assert!(!polled.simple_scan());
    let shadow = SelectedSupervision::irq(NoIrq);
    assert!(shadow.selected());
    assert!(!shadow.simple_scan());
}
