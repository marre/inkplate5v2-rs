// SPDX-License-Identifier: Apache-2.0

use super::super::{standby, supervision::IrqLine};
use super::{Cleanup, Controller, OperationError, State, logic};
use crate::{
    Frame,
    native16::{
        NativeLogicReport, NativeLogicStage, NativeReleaseReport, NativeRowCaseReport,
        PadCountValues,
    },
};
use embedded_hal::{delay::DelayNs, i2c::I2c};

pub(crate) trait NativeLogicProbe {
    fn begin(&mut self);
    fn resume_cl(&mut self);
    fn pause(&mut self);
    fn disconnect(&mut self);
    fn counts(&self) -> PadCountValues;
}

pub(crate) trait Native16LogicScan: Native16Scan {
    type Probe: NativeLogicProbe;

    fn native_attach_probe(&mut self, probe: &mut Self::Probe) -> Result<(), Self::Error>;
    fn native_route_idle(&mut self, probe: &mut Self::Probe) -> Result<(), Self::Error>;
    fn native_logic_run(
        &mut self,
        frame: Frame<'_>,
        stage: NativeLogicStage,
        probe: &mut Self::Probe,
    ) -> Result<NativeLogicReport, Self::Error>;
    fn native_logic_finish(
        &mut self,
        probe: &mut Self::Probe,
    ) -> Result<NativeReleaseReport, Self::Error>;
}

pub(crate) trait Native16Scan: super::ScanControl {
    fn native_configure(&mut self) -> Result<(), Self::Error>;
    fn native_begin_session(&mut self) -> Result<(), Self::Error>;
    fn native_run_cases(
        &mut self,
        frame: Frame<'_>,
        on_case: &mut dyn FnMut(NativeRowCaseReport),
    ) -> Result<(), Self::Error>;
    fn native_end_session(&mut self) -> Result<(), Self::Error>;
}

#[derive(Debug)]
pub(crate) enum Native16Error<I, T> {
    Start(State),
    Operation {
        primary: T,
        transport: Result<(), T>,
        standby: Result<standby::Report<I>, standby::Error<I>>,
    },
    Quiesce {
        primary: T,
        standby: Result<standby::Report<I>, standby::Error<I>>,
    },
    Standby(Result<standby::Report<I>, standby::Error<I>>),
    StandbyUnverified(standby::Report<I>),
    EndSession {
        primary: T,
        report: standby::Report<I>,
    },
}

impl<I: I2c, T: Native16Scan, L: IrqLine> Controller<I, T, L> {
    pub(crate) fn native16_detached_benchmark<D: DelayNs>(
        &mut self,
        frame: Frame<'_>,
        delay: &mut D,
        _now_ms: impl FnMut() -> u64,
        on_case: &mut dyn FnMut(NativeRowCaseReport),
    ) -> Result<(), Native16Error<I::Error, T::Error>> {
        if self.state != State::Idle {
            return Err(Native16Error::Start(self.state));
        }
        self.state = State::Faulted;
        let operation = self
            .scan
            .native_configure()
            .and_then(|()| self.scan.native_begin_session())
            .and_then(|()| self.scan.native_run_cases(frame, on_case));
        if let Err(primary) = operation {
            let transport = super::ScanControl::quiesce(&mut self.scan);
            let standby = standby::verify(&mut self.bus, delay);
            return Err(Native16Error::Operation {
                primary,
                transport,
                standby,
            });
        }
        if let Err(primary) = super::ScanControl::quiesce(&mut self.scan) {
            let standby = standby::verify(&mut self.bus, delay);
            return Err(Native16Error::Quiesce { primary, standby });
        }
        let report = match standby::verify(&mut self.bus, delay) {
            Ok(report) if report.digital_standby_verified() => report,
            Ok(report) => return Err(Native16Error::StandbyUnverified(report)),
            Err(error) => return Err(Native16Error::Standby(Err(error))),
        };
        if let Err(primary) = self.scan.native_end_session() {
            return Err(Native16Error::EndSession { primary, report });
        }
        Ok(())
    }
}

#[derive(Debug)]
pub(crate) enum Native16LogicError<I, T> {
    Start(OperationError<I, T>),
    Logic {
        primary: logic::Error<I>,
        cleanup: Cleanup<I, T>,
    },
    Transport {
        primary: T,
        cleanup: Cleanup<I, T>,
    },
    Shutdown(Cleanup<I, T>),
}

