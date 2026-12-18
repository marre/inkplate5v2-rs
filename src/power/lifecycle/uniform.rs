// SPDX-License-Identifier: Apache-2.0

//! One-shot logic-only qualification of the explicit finite uniform chain.
//! Never requests bias, OE, GMODE or SPV; both bias and OE remain inactive.

use super::{Cleanup, Controller, OperationError, ScanControl, State, logic};
use crate::explicit_frame::uniform::{UniformCounts, UniformPlan};
use embedded_hal::{delay::DelayNs, i2c::I2c};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UniformLogicReport {
    pub rows: usize,
    pub counts: UniformCounts,
}

#[derive(Debug)]
pub(crate) enum Error<I, T> {
    Start(OperationError<I, T>),
    Logic {
        primary: logic::Error<I>,
        cleanup: Cleanup<I, T>,
    },
    Transport {
        primary: T,
        cleanup: Cleanup<I, T>,
    },
    Row {
        plan: UniformPlan,
        primary: T,
        cleanup: Cleanup<I, T>,
    },
    Counts {
        plan: UniformPlan,
        expected: UniformCounts,
        actual: UniformCounts,
        cleanup: Cleanup<I, T>,
    },
    Shutdown(Cleanup<I, T>),
    InvalidRows(usize),
}

pub(crate) trait UniformLogicScan: ScanControl {
    type Probe;

    fn configure_explicit(&mut self) -> Result<(), Self::Error>;
    fn route_explicit_idle(&mut self) -> Result<(), Self::Error>;
    fn attach_uniform_probe(&mut self, probe: &mut Self::Probe) -> Result<(), Self::Error>;
    fn measure_uniform_chain(
        &mut self,
        plan: UniformPlan,
        probe: &mut Self::Probe,
    ) -> Result<UniformCounts, Self::Error>;
}

impl<I: I2c, T: UniformLogicScan> Controller<I, T> {
    /// One staged logic-only chain. Verified standby and init are assumed.
    /// Logic supply and clock gate are enabled, pads routed only after
    /// configuration, and bias/OE are verified inactive before and after.
    /// Every outcome leaves the controller Faulted; reset is required.
    pub(crate) fn uniform_logic<D: DelayNs>(
        &mut self,
        rows: usize,
        probe: &mut T::Probe,
        delay: &mut D,
        mut now_ms: impl FnMut() -> u64,
    ) -> Result<UniformLogicReport, Error<I::Error, T::Error>> {
        if self.state != State::Idle {
            return Err(Error::Start(OperationError::InvalidState(self.state)));
        }
        self.state = State::Faulted;
        let plan = UniformPlan::from_rows(rows).ok_or(Error::InvalidRows(rows))?;
        logic::enable_for_refresh(&mut self.bus, delay, &mut now_ms)
            .map_err(|error| Error::Start(OperationError::Logic(error)))?;
        if let Err(primary) = logic::verify_refresh_logic(&mut self.bus) {
            return Err(Error::Logic {
                primary,
                cleanup: self.cleanup(delay, now_ms),
            });
        }
        if let Err(primary) = self.scan.configure_explicit() {
            return Err(Error::Transport {
                primary,
                cleanup: self.cleanup(delay, now_ms),
            });
        }
        if let Err(primary) = self.scan.route_explicit_idle() {
            return Err(Error::Transport {
                primary,
                cleanup: self.cleanup(delay, now_ms),
            });
        }
        if let Err(primary) = logic::verify_refresh_logic(&mut self.bus) {
            return Err(Error::Logic {
                primary,
                cleanup: self.cleanup(delay, now_ms),
            });
        }
        if let Err(primary) = self.scan.attach_uniform_probe(probe) {
            return Err(Error::Transport {
                primary,
                cleanup: self.cleanup(delay, now_ms),
            });
        }
        let counts = match self.scan.measure_uniform_chain(plan, probe) {
            Ok(counts) => counts,
            Err(primary) => {
                return Err(Error::Row {
                    plan,
                    primary,
                    cleanup: self.cleanup(delay, now_ms),
                });
            }
        };
        if let Err(primary) = logic::verify_refresh_logic(&mut self.bus) {
            return Err(Error::Logic {
                primary,
                cleanup: self.cleanup(delay, now_ms),
            });
        }
        let expected = plan.expected_counts();
        if counts != expected {
            return Err(Error::Counts {
                plan,
                expected,
                actual: counts,
                cleanup: self.cleanup(delay, now_ms),
            });
        }
        let cleanup = self.cleanup(delay, now_ms);
        if !cleanup.verified() {
            return Err(Error::Shutdown(cleanup));
        }
        Ok(UniformLogicReport { rows, counts })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::power::lifecycle::tests::{Bus, Delay, Event};
    use core::cell::Cell;
    use embedded_hal::i2c::ErrorKind;

    struct MockScan<'a> {
        event: &'a Cell<Option<Event>>,
        configure_calls: usize,
        route_calls: usize,
        attach_calls: usize,
        measure_calls: usize,
        quiesce_calls: usize,
        fail_configure: bool,
        fail_route: bool,
        fail_measure: bool,
        counts: Option<UniformCounts>,
        last_plan: Option<UniformPlan>,
    }

