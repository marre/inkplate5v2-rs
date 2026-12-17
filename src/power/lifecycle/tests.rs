// SPDX-License-Identifier: Apache-2.0

#[cfg(feature = "encoded-demo")]
extern crate std;

use super::refresh::{DeadlineReason, RefreshError};
use super::*;
use core::cell::Cell;
use embedded_hal::i2c::{ErrorKind, ErrorType, Operation};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Event {
    Idle,
    Scan,
    Stop,
}

struct Scan<'a> {
    event: &'a Cell<Option<Event>>,
    fail_idle: bool,
    fail_stop: bool,
    rows: usize,
    repeats: usize,
    last_row: Option<[u8; crate::scanline::DMA_ROW_BYTES]>,
    starts: usize,
    stops: usize,
    fail_row: Option<usize>,
    bad_count_row: Option<usize>,
    diagnostic_guards: [Option<(u32, bool)>; 32],
    native_active: bool,
    native_plan: Option<diagnostic::NativeRowsPlan>,
    native_strategy: Option<diagnostic::NativeRowsStrategy>,
    native_steps: usize,
    native_fail_step: Option<usize>,
    native_finish_fails: bool,
    native_bad_row: Option<(usize, u8)>,
    native_bad_release: Option<u8>,
    #[cfg(feature = "transport-profile")]
    native_profile: crate::NativeSequenceProfile,
    #[cfg(feature = "encoded-demo")]
    trace: Option<std::vec::Vec<[u8; crate::scanline::DMA_ROW_BYTES]>>,
    #[cfg(feature = "encoded-demo")]
    timing_trace: Option<std::vec::Vec<(usize, crate::timing::Step)>>,
}

impl ScanControl for Scan<'_> {
    type Error = ErrorKind;

    fn establish_idle(&mut self) -> Result<(), Self::Error> {
        self.last_row = None;
        self.starts += 1;
        self.event.set(Some(Event::Idle));
        if self.fail_idle {
            Err(ErrorKind::Other)
        } else {
            Ok(())
        }
    }

    fn quiesce(&mut self) -> Result<(), Self::Error> {
        self.last_row = None;
        self.native_active = false;
        self.stops += 1;
        self.event.set(Some(Event::Stop));
        if self.fail_stop {
            Err(ErrorKind::Other)
        } else {
            Ok(())
        }
    }
}

impl FrameScan for Scan<'_> {
    fn direct_step(&mut self, step: crate::timing::Step) -> Result<(), Self::Error> {
        assert!(!matches!(step, crate::timing::Step::Spv(_)));
        #[cfg(feature = "encoded-demo")]
        if let Some(trace) = &mut self.timing_trace {
            trace.push((self.rows, step));
        }
        Ok(())
    }

    fn send_row(&mut self, row: &[u8; crate::scanline::DMA_ROW_BYTES]) -> Result<(), Self::Error> {
        assert_eq!(&row[320..], &[0; 16]);
        #[cfg(feature = "encoded-demo")]
        if let Some(trace) = &mut self.trace {
            trace.push(*row);
        }
        self.last_row = Some(*row);
        self.rows += 1;
        self.event.set(Some(Event::Scan));
        if self.fail_row == Some(self.rows) {
            Err(ErrorKind::Other)
        } else {
            Ok(())
        }
    }
    fn repeat_row(&mut self) -> Result<(), Self::Error> {
        let row = self.last_row.expect("repeat requires an earlier row");
        self.repeats += 1;
        self.send_row(&row)
    }
}

impl diagnostic::DiagnosticScan for Scan<'_> {
    type Probe = ();

    fn attach_probe(&mut self, _: &mut ()) -> Result<(), Self::Error> {
        Ok(())
    }

    fn measured_row(
        &mut self,
        _: &mut (),
        row: &[u8; crate::scanline::DMA_ROW_BYTES],
        guard_periods: u32,
        repeat: bool,
    ) -> Result<diagnostic::TimingSample, Self::Error> {
        self.diagnostic_guards[self.rows] = Some((guard_periods, repeat));
        if repeat {
            assert_eq!(self.last_row.as_ref(), Some(row));
            self.repeat_row()?;
        } else {
            self.send_row(row)?;
        }
        let mut counts = diagnostic::EXPECTED;
        if self.bad_count_row == Some(self.rows) {
            counts.sph_low -= 1;
        }
        Ok(diagnostic::TimingSample {
            pattern: row[0],
            guard_periods,
            counts,
            d0_high: if row[0] & 1 != 0 { 320 } else { 0 },
            d1_high: if row[0] & 2 != 0 { 320 } else { 0 },
        })
    }
}

struct Bus<'a> {
    event: &'a Cell<Option<Event>>,
    out: u8,
    pull_enable: u8,
    pull_select: u8,
    gate: u8,
    regs: [u8; 16],
    writes: usize,
    fail_read: bool,
    lose_pg: bool,
    forbid_bias: bool,
    forbid_oe: bool,
    fail_after_pwrup: bool,
    bias_requests: usize,
    vcom_requests: usize,
}

impl<'a> Bus<'a> {
    fn new(event: &'a Cell<Option<Event>>) -> Self {
        Self {
            event,
            out: 0xc0,
            pull_enable: 0x55,
            pull_select: 0x2a,
            gate: 0xfe,
            regs: [0; 16],
            writes: 0,
            fail_read: false,
            lose_pg: false,
            forbid_bias: false,
            forbid_oe: false,
            fail_after_pwrup: false,
            bias_requests: 0,
            vcom_requests: 0,
        }
    }