impl<I: I2c, T: Native16LogicScan, L: IrqLine> Controller<I, T, L> {
    pub(crate) fn native16_logic_check<D: DelayNs>(
        &mut self,
        frame: Frame<'_>,
        stage: NativeLogicStage,
        probe: &mut T::Probe,
        delay: &mut D,
        mut now_ms: impl FnMut() -> u64,
    ) -> Result<NativeLogicReport, Native16LogicError<I::Error, T::Error>> {
        if self.state != State::Idle {
            return Err(Native16LogicError::Start(OperationError::InvalidState(
                self.state,
            )));
        }
        self.state = State::Faulted;
        logic::enable_for_refresh(&mut self.bus, delay, &mut now_ms)
            .map_err(OperationError::Logic)
            .map_err(Native16LogicError::Start)?;
        macro_rules! transport_failure {
            ($primary:expr) => {{
                probe.pause();
                let cleanup = self.cleanup(delay, &mut now_ms, &mut || 0u64);
                probe.disconnect();
                return Err(Native16LogicError::Transport {
                    primary: $primary,
                    cleanup,
                });
            }};
        }
        macro_rules! logic_failure {
            ($primary:expr) => {{
                probe.pause();
                let cleanup = self.cleanup(delay, &mut now_ms, &mut || 0u64);
                probe.disconnect();
                return Err(Native16LogicError::Logic {
                    primary: $primary,
                    cleanup,
                });
            }};
        }
        if let Err(primary) = logic::verify_refresh_logic(&mut self.bus) {
            logic_failure!(primary);
        }
        if let Err(primary) = self.scan.native_configure() {
            transport_failure!(primary);
        }
        if let Err(primary) = self.scan.native_begin_session() {
            transport_failure!(primary);
        }
        if let Err(primary) = self.scan.native_attach_probe(probe) {
            transport_failure!(primary);
        }
        probe.begin();
        if let Err(primary) = self.scan.native_route_idle(probe) {
            transport_failure!(primary);
        }
        if let Err(primary) = logic::verify_refresh_logic(&mut self.bus) {
            logic_failure!(primary);
        }
        let mut report = match self.scan.native_logic_run(frame, stage, probe) {
            Ok(report) => report,
            Err(primary) => transport_failure!(primary),
        };
        if let Err(primary) = logic::verify_refresh_logic(&mut self.bus) {
            logic_failure!(primary);
        }
        let release = match self.scan.native_logic_finish(probe) {
            Ok(release) => release,
            Err(primary) => transport_failure!(primary),
        };
        report.release = release;
        report.validated = true;
        probe.disconnect();
        if let Err(primary) = logic::verify_refresh_logic(&mut self.bus) {
            let cleanup = self.cleanup(delay, &mut now_ms, &mut || 0u64);
            return Err(Native16LogicError::Logic { primary, cleanup });
        }
        let cleanup = self.cleanup(delay, &mut now_ms, &mut || 0u64);
        if !cleanup.verified() {
            return Err(Native16LogicError::Shutdown(cleanup));
        }
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::power::lifecycle::tests::{Bus, Delay, Event};
    use core::cell::Cell;
    use embedded_hal::i2c::ErrorKind;

    static FRAME: [u8; crate::FRAME_BYTES] = [0x55; crate::FRAME_BYTES];

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    enum Step {
        Configure,
        BeginSession,
        RunCases,
        EndSession,
        Quiesce,
    }

    struct MockNative<'a> {
        event: &'a Cell<Option<Event>>,
        fail: Option<Step>,
        fail_read_after_prepare: Option<&'a Cell<bool>>,
        configure_calls: usize,
        begin_calls: usize,
        run_calls: usize,
        quiesce_calls: usize,
        end_calls: usize,
        case_callbacks: usize,
    }

    impl<'a> MockNative<'a> {
        fn new(event: &'a Cell<Option<Event>>) -> Self {
            Self {
                event,
                fail: None,
                fail_read_after_prepare: None,
                configure_calls: 0,
                begin_calls: 0,
                run_calls: 0,
                quiesce_calls: 0,
                end_calls: 0,
                case_callbacks: 0,
            }
        }
    }

    impl super::super::ScanControl for MockNative<'_> {
        type Error = ErrorKind;