    impl<'a> MockScan<'a> {
        fn new(event: &'a Cell<Option<Event>>) -> Self {
            Self {
                event,
                configure_calls: 0,
                route_calls: 0,
                attach_calls: 0,
                measure_calls: 0,
                quiesce_calls: 0,
                fail_configure: false,
                fail_route: false,
                fail_measure: false,
                counts: None,
                last_plan: None,
            }
        }
    }

    impl ScanControl for MockScan<'_> {
        type Error = ErrorKind;

        fn establish_idle(&mut self) -> Result<(), Self::Error> {
            Err(ErrorKind::Other)
        }

        fn quiesce(&mut self) -> Result<(), Self::Error> {
            self.quiesce_calls += 1;
            self.event.set(Some(Event::Stop));
            Ok(())
        }
    }

    impl UniformLogicScan for MockScan<'_> {
        type Probe = ();

        fn configure_explicit(&mut self) -> Result<(), Self::Error> {
            self.configure_calls += 1;
            if self.fail_configure {
                Err(ErrorKind::Other)
            } else {
                Ok(())
            }
        }

        fn route_explicit_idle(&mut self) -> Result<(), Self::Error> {
            self.route_calls += 1;
            self.event.set(Some(Event::Idle));
            if self.fail_route {
                Err(ErrorKind::Other)
            } else {
                Ok(())
            }
        }

        fn attach_uniform_probe(&mut self, _: &mut ()) -> Result<(), Self::Error> {
            self.attach_calls += 1;
            Ok(())
        }

        fn measure_uniform_chain(
            &mut self,
            plan: UniformPlan,
            _: &mut (),
        ) -> Result<UniformCounts, Self::Error> {
            self.measure_calls += 1;
            self.last_plan = Some(plan);
            if self.fail_measure {
                Err(ErrorKind::Other)
            } else {
                Ok(self.counts.unwrap_or_else(|| plan.expected_counts()))
            }
        }
    }

    fn controller<'a>(event: &'a Cell<Option<Event>>) -> Controller<Bus<'a>, MockScan<'a>> {
        let mut bus = Bus::new(event);
        bus.forbid_bias = true;
        bus.forbid_oe = true;
        Controller::new(bus, MockScan::new(event))
    }

    #[test]
    fn uniform_logic_checks_inactive_controls_and_ends_faulted() {
        let event = Cell::new(None);
        let time = Cell::new(0);
        let mut c = controller(&event);
        let mut delay = Delay(&time);
        assert!(c.initialize(&mut delay, || time.get()).is_ok());
        let expected = UniformPlan::Uniform32.expected_counts();
        c.scan.counts = Some(expected);
        let report = c
            .uniform_logic(32, &mut (), &mut delay, || time.get())
            .unwrap();
        assert_eq!(report.rows, 32);
        assert_eq!(report.counts, expected);
        assert_eq!(c.scan.configure_calls, 1);
        assert_eq!(c.scan.route_calls, 1);
        assert_eq!(c.scan.attach_calls, 1);
        assert_eq!(c.scan.measure_calls, 1);
        assert_eq!(c.scan.quiesce_calls, 1);
        assert_eq!(c.scan.last_plan, Some(UniformPlan::Uniform32));
        assert_eq!(c.state(), State::Faulted);
        assert_eq!(c.bus.out, 0xc0);
        assert_eq!(c.bus.gate, 0xfe);
        assert!(matches!(
            c.uniform_logic(1, &mut (), &mut delay, || time.get()),
            Err(Error::Start(OperationError::InvalidState(State::Faulted)))
        ));
        assert_eq!(c.scan.measure_calls, 1);
        assert_eq!(c.scan.quiesce_calls, 1);
    }

    #[test]
    fn uniform_logic_count_mismatch_is_contained_and_retained() {
        let event = Cell::new(None);
        let time = Cell::new(0);
        let mut c = controller(&event);
        let mut delay = Delay(&time);
        assert!(c.initialize(&mut delay, || time.get()).is_ok());
        let plan = UniformPlan::TwoAsymmetric;
        let expected = plan.expected_counts();
        c.scan.counts = Some(UniformCounts {
            le: expected.le - 1,
            ..expected
        });
        match c.uniform_logic(2, &mut (), &mut delay, || time.get()) {
            Err(Error::Counts {
                plan: actual_plan,
                expected: actual_expected,
                actual,
                cleanup,
            }) => {
                assert_eq!(actual_plan, plan);
                assert_eq!(actual_expected, expected);
                assert_eq!(actual.le, expected.le - 1);
                assert!(cleanup.verified());
            }
            _ => panic!("expected count mismatch"),
        }
        assert_eq!(c.scan.measure_calls, 1);
        assert_eq!(c.scan.quiesce_calls, 1);
        assert_eq!(c.state(), State::Faulted);
        assert_eq!(c.bus.out, 0xc0);
        assert_eq!(c.bus.gate, 0xfe);
    }

    #[test]
    fn uniform_logic_route_or_chain_failure_cleans_up_without_rearm() {
        for fail_route in [true, false] {
            let event = Cell::new(None);
            let time = Cell::new(0);
            let mut c = controller(&event);
            let mut delay = Delay(&time);
            assert!(c.initialize(&mut delay, || time.get()).is_ok());
            c.scan.fail_route = fail_route;
            c.scan.fail_measure = !fail_route;
            let result = c.uniform_logic(1, &mut (), &mut delay, || time.get());
            match result {
                Err(Error::Transport { primary, cleanup }) if fail_route => {
                    assert_eq!(primary, ErrorKind::Other);
                    assert!(cleanup.verified());
                }
                Err(Error::Row {
                    primary, cleanup, ..
                }) if !fail_route => {
                    assert_eq!(primary, ErrorKind::Other);
                    assert!(cleanup.verified());
                }
                _ => panic!("expected retained transport failure"),
            }
            assert_eq!(c.scan.configure_calls, 1);
            assert_eq!(c.scan.route_calls, 1);
            assert_eq!(c.scan.measure_calls, if fail_route { 0 } else { 1 });
            assert_eq!(c.scan.quiesce_calls, 1);
            assert_eq!(c.state(), State::Faulted);
            assert!(
                c.uniform_logic(1, &mut (), &mut delay, || time.get())
                    .is_err()
            );
            assert_eq!(c.scan.quiesce_calls, 1);
        }
    }

    #[test]
    fn uniform_logic_rejects_invalid_rows_without_touching_scan() {
        let event = Cell::new(None);
        let time = Cell::new(0);
        let mut c = controller(&event);
        let mut delay = Delay(&time);
        assert!(c.initialize(&mut delay, || time.get()).is_ok());
        assert!(matches!(
            c.uniform_logic(3, &mut (), &mut delay, || time.get()),
            Err(Error::InvalidRows(3))
        ));
        assert_eq!(c.scan.configure_calls, 0);
        assert_eq!(c.scan.route_calls, 0);
        assert_eq!(c.scan.measure_calls, 0);
        assert_eq!(c.scan.quiesce_calls, 0);
        assert_eq!(c.state(), State::Faulted);
    }
}