    fn pg(&self) -> bool {
        self.out & 0x10 != 0 && !self.lose_pg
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
                if self.fail_read {
                    return Err(ErrorKind::Other);
                }
                let registers = crate::power::test_read_registers(address, pointer, data.len());
                for (value, register) in data.iter_mut().zip(registers) {
                    *value = match (address, register) {
                        (0x20, 0) => (self.out & 0x7f) | if self.pg() { 0x80 } else { 0 },
                        (0x20, 2) => self.out,
                        (0x20, 1 | 3) => self.gate,
                        (0x20, 6) => 0x80,
                        (0x20, 7) => 0xfe,
                        (0x20, 0x46) => self.pull_enable,
                        (0x20, 0x48) => self.pull_select,
                        (0x20, 4 | 5 | 0x44 | 0x45) => 0,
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
                        if self.forbid_bias {
                            assert_eq!(data[1] & 0x37, 0, "logic test asserted panel controls");
                        }
                        if self.forbid_oe {
                            assert_eq!(data[1] & 1, 0, "bias check asserted OE");
                        }
                        let request = data[1] & !self.out & 0x10 != 0;
                        if request {
                            self.bias_requests += 1;
                            assert_eq!(self.pull_enable & self.pull_select & 0x80, 0x80);
                            assert_eq!(self.event.get(), Some(Event::Idle));
                        }
                        if data[1] & !self.out & 0x20 != 0 {
                            self.vcom_requests += 1;
                        }
                        if self.out & !data[1] & 0x10 != 0 {
                            assert_eq!(self.event.get(), Some(Event::Stop));
                        }
                        self.out = data[1];
                        if request && self.fail_after_pwrup {
                            return Err(ErrorKind::Other);
                        }
                    }
                    (0x20, 3) => self.gate = data[1],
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

struct Delay<'a>(&'a Cell<u64>);

impl DelayNs for Delay<'_> {
    fn delay_ns(&mut self, ns: u32) {
        self.0.set(self.0.get() + u64::from(ns / 1_000_000));
    }
}

fn controller(event: &Cell<Option<Event>>) -> Controller<Bus<'_>, Scan<'_>> {
    Controller::new(
        Bus::new(event),
        Scan {
            event,
            fail_idle: false,
            fail_stop: false,
            rows: 0,
            repeats: 0,
            last_row: None,
            starts: 0,
            stops: 0,
            fail_row: None,
            bad_count_row: None,
            diagnostic_guards: [None; 32],
            native_active: false,
            native_plan: None,
            native_strategy: None,
            native_steps: 0,
            native_fail_step: None,
            native_finish_fails: false,
            native_bad_row: None,
            native_bad_release: None,
            #[cfg(feature = "transport-profile")]
            native_profile: crate::NativeSequenceProfile::default(),
            #[cfg(feature = "encoded-demo")]
            trace: None,
            #[cfg(feature = "encoded-demo")]
            timing_trace: None,
        },
    )
}

#[test]
fn normal_cycle_is_repeatable_and_checks_each_frame() {
    let event = Cell::new(None);
    let time = Cell::new(0);
    let mut c = controller(&event);
    let mut delay = Delay(&time);
    assert!(c.initialize(&mut delay, || time.get()).is_ok());
    assert_eq!(c.state(), State::Idle);
    for _ in 0..2 {
        assert!(c.start(&mut delay, || time.get()).is_ok());
        assert_eq!(c.state(), State::On);
        assert!(
            c.frame(
                &mut delay,
                || time.get(),
                |scan| {
                    scan.event.set(Some(Event::Scan));
                    Ok(())
                }
            )
            .is_ok()
        );
        assert!(c.finish(&mut delay, || time.get()).is_ok());
        assert_eq!(event.get(), Some(Event::Stop));
        assert_eq!(c.state(), State::Idle);
        assert_eq!(c.bus.out, 0xc0);
        assert_eq!(c.bus.gate, 0xfe);
    }
}

#[test]
fn invalid_transition_never_touches_hardware() {
    let event = Cell::new(None);
    let time = Cell::new(0);
    let mut c = controller(&event);
    assert!(matches!(
        c.start(&mut Delay(&time), || time.get()),
        Err(OperationError::InvalidState(State::Uninitialized))
    ));
    assert!(matches!(
        c.frame(
            &mut Delay(&time),
            || time.get(),
            |_| panic!("unexpected scan")
        ),
        Err(OperationError::InvalidState(State::Uninitialized))
    ));
    assert_eq!(c.bus.writes, 0);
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
        c.start(&mut Delay(&time), || time.get()),
        Err(OperationError::InvalidState(State::Faulted))
    ));
}

#[test]
fn failed_idle_setup_is_contained_without_bias() {
    let event = Cell::new(None);
    let time = Cell::new(0);
    let mut c = controller(&event);
    let mut delay = Delay(&time);
    assert!(c.initialize(&mut delay, || time.get()).is_ok());
    c.scan.fail_idle = true;
    match c.start(&mut delay, || time.get()) {
        Err(OperationError::Transport { cleanup, .. }) => assert!(cleanup.verified()),
        _ => panic!("expected failed transport setup"),
    }
    assert_eq!(c.state(), State::Faulted);
    assert_eq!(c.bus.out, 0xc0);
    assert_eq!(event.get(), Some(Event::Stop));
}

#[test]
fn lost_power_prevents_frame_and_faults_even_after_cleanup() {
    let event = Cell::new(None);
    let time = Cell::new(0);
    let mut c = controller(&event);
    let mut delay = Delay(&time);
    assert!(c.initialize(&mut delay, || time.get()).is_ok());
    assert!(c.start(&mut delay, || time.get()).is_ok());
    c.bus.lose_pg = true;
    match c.frame(&mut delay, || time.get(), |_| panic!("unexpected scan")) {
        Err(OperationError::Bias { cleanup, .. }) => assert!(cleanup.verified()),
        _ => panic!("expected failed live verification"),
    }
    assert_eq!(c.state(), State::Faulted);
    assert_eq!(c.bus.out, 0xc0);
}

#[test]
fn scan_failure_and_failed_stop_are_both_retained() {
    let event = Cell::new(None);
    let time = Cell::new(0);
    let mut c = controller(&event);
    let mut delay = Delay(&time);
    assert!(c.initialize(&mut delay, || time.get()).is_ok());
    assert!(c.start(&mut delay, || time.get()).is_ok());
    c.scan.fail_stop = true;
    match c.frame(&mut delay, || time.get(), |_| Err(ErrorKind::Other)) {
        Err(OperationError::Transport { primary, cleanup }) => {
            assert_eq!(primary, ErrorKind::Other);
            assert_eq!(cleanup.transport, Err(ErrorKind::Other));
            assert!(!cleanup.verified());
        }
        _ => panic!("expected failed scan"),
    }
    assert_eq!(c.state(), State::Faulted);
    assert_eq!(c.bus.out, 0xc0);
    assert_eq!(c.bus.gate, 0xfe);
}

#[test]
fn full_refresh_is_one_power_cycle_and_all_frames() {
    let event = Cell::new(None);
    let time = Cell::new(0);
    let mut c = controller(&event);
    let mut delay = Delay(&time);
    let bytes = [0xff; crate::FRAME_BYTES];
    let frame = crate::Frame::from_bytes(&bytes).unwrap();
    assert!(c.initialize(&mut delay, || time.get()).is_ok());
    assert!(c.refresh(frame, &mut delay, || time.get()).is_ok());
    assert_eq!(c.scan.rows, 58 * 720);
    assert_eq!(c.scan.repeats, 49 * 719);
    assert_eq!(c.scan.starts, 1);
    assert_eq!(c.scan.stops, 1);
    assert_eq!(c.state(), State::Idle);
    assert_eq!(c.bus.out, 0xc0);
    assert_eq!(c.bus.gate, 0xfe);
}

#[test]
fn refresh_failure_reports_frame_and_preserves_cleanup() {
    let event = Cell::new(None);
    let time = Cell::new(0);
    let mut c = controller(&event);
    let mut delay = Delay(&time);
    let bytes = [0xff; crate::FRAME_BYTES];
    let frame = crate::Frame::from_bytes(&bytes).unwrap();
    assert!(c.initialize(&mut delay, || time.get()).is_ok());
    c.scan.fail_row = Some(721);
    match c.refresh(frame, &mut delay, || time.get()) {
        Err(RefreshError::Frame {
            index: 1,
            step: crate::refresh_plan::FrameStep::Uniform(0x55),
            primary: OperationError::Frame { cleanup, .. },
        }) => assert!(cleanup.verified()),
        _ => panic!("expected second frame failure"),
    }
    assert_eq!(c.scan.rows, 721);
    assert_eq!(c.scan.starts, 1);
    assert_eq!(c.scan.stops, 1);
    assert_eq!(c.state(), State::Faulted);
    assert!(matches!(
        c.refresh(frame, &mut delay, || time.get()),
        Err(RefreshError::Start(OperationError::InvalidState(
            State::Faulted
        )))
    ));
    assert_eq!(c.scan.rows, 721);
    assert_eq!(c.scan.starts, 1);
}