        fn quiesce(&mut self) -> Result<(), Self::Error> {
            self.quiesce_calls += 1;
            self.event.set(Some(Event::Stop));
            if self.fail == Some(Step::Quiesce) {
                Err(ErrorKind::Other)
            } else {
                Ok(())
            }
        }
    }

    impl Native16Scan for MockNative<'_> {
        fn native_configure(&mut self) -> Result<(), Self::Error> {
            self.configure_calls += 1;
            if self.fail == Some(Step::Configure) {
                Err(ErrorKind::Other)
            } else {
                Ok(())
            }
        }

        fn native_begin_session(&mut self) -> Result<(), Self::Error> {
            self.begin_calls += 1;
            if let Some(flag) = self.fail_read_after_prepare {
                flag.set(true);
            }
            if self.fail == Some(Step::BeginSession) {
                Err(ErrorKind::Other)
            } else {
                Ok(())
            }
        }

        fn native_run_cases(
            &mut self,
            _: Frame<'_>,
            on_case: &mut dyn FnMut(NativeRowCaseReport),
        ) -> Result<(), Self::Error> {
            self.run_calls += 1;
            let mut report = NativeRowCaseReport::EMPTY;
            report.validated = true;
            on_case(report);
            self.case_callbacks += 1;
            if let Some(flag) = self.fail_read_after_prepare {
                flag.set(true);
            }
            if self.fail == Some(Step::RunCases) {
                Err(ErrorKind::Other)
            } else {
                Ok(())
            }
        }

        fn native_end_session(&mut self) -> Result<(), Self::Error> {
            self.end_calls += 1;
            if self.fail == Some(Step::EndSession) {
                Err(ErrorKind::Other)
            } else {
                Ok(())
            }
        }
    }

    fn controller<'a>(
        event: &'a Cell<Option<Event>>,
        native: MockNative<'a>,
    ) -> Controller<Bus<'a>, MockNative<'a>> {
        Controller::new(Bus::new(event), native)
    }

    fn initialized<'a>(
        event: &'a Cell<Option<Event>>,
        time: &'a Cell<u64>,
    ) -> Controller<Bus<'a>, MockNative<'a>> {
        let mut c = controller(event, MockNative::new(event));
        c.bus.forbid_bias = true;
        c.bus.forbid_oe = true;
        c.initialize(&mut Delay(time), || time.get()).unwrap();
        c
    }

    #[test]
    fn detached_native_success_quiesces_verifies_standby_and_ends_session() {
        let event = Cell::new(None);
        let time = Cell::new(0);
        let mut c = initialized(&event, &time);
        let frame = Frame::from_bytes(&FRAME).unwrap();
        let mut cases = 0usize;
        let mut on_case = |report: NativeRowCaseReport| {
            assert!(report.validated);
            cases += 1;
        };
        assert!(
            c.native16_detached_benchmark(frame, &mut Delay(&time), || time.get(), &mut on_case)
                .is_ok()
        );
        assert_eq!(cases, 1);
        assert_eq!(c.state(), State::Faulted);
        assert_eq!(c.scan.configure_calls, 1);
        assert_eq!(c.scan.begin_calls, 1);
        assert_eq!(c.scan.run_calls, 1);
        assert_eq!(c.scan.case_callbacks, 1);
        assert_eq!(c.scan.quiesce_calls, 1);
        assert_eq!(c.scan.end_calls, 1);
        assert_eq!(event.get(), Some(Event::Stop));
        assert_eq!(c.bus.pull_enable & 0x80, 0);
        assert_eq!(c.bus.out & 0x37, 0);
        assert_eq!(c.bus.gate & 1, 0);
    }

    #[test]
    fn step_failures_quarantine_quiesce_verify_standby_and_never_retry() {
        for (step, configure, begin, run, end) in [
            (Step::Configure, 1, 0, 0, 0),
            (Step::BeginSession, 1, 1, 0, 0),
            (Step::RunCases, 1, 1, 1, 0),
        ] {
            let event = Cell::new(None);
            let time = Cell::new(0);
            let mut c = initialized(&event, &time);
            c.scan.fail = Some(step);
            let frame = Frame::from_bytes(&FRAME).unwrap();
            let result =
                c.native16_detached_benchmark(frame, &mut Delay(&time), || time.get(), &mut |_| {});
            match result {
                Err(Native16Error::Operation {
                    primary,
                    transport,
                    standby,
                }) => {
                    assert_eq!(primary, ErrorKind::Other);
                    assert_eq!(transport, Ok(()));
                    assert!(standby.as_ref().is_ok_and(|r| r.digital_standby_verified()));
                }
                other => panic!("unexpected result: {other:?}"),
            }
            assert_eq!(c.state(), State::Faulted);
            assert_eq!(c.scan.configure_calls, configure);
            assert_eq!(c.scan.begin_calls, begin);
            assert_eq!(c.scan.run_calls, run);
            assert_eq!(c.scan.quiesce_calls, 1);
            assert_eq!(c.scan.end_calls, end);
            let retry =
                c.native16_detached_benchmark(frame, &mut Delay(&time), || time.get(), &mut |_| {});
            assert!(matches!(retry, Err(Native16Error::Start(State::Faulted))));
            assert_eq!(c.scan.configure_calls, configure);
        }
    }

    #[test]
    fn quiesce_and_end_session_failures_retain_primary_and_standby_evidence() {
        {
            let event = Cell::new(None);
            let time = Cell::new(0);
            let mut c = initialized(&event, &time);
            c.scan.fail = Some(Step::Quiesce);
            let frame = Frame::from_bytes(&FRAME).unwrap();
            match c.native16_detached_benchmark(
                frame,
                &mut Delay(&time),
                || time.get(),
                &mut |_| {},
            ) {
                Err(Native16Error::Quiesce { primary, standby }) => {
                    assert_eq!(primary, ErrorKind::Other);
                    assert!(standby.as_ref().is_ok_and(|r| r.digital_standby_verified()));
                }
                other => panic!("unexpected result: {other:?}"),
            }
            assert_eq!(c.scan.quiesce_calls, 1);
            assert_eq!(c.scan.end_calls, 0);
            assert_eq!(c.state(), State::Faulted);
        }
        {
            let event = Cell::new(None);
            let time = Cell::new(0);
            let mut c = initialized(&event, &time);
            c.scan.fail = Some(Step::EndSession);
            let frame = Frame::from_bytes(&FRAME).unwrap();
            match c.native16_detached_benchmark(
                frame,
                &mut Delay(&time),
                || time.get(),
                &mut |_| {},
            ) {
                Err(Native16Error::EndSession { primary, report }) => {
                    assert_eq!(primary, ErrorKind::Other);
                    assert!(report.digital_standby_verified());
                }
                other => panic!("unexpected result: {other:?}"),
            }
            assert_eq!(c.scan.quiesce_calls, 1);
            assert_eq!(c.scan.end_calls, 1);
            assert_eq!(c.state(), State::Faulted);
        }
    }

    #[test]
    fn standby_bus_failures_retain_both_operation_and_cleanup_evidence() {
        {
            let event = Cell::new(None);
            let time = Cell::new(0);
            let mut c = initialized(&event, &time);
            let flag = Cell::new(false);
            c.bus.fail_read_when(&flag);
            c.scan.fail_read_after_prepare = Some(&flag);
            let frame = Frame::from_bytes(&FRAME).unwrap();
            match c.native16_detached_benchmark(
                frame,
                &mut Delay(&time),
                || time.get(),
                &mut |_| {},
            ) {
                Err(Native16Error::Standby(Err(_))) => {}
                other => panic!("unexpected result: {other:?}"),
            }
            assert_eq!(c.scan.quiesce_calls, 1);
            assert_eq!(c.scan.end_calls, 0);
            assert_eq!(c.state(), State::Faulted);
        }
        {
            let event = Cell::new(None);
            let time = Cell::new(0);
            let mut c = initialized(&event, &time);
            let flag = Cell::new(false);
            c.bus.fail_read_when(&flag);
            c.scan.fail_read_after_prepare = Some(&flag);
            c.scan.fail = Some(Step::RunCases);
            let frame = Frame::from_bytes(&FRAME).unwrap();
            match c.native16_detached_benchmark(
                frame,
                &mut Delay(&time),
                || time.get(),
                &mut |_| {},
            ) {
                Err(Native16Error::Operation {
                    primary,
                    transport,
                    standby,
                }) => {
                    assert_eq!(primary, ErrorKind::Other);
                    assert_eq!(transport, Ok(()));
                    assert!(standby.is_err());
                }
                other => panic!("unexpected result: {other:?}"),
            }
            assert_eq!(c.scan.end_calls, 0);
            assert_eq!(c.state(), State::Faulted);
        }
    }
}