#[test]
fn refresh_deadline_contains_before_the_next_frame() {
    let event = Cell::new(None);
    let time = Cell::new(0);
    let queries = Cell::new(0u64);
    let mut c = controller(&event);
    let mut delay = Delay(&time);
    let bytes = [0xff; crate::FRAME_BYTES];
    let frame = crate::Frame::from_bytes(&bytes).unwrap();
    assert!(c.initialize(&mut delay, || time.get()).is_ok());
    let result = c.refresh(frame, &mut delay, || {
        queries.set(queries.get() + 1);
        time.get() + queries.get() / 2
    });
    match result {
        Err(RefreshError::Deadline {
            completed,
            reason: DeadlineReason::Timeout,
            cleanup,
        }) => {
            assert!(completed > 0 && completed < 58);
            assert_eq!(c.scan.rows, completed * 720);
            assert!(cleanup.verified());
        }
        _ => panic!("expected refresh deadline"),
    }
    assert_eq!(c.scan.stops, 1);
    assert_eq!(c.state(), State::Faulted);
}

#[test]
fn logic_demo_keeps_bias_off_and_returns_idle_after_shutdown() {
    let event = Cell::new(None);
    let time = Cell::new(0);
    let mut c = controller(&event);
    let mut delay = Delay(&time);
    assert!(c.initialize(&mut delay, || time.get()).is_ok());
    c.bus.forbid_bias = true;
    let report = c.logic_check(&mut (), &mut delay, || time.get()).unwrap();
    assert_eq!(report.rows, 32);
    assert_eq!(report.counts, diagnostic::EXPECTED);
    // Independent expectations from the characterized builds, not the
    // implementation's selected constant or the mock's returned counts.
    #[cfg(feature = "iram-transport")]
    let expected_guard = 2;
    #[cfg(not(feature = "iram-transport"))]
    let expected_guard = 1;
    for (index, actual) in c.scan.diagnostic_guards.iter().enumerate() {
        assert_eq!(*actual, Some((expected_guard, index % 2 == 1)));
    }
    assert_eq!(c.scan.rows, 32);
    assert_eq!(c.scan.repeats, 16);
    assert_eq!(c.scan.starts, 1);
    assert_eq!(c.scan.stops, 1);
    assert_eq!(c.state(), State::Idle);
    assert_eq!(c.bus.out, 0xc0);
    assert_eq!(c.bus.gate, 0xfe);
}

#[test]
fn logic_demo_failure_retains_cleanup_and_never_rearms() {
    let event = Cell::new(None);
    let time = Cell::new(0);
    let mut c = controller(&event);
    let mut delay = Delay(&time);
    assert!(c.initialize(&mut delay, || time.get()).is_ok());
    c.bus.forbid_bias = true;
    c.scan.fail_row = Some(3);
    match c.logic_check(&mut (), &mut delay, || time.get()) {
        Err(diagnostic::Error::Row {
            index: 2, cleanup, ..
        }) => assert!(cleanup.verified()),
        _ => panic!("expected logic diagnostic failure"),
    }
    assert_eq!(c.scan.rows, 3);
    assert_eq!(c.scan.stops, 1);
    assert_eq!(c.state(), State::Faulted);
    assert!(c.logic_check(&mut (), &mut delay, || time.get()).is_err());
    assert_eq!(c.scan.rows, 3);
}

#[test]
fn wrong_pad_count_stops_diagnostic_and_preserves_evidence() {
    let event = Cell::new(None);
    let time = Cell::new(0);
    let mut c = controller(&event);
    let mut delay = Delay(&time);
    assert!(c.initialize(&mut delay, || time.get()).is_ok());
    c.bus.forbid_bias = true;
    c.scan.bad_count_row = Some(5);
    match c.logic_check(&mut (), &mut delay, || time.get()) {
        Err(diagnostic::Error::Counts {
            index: 4,
            actual,
            cleanup,
        }) => {
            assert_eq!(actual.sph_low, 319);
            assert!(cleanup.verified());
        }
        _ => panic!("expected pad count mismatch"),
    }
    assert_eq!(c.scan.rows, 5);
    assert_eq!(c.state(), State::Faulted);
}

#[test]
fn timing_sweep_records_all_guards_and_never_qualifies_power() {
    let event = Cell::new(None);
    let time = Cell::new(0);
    let mut c = controller(&event);
    let mut delay = Delay(&time);
    assert!(c.initialize(&mut delay, || time.get()).is_ok());
    c.bus.forbid_bias = true;
    c.scan.bad_count_row = Some(1);
    let report = c.timing_check(&mut (), &mut delay, || time.get()).unwrap();
    assert_eq!(report.samples[0].counts.sph_low, 319);
    for (group, guard) in report
        .samples
        .as_chunks::<4>()
        .0
        .iter()
        .zip([0, 1, 2, 3, 4, 6, 8, 12])
    {
        for (sample, pattern) in group.iter().zip([0xaa, 0x55, 0, 0xff]) {
            assert_eq!(sample.guard_periods, guard);
            assert_eq!(sample.pattern, pattern);
        }
    }
    for (index, actual) in c.scan.diagnostic_guards.iter().enumerate() {
        assert_eq!(*actual, Some(([0, 1, 2, 3, 4, 6, 8, 12][index / 4], false)));
    }
    assert_eq!(c.scan.rows, 32);
    assert_eq!(c.scan.repeats, 0);
    assert_eq!(c.scan.stops, 1);
    assert_eq!(c.bus.out, 0xc0);
    assert_eq!(c.bus.gate, 0xfe);
    assert_eq!(c.state(), State::Faulted);
    assert!(c.logic_check(&mut (), &mut delay, || time.get()).is_err());
    assert!(c.start(&mut delay, || time.get()).is_err());
    assert_eq!(c.scan.rows, 32);
}

#[test]
fn timing_sweep_transport_failure_stops_and_keeps_cleanup() {
    let event = Cell::new(None);
    let time = Cell::new(0);
    let mut c = controller(&event);
    let mut delay = Delay(&time);
    assert!(c.initialize(&mut delay, || time.get()).is_ok());
    c.bus.forbid_bias = true;
    c.scan.fail_row = Some(6);
    match c.timing_check(&mut (), &mut delay, || time.get()) {
        Err(diagnostic::Error::Row {
            index: 5, cleanup, ..
        }) => assert!(cleanup.verified()),
        _ => panic!("expected transport failure"),
    }
    assert_eq!(c.scan.rows, 6);
    assert_eq!(c.state(), State::Faulted);
}

#[test]
fn bias_check_ramps_without_oe_or_rows_and_shuts_down() {
    let event = Cell::new(None);
    let time = Cell::new(0);
    let mut c = controller(&event);
    let mut delay = Delay(&time);
    assert!(c.initialize(&mut delay, || time.get()).is_ok());
    c.bus.forbid_oe = true;
    c.bias_check(&mut delay, || time.get()).unwrap();
    assert_eq!(c.bus.bias_requests, 1);
    assert_eq!(c.bus.vcom_requests, 1);
    assert_eq!(c.scan.starts, 1);
    assert_eq!(c.scan.rows, 0);
    assert_eq!(c.scan.stops, 1);
    assert_eq!(c.state(), State::Idle);
    assert_eq!(c.bus.out, 0xc0);
    assert_eq!(c.bus.gate, 0xfe);
}

#[test]
fn bias_check_contains_uncertain_pwrup_write_and_blocks_restart() {
    let event = Cell::new(None);
    let time = Cell::new(0);
    let mut c = controller(&event);
    let mut delay = Delay(&time);
    assert!(c.initialize(&mut delay, || time.get()).is_ok());
    c.bus.forbid_oe = true;
    c.bus.fail_after_pwrup = true;
    match c.bias_check(&mut delay, || time.get()) {
        Err(OperationError::Bias { primary, cleanup }) => {
            assert_eq!(primary, bias::Error::Bus(ErrorKind::Other));
            assert!(cleanup.verified());
        }
        _ => panic!("expected failed PWRUP write"),
    }
    assert_eq!(c.bus.bias_requests, 1);
    assert_eq!(c.bus.vcom_requests, 0);
    assert_eq!(c.scan.rows, 0);
    assert_eq!(c.state(), State::Faulted);
    assert_eq!(c.bus.out, 0xc0);
    assert_eq!(c.bus.gate, 0xfe);
    assert!(c.bias_check(&mut delay, || time.get()).is_err());
    assert!(c.start(&mut delay, || time.get()).is_err());
    assert_eq!(c.bus.bias_requests, 1);
}

#[test]
fn bias_check_failed_stop_preserves_fault_and_cleanup() {
    let event = Cell::new(None);
    let time = Cell::new(0);
    let mut c = controller(&event);
    let mut delay = Delay(&time);
    assert!(c.initialize(&mut delay, || time.get()).is_ok());
    c.bus.forbid_oe = true;
    c.scan.fail_stop = true;
    match c.bias_check(&mut delay, || time.get()) {
        Err(OperationError::Shutdown(cleanup)) => {
            assert_eq!(cleanup.transport, Err(ErrorKind::Other));
            assert!(cleanup.power.is_ok());
            assert!(!cleanup.verified());
        }
        _ => panic!("expected failed shutdown"),
    }
    assert_eq!(c.state(), State::Faulted);
    assert_eq!(c.bus.out, 0xc0);
    assert_eq!(c.bus.gate, 0xfe);
}

#[test]
fn repeated_row_failure_aborts_frame_and_contains() {
    let event = Cell::new(None);
    let time = Cell::new(0);
    let mut c = controller(&event);
    let mut delay = Delay(&time);
    let bytes = [0xff; crate::FRAME_BYTES];
    let frame = crate::Frame::from_bytes(&bytes).unwrap();
    c.initialize(&mut delay, || time.get()).unwrap();
    c.scan.fail_row = Some(2);
    match c.refresh(frame, &mut delay, || time.get()) {
        Err(RefreshError::Frame {
            index: 0,
            primary: OperationError::Frame { cleanup, .. },
            ..
        }) => assert!(cleanup.verified()),
        _ => panic!("expected failed repeated row"),
    }
    assert_eq!(c.scan.rows, 2);
    assert_eq!(c.scan.repeats, 1);
    assert_eq!(c.state(), State::Faulted);
    assert!(c.refresh(frame, &mut delay, || time.get()).is_err());
    assert_eq!(c.scan.rows, 2);
}

#[test]
fn refresh_profile_groups_frames_and_preserves_normal_scan() {
    use super::refresh::{ProfileCollector, ProfileEvent};

    let event = Cell::new(None);
    let time = Cell::new(0);
    let ticks = Cell::new(0);
    let mut profile = ProfileCollector::new();
    let mut c = controller(&event);
    let mut delay = Delay(&time);
    let bytes = [0xff; crate::FRAME_BYTES];
    let frame = crate::Frame::from_bytes(&bytes).unwrap();
    c.initialize(&mut delay, || time.get()).unwrap();
    c.refresh_observed(
        frame,
        &mut delay,
        || time.get(),
        |event| {
            ticks.set(ticks.get() + 10);
            profile.record(event, ticks.get());
        },
    )
    .unwrap();
    let p = profile.finish();
    assert!(p.valid);
    for (group, count) in [(p.uniform, 49), (p.image, 9)] {
        assert_eq!(group.frames, count);
        assert_eq!(group.rail_before_us, count as u64 * 10);
        assert_eq!(group.spv_us, count as u64 * 20);
        assert_eq!(group.setup_us, count as u64 * 50);
        assert_eq!(group.rows_us, count as u64 * 10);
        assert_eq!(group.settle_us, count as u64 * 10);
        assert_eq!(group.rail_after_us, count as u64 * 10);
    }
    assert_eq!(p.power_up_us, 10);
    assert_eq!(p.shutdown_us, 10);
    assert_eq!(p.total_us, p.power_up_us + p.scan_us + p.shutdown_us);
    assert_eq!(c.scan.rows, 58 * 720);
    assert_eq!(c.scan.repeats, 49 * 719);
    assert_eq!(c.state(), State::Idle);
    let mut profile = ProfileCollector::new();
    profile.record(ProfileEvent::Begin, 10);
    profile.record(ProfileEvent::ScanBegin, 9);
    assert!(!profile.finish().valid);
}

#[cfg(feature = "encoded-demo")]
mod encoded_refresh {
    use super::std::{vec, vec::Vec};
    use super::*;
    use crate::{
        Frame, HEIGHT, ROW_BYTES,
        encoded::{ENCODED_BYTES, EncodedFrame, encode},
        refresh_plan::FrameStep,
        scanline::DMA_ROW_BYTES,
    };

    fn image_bytes() -> Vec<u8> {
        // Encode the row index into the first pixels, then vary shades
        // across the rest of the row. Rows and phases must be distinguishable.
        let mut bytes = vec![0; crate::FRAME_BYTES];
        for (y, row) in bytes.chunks_exact_mut(ROW_BYTES).enumerate() {
            for (x, byte) in row.iter_mut().enumerate() {
                *byte = ((x * 19 + y * 31 + (x ^ y) * 7) & 255) as u8;
            }
            for (bit, byte) in row[..10].iter_mut().enumerate() {
                *byte = if y & (1 << bit) == 0 { 0x00 } else { 0xff };
            }
        }
        bytes
    }

    #[test]
    fn encoded_consumer_matches_complete_gray_scan() {
        use super::refresh::ProfileEvent;

        let bytes = image_bytes();
        let gray = Frame::from_bytes(&bytes).unwrap();
        let mut storage = vec![0; ENCODED_BYTES];
        assert!(encode(gray, &mut storage));
        let encoded = EncodedFrame::checked_against(&storage, gray).unwrap();

        let event = Cell::new(None);
        let time = Cell::new(0);
        let mut delay = Delay(&time);
        let mut c = controller(&event);
        c.initialize(&mut delay, || time.get()).unwrap();
        c.scan.trace = Some(Vec::new());
        c.scan.timing_trace = Some(Vec::new());
        let mut gray_events = Vec::new();
        c.refresh_observed(
            gray,
            &mut delay,
            || time.get(),
            |event| {
                gray_events.push(event);
            },
        )
        .unwrap();
        assert_eq!(c.state(), State::Idle);
        let gray_trace = c.scan.trace.take().unwrap();
        let gray_timing = c.scan.timing_trace.take().unwrap();
        assert_eq!(gray_trace.len(), 58 * HEIGHT);
        assert_eq!(c.scan.repeats, 49 * (HEIGHT - 1));

        let mut c = controller(&event);
        c.initialize(&mut delay, || time.get()).unwrap();
        c.scan.trace = Some(Vec::new());
        c.scan.timing_trace = Some(Vec::new());
        let mut encoded_events = Vec::new();
        c.refresh_encoded_observed(
            encoded,
            &mut delay,
            || time.get(),
            |event| {
                encoded_events.push(event);
            },
        )
        .unwrap();
        let trace = c.scan.trace.take().unwrap();
        assert_eq!(trace.len(), 58 * HEIGHT);
        assert_eq!(trace, gray_trace);
        assert_eq!(c.scan.timing_trace.take().unwrap(), gray_timing);
        assert_eq!(encoded_events, gray_events);
        assert_eq!(
            encoded_events
                .iter()
                .filter(|event| **event == ProfileEvent::FrameBegin(false))
                .count(),
            9
        );

        // Independently specify the cleaning passes and final park.
        let mut cleaning = vec![0xaa];
        cleaning.extend([0x55; 11]);
        cleaning.push(0);
        cleaning.extend([0xaa; 11]);
        cleaning.push(0);
        cleaning.extend([0x55; 11]);
        cleaning.push(0);
        cleaning.extend([0xaa; 11]);
        assert_eq!(cleaning.len(), 48);
        for (index, value) in cleaning.into_iter().enumerate() {
            for row in &trace[index * HEIGHT..(index + 1) * HEIGHT] {
                assert_eq!(&row[..320], &[value; 320]);
                assert_eq!(&row[320..], &[0; 16]);
            }
        }
        for (phase, rows) in trace[48 * HEIGHT..56 * HEIGHT]
            .chunks_exact(HEIGHT)
            .enumerate()
        {
            for (y, row) in rows.iter().enumerate() {
                let offset = (phase * HEIGHT + y) * DMA_ROW_BYTES;
                assert_eq!(row.as_slice(), &storage[offset..offset + DMA_ROW_BYTES]);
            }
        }
        assert!(
            trace[56 * HEIGHT..57 * HEIGHT]
                .iter()
                .all(|row| *row == [0; DMA_ROW_BYTES])
        );
        for row in &trace[57 * HEIGHT..] {
            assert_eq!(&row[..320], &[0xff; 320]);
            assert_eq!(&row[320..], &[0; 16]);
        }
        assert_eq!(c.scan.repeats, 50 * (HEIGHT - 1));
        assert_eq!(c.scan.starts, 1);
        assert_eq!(c.scan.stops, 1);
        assert_eq!(c.state(), State::Idle);
        assert_eq!(c.bus.out, 0xc0);
        assert_eq!(c.bus.gate, 0xfe);
    }

    #[test]
    fn encoded_row_failure_preserves_primary_and_cleanup_errors() {
        let bytes = image_bytes();
        let gray = Frame::from_bytes(&bytes).unwrap();
        let mut storage = vec![0; ENCODED_BYTES];
        assert!(encode(gray, &mut storage));
        let encoded = EncodedFrame::checked_against(&storage, gray).unwrap();

        for fail_stop in [false, true] {
            let event = Cell::new(None);
            let time = Cell::new(0);
            let mut c = controller(&event);
            let mut delay = Delay(&time);
            c.initialize(&mut delay, || time.get()).unwrap();
            let failed_row = 51 * HEIGHT + 17;
            c.scan.fail_row = Some(failed_row);
            c.scan.fail_stop = fail_stop;
            match c.refresh_encoded_observed(encoded, &mut delay, || time.get(), |_| {}) {
                Err(RefreshError::Frame {
                    index: 51,
                    step: FrameStep::Image(3),
                    primary:
                        OperationError::Frame {
                            primary:
                                frame_scan::Error::Io(FrameIoError::Transport(ErrorKind::Other)),
                            cleanup,
                        },
                }) => {
                    assert_eq!(cleanup.verified(), !fail_stop);
                    assert_eq!(
                        cleanup.transport,
                        if fail_stop {
                            Err(ErrorKind::Other)
                        } else {
                            Ok(())
                        }
                    );
                    assert!(cleanup.power.as_ref().unwrap().digital_shutdown_verified());
                }
                result => panic!("unexpected encoded failure: {result:?}"),
            }
            assert_eq!(c.scan.rows, failed_row);
            assert_eq!(c.scan.starts, 1);
            assert_eq!(c.scan.stops, 1);
            assert_eq!(c.state(), State::Faulted);
            assert_eq!(c.bus.out, 0xc0);
            assert_eq!(c.bus.gate, 0xfe);
            assert!(matches!(
                c.refresh_encoded_observed(encoded, &mut delay, || time.get(), |_| {}),
                Err(RefreshError::Start(OperationError::InvalidState(
                    State::Faulted
                )))
            ));
            assert!(matches!(
                c.refresh(gray, &mut delay, || time.get()),
                Err(RefreshError::Start(OperationError::InvalidState(
                    State::Faulted
                )))
            ));
            assert_eq!(c.scan.rows, failed_row);
            assert_eq!(c.scan.starts, 1);
            assert_eq!(c.scan.stops, 1);
        }
    }
}

impl diagnostic::NativeSequenceScan for Scan<'_> {
    type Storage = Result<(), ErrorKind>;
    fn stage_native_sequence(
        &mut self,
        storage: Self::Storage,
        plan: diagnostic::NativeRowsPlan,
    ) -> Result<(), ErrorKind> {
        assert_eq!(self.starts, 0);
        assert!(!self.native_active);
        self.native_plan = Some(plan);
        #[cfg(feature = "transport-profile")]
        {
            self.native_profile = crate::NativeSequenceProfile::default();
        }
        storage
    }
    fn native_begin(&mut self, _: &mut ()) -> Result<(), ErrorKind> {
        assert!(!self.native_active);
        self.native_active = true;
        Ok(())
    }
    fn native_step(
        &mut self,
        _: &mut (),
        step: diagnostic::NativeStep,
        strategy: diagnostic::NativeRowsStrategy,
    ) -> Result<diagnostic::TimingSample, ErrorKind> {
        assert!(self.native_active);
        self.native_strategy = Some(strategy);
        assert_eq!(
            self.native_plan.and_then(|plan| plan.step(step.index)),
            Some(step)
        );
        #[cfg(feature = "transport-profile")]
        self.native_profile.record_row([0; 8]);
        self.native_steps += 1;
        if self.native_fail_step == Some(self.native_steps) {
            return Err(ErrorKind::Other);
        }
        let (d0_high, d1_high) = step.pattern.expected_high();
        let mut sample = diagnostic::TimingSample {
            pattern: 0,
            guard_periods: 0,
            counts: diagnostic::EXPECTED,
            d0_high,
            d1_high,
        };
        if let Some((row, case)) = self.native_bad_row
            && row == step.index
        {
            match case {
                0 => sample.counts.cl = 337,
                1 => sample.counts.sph_low = 319,
                2 => sample.counts.le = 2,
                3 => sample.d0_high -= 1,
                4 => sample.d1_high -= 1,
                _ => unreachable!(),
            }
        }
        Ok(sample)
    }
    fn native_finish(&mut self, _: &mut ()) -> Result<diagnostic::ClockRelease, ErrorKind> {
        assert!(self.native_active);
        if self.native_finish_fails {
            return Err(ErrorKind::Other);
        }
        self.native_active = false;
        let mut release = diagnostic::ClockRelease {
            driven_high: false,
            cl_before_disconnect: 336,
            handover_high: false,
            cl_after_disconnect: 336,
            cl_before_release: 336,
            released_high: true,
            cl_after_release: 336,
        };
        if let Some(case) = self.native_bad_release {
            match case {
                0 => release.driven_high = true,
                1 => release.cl_before_disconnect = 337,
                2 => release.handover_high = true,
                3 => release.cl_after_disconnect = 337,
                4 => release.cl_before_release = 337,
                5 => release.released_high = false,
                6 => release.cl_after_release = 337,
                _ => unreachable!(),
            }
        }
        Ok(release)
    }
    #[cfg(feature = "transport-profile")]
    fn native_profile(&self) -> crate::NativeSequenceProfile {
        self.native_profile
    }
}

#[test]
fn native_plans_have_exact_row_sequences() {
    use super::diagnostic::NativeRowsPlan;
    for (plan, rows, first, last, first_slot, last_slot) in [
        (
            NativeRowsPlan::TwoAsymmetric,
            2,
            crate::dma_timing::NativeRowPattern::ProbeD0,
            crate::dma_timing::NativeRowPattern::ProbeD1,
            0,
            1,
        ),
        (
            NativeRowsPlan::ThirtyTwo,
            32,
            crate::dma_timing::NativeRowPattern::ProbeMixed,
            crate::dma_timing::NativeRowPattern::ProbeMixed,
            0,
            0,
        ),
        (
            NativeRowsPlan::UniformFrame,
            720,
            crate::dma_timing::NativeRowPattern::UniformAA,
            crate::dma_timing::NativeRowPattern::UniformAA,
            0,
            0,
        ),
    ] {
        assert_eq!(plan.rows(), rows);
        assert_eq!(plan.step(rows), None);
        for index in 0..rows {
            let step = plan.step(index).unwrap();
            assert_eq!(step.index, index);
            assert_eq!(step.pattern, if index == 0 { first } else { last });
            assert_eq!(step.slot, if index == 0 { first_slot } else { last_slot });
        }
    }
}

#[test]
fn native_sequence_forwards_experiment_strategy() {
    use super::diagnostic::{NativeRowsPlan, NativeRowsStrategy};
    for strategy in [
        NativeRowsStrategy::Baseline,
        NativeRowsStrategy::ReuseDescriptor,
        NativeRowsStrategy::SkipReset,
        NativeRowsStrategy::ReuseAndSkipReset,
    ] {
        let event = Cell::new(None);
        let time = Cell::new(0);
        let mut c = controller(&event);
        let mut delay = Delay(&time);
        c.initialize(&mut delay, || time.get()).unwrap();
        c.bus.forbid_bias = true;
        c.bus.forbid_oe = true;
        let report = c
            .native_rows_check_strategy(
                &mut (),
                Ok(()),
                diagnostic::NativeSequence {
                    plan: NativeRowsPlan::TwoAsymmetric,
                    strategy,
                },
                &mut delay,
                || time.get(),
                || time.get(),
            )
            .unwrap();
        assert_eq!(report.strategy, strategy);
        assert_eq!(c.scan.native_strategy, Some(strategy));
        assert_eq!(c.scan.native_steps, 2);
        assert_eq!(c.state(), State::Faulted);
        assert!(
            c.native_rows_check_strategy(
                &mut (),
                Ok(()),
                diagnostic::NativeSequence {
                    plan: NativeRowsPlan::TwoAsymmetric,
                    strategy,
                },
                &mut delay,
                || time.get(),
                || time.get(),
            )
            .is_err()
        );
        assert!(c.bias_check(&mut delay, || time.get()).is_err());
    }
}

#[test]
fn native_sequence_runs_plan_and_remains_terminal() {
    use super::diagnostic::NativeRowsPlan;
    for plan in [
        NativeRowsPlan::TwoAsymmetric,
        NativeRowsPlan::ThirtyTwo,
        NativeRowsPlan::UniformFrame,
    ] {
        let event = Cell::new(None);
        let time = Cell::new(0);
        let mut c = controller(&event);
        let mut delay = Delay(&time);
        c.initialize(&mut delay, || time.get()).unwrap();
        c.bus.forbid_bias = true;
        c.bus.forbid_oe = true;
        let report = c
            .native_rows_check(
                &mut (),
                Ok(()),
                plan,
                &mut delay,
                || time.get(),
                || time.get(),
            )
            .unwrap();
        assert_eq!(report.plan, plan);
        assert_eq!(report.rows, plan.rows());
        assert_eq!(report.strategy, diagnostic::NativeRowsStrategy::Baseline);
        #[cfg(feature = "transport-profile")]
        {
            assert_eq!(report.profile.phase_us, [0; 7]);
            assert_eq!(report.profile.i2c_checks, plan.rows() + 1);
            assert_eq!(report.profile.i2c_us, 0);
            assert!(report.profile.valid);
        }
        assert_eq!(c.scan.native_steps, plan.rows());
        assert_eq!(c.scan.native_plan, Some(plan));
        assert!(!c.scan.native_active);
        assert_eq!(report.first.counts, diagnostic::EXPECTED);
        assert_eq!(report.last.counts, diagnostic::EXPECTED);
        let (first, last) = match plan {
            NativeRowsPlan::TwoAsymmetric => ((96, 0), (0, 160)),
            NativeRowsPlan::ThirtyTwo => ((96, 160), (96, 160)),
            NativeRowsPlan::UniformFrame => ((0, 320), (0, 320)),
        };
        assert_eq!((report.first.d0_high, report.first.d1_high), first);
        assert_eq!((report.last.d0_high, report.last.d1_high), last);
        assert_eq!(c.scan.starts, 0);
        assert_eq!(c.scan.stops, 1);
        assert_eq!(c.state(), State::Faulted);
        assert_eq!(c.bus.out, 0xc0);
        assert_eq!(c.bus.gate, 0xfe);
        assert_eq!(c.bus.bias_requests, 0);
        assert_eq!(c.bus.vcom_requests, 0);
        assert!(
            c.native_rows_check(
                &mut (),
                Ok(()),
                plan,
                &mut delay,
                || time.get(),
                || time.get()
            )
            .is_err()
        );
        assert!(c.bias_check(&mut delay, || time.get()).is_err());
        assert!(c.logic_check(&mut (), &mut delay, || time.get()).is_err());
        assert_eq!(c.scan.native_steps, plan.rows());
    }
}

#[test]
fn native_sequence_stage_failure_does_not_touch_power() {
    let event = Cell::new(None);
    let time = Cell::new(0);
    let mut c = controller(&event);
    let mut delay = Delay(&time);
    c.initialize(&mut delay, || time.get()).unwrap();
    c.bus.forbid_bias = true;
    c.bus.forbid_oe = true;
    let before_writes = c.bus.writes;
    let plan = diagnostic::NativeRowsPlan::TwoAsymmetric;
    match c.native_rows_check(
        &mut (),
        Err(ErrorKind::Other),
        plan,
        &mut delay,
        || time.get(),
        || time.get(),
    ) {
        Err(diagnostic::Error::NativeStage {
            primary: ErrorKind::Other,
            stop: Ok(()),
        }) => {}
        other => panic!("unexpected stage result: {other:?}"),
    }
    assert_eq!(c.bus.writes, before_writes);
    assert_eq!(c.scan.native_steps, 0);
    assert_eq!(c.scan.stops, 1);
    assert_eq!(c.state(), State::Faulted);
    assert_eq!(c.bus.out, 0xc0);
    assert_eq!(c.bus.gate, 0xfe);
    assert!(
        c.native_rows_check(
            &mut (),
            Ok(()),
            plan,
            &mut delay,
            || time.get(),
            || time.get()
        )
        .is_err()
    );
    assert!(c.bias_check(&mut delay, || time.get()).is_err());
}

#[test]
fn native_sequence_row_failure_retains_cleanup_and_never_rearms() {
    use super::diagnostic::NativeRowsPlan;
    for (plan, failed_step) in [
        (NativeRowsPlan::TwoAsymmetric, 1),
        (NativeRowsPlan::TwoAsymmetric, 2),
        (NativeRowsPlan::ThirtyTwo, 17),
        (NativeRowsPlan::ThirtyTwo, 32),
        (NativeRowsPlan::UniformFrame, 720),
    ] {
        for fail_stop in [false, true] {
            let event = Cell::new(None);
            let time = Cell::new(0);
            let mut c = controller(&event);
            let mut delay = Delay(&time);
            c.initialize(&mut delay, || time.get()).unwrap();
            c.bus.forbid_bias = true;
            c.bus.forbid_oe = true;
            c.scan.native_fail_step = Some(failed_step);
            c.scan.fail_stop = fail_stop;
            match c.native_rows_check(
                &mut (),
                Ok(()),
                plan,
                &mut delay,
                || time.get(),
                || time.get(),
            ) {
                Err(diagnostic::Error::Row {
                    index,
                    primary: ErrorKind::Other,
                    cleanup,
                }) => {
                    assert_eq!(index, failed_step - 1);
                    assert_eq!(cleanup.verified(), !fail_stop);
                    assert_eq!(
                        cleanup.transport,
                        if fail_stop {
                            Err(ErrorKind::Other)
                        } else {
                            Ok(())
                        }
                    );
                    assert!(cleanup.power.as_ref().unwrap().digital_shutdown_verified());
                }
                other => panic!("unexpected row failure: {other:?}"),
            }
            assert_eq!(c.scan.native_steps, failed_step);
            assert!(!c.scan.native_active);
            assert_eq!(c.scan.stops, 1);
            assert_eq!(c.state(), State::Faulted);
            assert_eq!(c.bus.out, 0xc0);
            assert_eq!(c.bus.gate, 0xfe);
            assert!(
                c.native_rows_check(
                    &mut (),
                    Ok(()),
                    plan,
                    &mut delay,
                    || time.get(),
                    || time.get()
                )
                .is_err()
            );
            assert!(c.bias_check(&mut delay, || time.get()).is_err());
        }
    }
}

#[test]
fn native_sequence_count_and_release_failures_stop_and_clean_up() {
    use super::diagnostic::NativeRowsPlan;
    for plan in [
        NativeRowsPlan::TwoAsymmetric,
        NativeRowsPlan::ThirtyTwo,
        NativeRowsPlan::UniformFrame,
    ] {
        let row = if plan.rows() == 2 { 0 } else { plan.rows() - 1 };
        for case in 0..5 {
            let event = Cell::new(None);
            let time = Cell::new(0);
            let mut c = controller(&event);
            let mut delay = Delay(&time);
            c.initialize(&mut delay, || time.get()).unwrap();
            c.bus.forbid_bias = true;
            c.bus.forbid_oe = true;
            c.scan.native_bad_row = Some((row, case));
            let (expected_d0, expected_d1) = plan.step(row).unwrap().pattern.expected_high();
            match c.native_rows_check(
                &mut (),
                Ok(()),
                plan,
                &mut delay,
                || time.get(),
                || time.get(),
            ) {
                Err(diagnostic::Error::NativeSequenceCounts {
                    plan: actual_plan,
                    index,
                    actual,
                    cleanup,
                }) => {
                    assert_eq!(actual_plan, plan);
                    assert_eq!(index, row);
                    match case {
                        0 => assert_eq!(actual.counts.cl, 337),
                        1 => assert_eq!(actual.counts.sph_low, 319),
                        2 => assert_eq!(actual.counts.le, 2),
                        3 => assert_eq!(actual.d0_high, expected_d0 - 1),
                        4 => assert_eq!(actual.d1_high, expected_d1 - 1),
                        _ => unreachable!(),
                    }
                    assert!(cleanup.verified());
                }
                other => panic!("unexpected count failure: {other:?}"),
            }
            assert_eq!(c.scan.native_steps, row + 1);
            assert!(!c.scan.native_active);
            assert_eq!(c.scan.stops, 1);
            assert_eq!(c.state(), State::Faulted);
            assert_eq!(c.bus.out, 0xc0);
            assert_eq!(c.bus.gate, 0xfe);
            assert!(
                c.native_rows_check(
                    &mut (),
                    Ok(()),
                    plan,
                    &mut delay,
                    || time.get(),
                    || time.get()
                )
                .is_err()
            );
        }
        for case in 0..7 {
            let event = Cell::new(None);
            let time = Cell::new(0);
            let mut c = controller(&event);
            let mut delay = Delay(&time);
            c.initialize(&mut delay, || time.get()).unwrap();
            c.bus.forbid_bias = true;
            c.bus.forbid_oe = true;
            c.scan.native_bad_release = Some(case);
            match c.native_rows_check(
                &mut (),
                Ok(()),
                plan,
                &mut delay,
                || time.get(),
                || time.get(),
            ) {
                Err(diagnostic::Error::NativeSequenceRelease {
                    plan: actual_plan,
                    actual,
                    cleanup,
                }) => {
                    assert_eq!(actual_plan, plan);
                    match case {
                        0 => assert!(actual.driven_high),
                        1 => assert_eq!(actual.cl_before_disconnect, 337),
                        2 => assert!(actual.handover_high),
                        3 => assert_eq!(actual.cl_after_disconnect, 337),
                        4 => assert_eq!(actual.cl_before_release, 337),
                        5 => assert!(!actual.released_high),
                        6 => assert_eq!(actual.cl_after_release, 337),
                        _ => unreachable!(),
                    }
                    assert!(cleanup.verified());
                }
                other => panic!("unexpected release failure: {other:?}"),
            }
            assert_eq!(c.scan.native_steps, plan.rows());
            assert!(!c.scan.native_active);
            assert_eq!(c.scan.stops, 1);
            assert_eq!(c.state(), State::Faulted);
            assert!(
                c.native_rows_check(
                    &mut (),
                    Ok(()),
                    plan,
                    &mut delay,
                    || time.get(),
                    || time.get()
                )
                .is_err()
            );
        }
    }
}

#[test]
fn native_sequence_finish_failure_retains_cleanup() {
    let event = Cell::new(None);
    let time = Cell::new(0);
    let mut c = controller(&event);
    let mut delay = Delay(&time);
    c.initialize(&mut delay, || time.get()).unwrap();
    c.bus.forbid_bias = true;
    c.bus.forbid_oe = true;
    c.scan.native_finish_fails = true;
    let plan = diagnostic::NativeRowsPlan::TwoAsymmetric;
    match c.native_rows_check(
        &mut (),
        Ok(()),
        plan,
        &mut delay,
        || time.get(),
        || time.get(),
    ) {
        Err(diagnostic::Error::NativeFinish {
            primary: ErrorKind::Other,
            cleanup,
        }) => assert!(cleanup.verified()),
        other => panic!("unexpected finish failure: {other:?}"),
    }
    assert_eq!(c.scan.native_steps, 2);
    assert!(!c.scan.native_active);
    assert_eq!(c.scan.stops, 1);
    assert_eq!(c.state(), State::Faulted);
    assert!(
        c.native_rows_check(
            &mut (),
            Ok(()),
            plan,
            &mut delay,
            || time.get(),
            || time.get()
        )
        .is_err()
    );
}

impl diagnostic::NativeScan for Scan<'_> {
    type Storage = Result<(), ErrorKind>;
    fn stage_native(&mut self, storage: Self::Storage) -> Result<(), ErrorKind> {
        assert_eq!(self.starts, 0);
        storage
    }
    fn native_row(&mut self, _: &mut ()) -> Result<diagnostic::NativeCounts, ErrorKind> {
        self.rows += 1;
        if self.fail_row.is_some() {
            return Err(ErrorKind::Other);
        }
        Ok(diagnostic::NativeCounts {
            cl_after_settle: if self.bad_count_row == Some(8) {
                337
            } else {
                336
            },
            cl_before_tx: if self.bad_count_row == Some(6) { 1 } else { 0 },
            cl_after_latch: if self.bad_count_row == Some(7) {
                335
            } else {
                336
            },
            release: diagnostic::ClockRelease {
                driven_high: self.bad_count_row == Some(9),
                cl_before_disconnect: if self.bad_count_row == Some(10) {
                    337
                } else {
                    336
                },
                handover_high: self.bad_count_row == Some(11),
                cl_after_disconnect: if self.bad_count_row == Some(12) {
                    337
                } else {
                    336
                },
                cl_before_release: if self.bad_count_row == Some(13) {
                    337
                } else {
                    336
                },
                released_high: self.bad_count_row != Some(14),
                cl_after_release: if self.bad_count_row == Some(15) {
                    337
                } else {
                    336
                },
            },
            final_sample: diagnostic::TimingSample {
                pattern: 0,
                guard_periods: 0,
                counts: diagnostic::PadCounts {
                    cl: if self.bad_count_row == Some(5) {
                        337
                    } else {
                        336
                    },
                    sph_low: 320,
                    le: 1,
                },
                d0_high: if self.bad_count_row == Some(2) {
                    95
                } else {
                    96
                },
                d1_high: 160,
            },
        })
    }
}

#[test]
fn native_single_row_is_terminal_even_after_verified_cleanup() {
    for case in 0..16 {
        let event = Cell::new(None);
        let time = Cell::new(0);
        let mut c = controller(&event);
        let mut delay = Delay(&time);
        c.initialize(&mut delay, || time.get()).unwrap();
        c.bus.forbid_bias = true;
        c.bus.forbid_oe = true;
        c.scan.fail_row = (case == 1).then_some(1);
        c.scan.bad_count_row = if case == 2 || (5..=15).contains(&case) {
            Some(case)
        } else {
            None
        };
        c.scan.fail_stop = case == 1 || case == 3;
        let storage = if case == 4 {
            Err(ErrorKind::Other)
        } else {
            Ok(())
        };
        let before_writes = c.bus.writes;
        let result = c.native_check(&mut (), storage, &mut delay, || time.get());
        match (case, result) {
            (0, Ok(_)) => {}
            (
                1,
                Err(diagnostic::Error::Row {
                    primary: ErrorKind::Other,
                    cleanup,
                    ..
                }),
            ) => assert!(cleanup.transport.is_err()),
            (
                2 | 5..=15,
                Err(diagnostic::Error::NativeCounts {
                    actual, cleanup, ..
                }),
            ) => {
                match case {
                    2 => assert_eq!(actual.final_sample.d0_high, 95),
                    5 => assert_eq!(actual.final_sample.counts.cl, 337),
                    6 => assert_eq!(actual.cl_before_tx, 1),
                    7 => assert_eq!(actual.cl_after_latch, 335),
                    8 => assert_eq!(actual.cl_after_settle, 337),
                    9 => assert!(actual.release.driven_high),
                    10 => assert_eq!(actual.release.cl_before_disconnect, 337),
                    11 => assert!(actual.release.handover_high),
                    12 => assert_eq!(actual.release.cl_after_disconnect, 337),
                    13 => assert_eq!(actual.release.cl_before_release, 337),
                    14 => assert!(!actual.release.released_high),
                    15 => assert_eq!(actual.release.cl_after_release, 337),
                    _ => unreachable!(),
                }
                assert!(cleanup.verified())
            }
            (3, Err(diagnostic::Error::Shutdown(cleanup))) => assert!(cleanup.transport.is_err()),
            (
                4,
                Err(diagnostic::Error::NativeStage {
                    primary: ErrorKind::Other,
                    stop: Ok(()),
                }),
            ) => assert_eq!(c.bus.writes, before_writes),
            other => panic!("{other:?}"),
        }
        assert_eq!(c.scan.stops, 1);
        assert_eq!(c.state(), State::Faulted);
        assert_eq!(c.bus.out, 0xc0);
        assert_eq!(c.bus.gate, 0xfe);
        assert!(
            c.native_check(&mut (), Ok(()), &mut delay, || time.get())
                .is_err()
        );
        assert!(c.bias_check(&mut delay, || time.get()).is_err());
        assert_eq!(c.scan.rows, usize::from(case != 4));
    }
}
