// SPDX-License-Identifier: Apache-2.0

//! One-shot logic-only qualification of the explicit finite uniform chain.
//! Never requests bias, OE, GMODE or SPV; both bias and OE remain inactive.

use super::{Cleanup, Controller, OperationError, ScanControl, State, logic};
use crate::explicit_frame::uniform::{
    PadTally, UniformCounts, UniformExactCounts, UniformPlan, UniformSessionKind,
};
use embedded_hal::{delay::DelayNs, i2c::I2c};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct ChainMeasure {
    pub counts: UniformCounts,
    pub exact: Option<UniformExactCounts>,
    pub prepare_us: u64,
    pub complete_us: u64,
    pub chain_us: u64,
    pub exact_max_gap_us: u32,
    pub exact_updates: u32,
    pub pads: PadTally,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ExactStatus {
    Matched,
    Mismatch,
    Missing,
}

fn exact_status(measured: Option<UniformExactCounts>, expected: UniformExactCounts) -> ExactStatus {
    match measured {
        Some(exact) if exact == expected => ExactStatus::Matched,
        Some(_) => ExactStatus::Mismatch,
        None => ExactStatus::Missing,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UniformLogicReport {
    pub rows: usize,
    pub counts: UniformCounts,
    pub exact: UniformExactCounts,
    /// CPU time from link start through checked stop, excluding power cleanup.
    pub chain_us: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UniformSessionReport {
    pub frames: usize,
    pub exact: UniformExactCounts,
    pub chains_us: u64,
    pub chain_us_min: u64,
    pub chain_us_max: u64,
    pub prepare_us: u64,
    /// CPU elapsed from first completion observation to checked stop, summed.
    pub stop_us: u64,
    /// Millisecond-resolution setup/power/route bucket converted to µs.
    pub setup_us: u64,
    /// Millisecond-resolution control-verification bucket converted to µs.
    pub verify_us: u64,
    /// Millisecond-resolution cleanup/shutdown bucket converted to µs.
    pub shutdown_us: u64,
    pub max_gap_us: u32,
    pub exact_updates: u32,
    pub pads: PadTally,
}

#[derive(Debug)]
pub(crate) enum Error<I, T> {
    Start(OperationError<I, T>),
    Logic {
        primary: logic::Error<I>,
        cleanup: Cleanup<I, T>,
    },
    SessionLogic {
        frame: usize,
        pattern: u8,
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
    Handover {
        before_chain: bool,
        expected: UniformCounts,
        actual: UniformCounts,
        cleanup: Cleanup<I, T>,
    },
    SessionBetween {
        frame: usize,
        expected: UniformCounts,
        actual: UniformCounts,
        cleanup: Cleanup<I, T>,
    },
    Counts {
        plan: UniformPlan,
        chain_us: u64,
        exact: ExactStatus,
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
    fn uniform_counts(&self, probe: &Self::Probe) -> UniformCounts;
    fn clear_uniform_counts(&mut self, probe: &mut Self::Probe);
    fn quiesce_uniform(&mut self, probe: &Self::Probe) -> Result<(), Self::Error>;
    fn begin_uniform_session(&mut self) -> Result<(), Self::Error>;
    fn measure_uniform_chain(
        &mut self,
        plan: UniformPlan,
        probe: &mut Self::Probe,
    ) -> Result<ChainMeasure, Self::Error>;
    fn measure_uniform_session_chain(
        &mut self,
        plan: UniformPlan,
        probe: &mut Self::Probe,
    ) -> Result<ChainMeasure, Self::Error>;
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
        now_ms: impl FnMut() -> u64,
    ) -> Result<UniformLogicReport, Error<I::Error, T::Error>> {
        self.run_uniform_plan(
            UniformPlan::from_rows(rows).ok_or(rows),
            probe,
            delay,
            now_ms,
        )
    }

    pub(crate) fn run_uniform_plan<D: DelayNs>(
        &mut self,
        plan: Result<UniformPlan, usize>,
        probe: &mut T::Probe,
        delay: &mut D,
        mut now_ms: impl FnMut() -> u64,
    ) -> Result<UniformLogicReport, Error<I::Error, T::Error>> {
        if self.state != State::Idle {
            return Err(Error::Start(OperationError::InvalidState(self.state)));
        }
        self.state = State::Faulted;
        let plan = plan.map_err(Error::InvalidRows)?;
        let rows = plan.rows();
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
        if let Err(primary) = self.scan.attach_uniform_probe(probe) {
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
        let initial = self.scan.uniform_counts(probe);
        if initial != UniformCounts::ZERO {
            return Err(Error::Handover {
                before_chain: true,
                expected: UniformCounts::ZERO,
                actual: initial,
                cleanup: self.cleanup(delay, now_ms),
            });
        }
        let measured = match self.scan.measure_uniform_chain(plan, probe) {
            Ok(measured) => measured,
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
        let expected_exact = plan.expected_exact_counts();
        let exact = exact_status(measured.exact, expected_exact);
        if measured.counts != expected || exact != ExactStatus::Matched {
            return Err(Error::Counts {
                plan,
                chain_us: measured.chain_us,
                exact,
                expected,
                actual: measured.counts,
                cleanup: self.cleanup(delay, now_ms),
            });
        }
        let counts = measured.counts;
        let chain_us = measured.chain_us;
        let exact_counts = measured.exact.unwrap_or(expected_exact);
        // Only a completed and checked chain may use the driven-low
        // handover. All earlier failures use immediate containment.
        let cleanup = self.cleanup_with(delay, now_ms, |scan| scan.quiesce_uniform(probe));
        // PCNT was paused while GPIO0 was still driven. Reject any edge
        // during the selector change or the driven settle interval.
        let final_counts = self.scan.uniform_counts(probe);
        if final_counts != counts {
            return Err(Error::Handover {
                before_chain: false,
                expected: counts,
                actual: final_counts,
                cleanup,
            });
        }
        if !cleanup.verified() {
            return Err(Error::Shutdown(cleanup));
        }
        Ok(UniformLogicReport {
            rows,
            counts,
            exact: exact_counts,
            chain_us,
        })
    }

    /// Bounded sequence of independently checked 720-row uniform chains
    /// in one armed logic-only session. Every outcome leaves Faulted.
    pub(crate) fn uniform_session<D: DelayNs>(
        &mut self,
        chains: usize,
        probe: &mut T::Probe,
        delay: &mut D,
        now_ms: impl FnMut() -> u64,
    ) -> Result<UniformSessionReport, Error<I::Error, T::Error>> {
        self.run_uniform_session(
            UniformSessionKind::from_chains(chains).ok_or(chains),
            probe,
            delay,
            now_ms,
        )
    }

    pub(crate) fn run_uniform_session<D: DelayNs>(
        &mut self,
        kind: Result<UniformSessionKind, usize>,
        probe: &mut T::Probe,
        delay: &mut D,
        mut now_ms: impl FnMut() -> u64,
    ) -> Result<UniformSessionReport, Error<I::Error, T::Error>> {
        if self.state != State::Idle {
            return Err(Error::Start(OperationError::InvalidState(self.state)));
        }
        self.state = State::Faulted;
        let kind = kind.map_err(Error::InvalidRows)?;
        let setup_start = now_ms();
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
        if let Err(primary) = self.scan.attach_uniform_probe(probe) {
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
        let initial = self.scan.uniform_counts(probe);
        if initial != UniformCounts::ZERO {
            return Err(Error::Handover {
                before_chain: true,
                expected: UniformCounts::ZERO,
                actual: initial,
                cleanup: self.cleanup(delay, now_ms),
            });
        }
        if let Err(primary) = self.scan.begin_uniform_session() {
            return Err(Error::Transport {
                primary,
                cleanup: self.cleanup(delay, now_ms),
            });
        }
        let setup_us = now_ms().saturating_sub(setup_start).saturating_mul(1000);

        let mut exact_total = UniformExactCounts::ZERO;
        let mut chain_us_total = 0u64;
        let mut chain_us_min = u64::MAX;
        let mut chain_us_max = 0u64;
        let mut prepare_us_total = 0u64;
        let mut stop_us_total = 0u64;
        let mut verify_us_total = 0u64;
        let mut max_gap_us = 0u32;
        let mut exact_updates = 0u32;
        let mut pads = PadTally::default();
        let mut last_counts = UniformCounts::ZERO;
        for frame in 0..kind.chains() {
            // Valid by `kind.chains()`; pattern returns Some in this range.
            let pattern = kind.pattern(frame).expect("bounded session pattern index");
            let plan = UniformPlan::Session { frame, pattern };
            if frame != 0 {
                let current = self.scan.uniform_counts(probe);
                if current != last_counts {
                    return Err(Error::SessionBetween {
                        frame,
                        expected: last_counts,
                        actual: current,
                        cleanup: self.cleanup(delay, now_ms),
                    });
                }
                self.scan.clear_uniform_counts(probe);
            }
            let measured = match self.scan.measure_uniform_session_chain(plan, probe) {
                Ok(measured) => measured,
                Err(primary) => {
                    return Err(Error::Row {
                        plan,
                        primary,
                        cleanup: self.cleanup(delay, now_ms),
                    });
                }
            };
            let verify_start = now_ms();
            if let Err(primary) = logic::verify_refresh_logic(&mut self.bus) {
                return Err(Error::SessionLogic {
                    frame,
                    pattern,
                    primary,
                    cleanup: self.cleanup(delay, now_ms),
                });
            }
            verify_us_total = verify_us_total
                .saturating_add(now_ms().saturating_sub(verify_start).saturating_mul(1000));
            let expected = plan.expected_counts();
            let expected_exact = plan.expected_exact_counts();
            let exact = exact_status(measured.exact, expected_exact);
            if measured.counts != expected || exact != ExactStatus::Matched {
                return Err(Error::Counts {
                    plan,
                    chain_us: measured.chain_us,
                    exact,
                    expected,
                    actual: measured.counts,
                    cleanup: self.cleanup(delay, now_ms),
                });
            }
            let exact_counts = measured.exact.unwrap_or(expected_exact);
            exact_total = exact_total.add(exact_counts);
            chain_us_total = chain_us_total.saturating_add(measured.chain_us);
            chain_us_min = chain_us_min.min(measured.chain_us);
            chain_us_max = chain_us_max.max(measured.chain_us);
            prepare_us_total = prepare_us_total.saturating_add(measured.prepare_us);
            stop_us_total = stop_us_total
                .saturating_add(measured.chain_us.saturating_sub(measured.complete_us));
            max_gap_us = max_gap_us.max(measured.exact_max_gap_us);
            exact_updates = exact_updates.saturating_add(measured.exact_updates);
            pads.merge(measured.pads);
            last_counts = measured.counts;
        }
        let shutdown_start = now_ms();
        let cleanup = self.cleanup_with(delay, &mut now_ms, |scan| scan.quiesce_uniform(probe));
        let shutdown_us = now_ms().saturating_sub(shutdown_start).saturating_mul(1000);
        let final_counts = self.scan.uniform_counts(probe);
        if final_counts != last_counts {
            return Err(Error::Handover {
                before_chain: false,
                expected: last_counts,
                actual: final_counts,
                cleanup,
            });
        }
        if !cleanup.verified() {
            return Err(Error::Shutdown(cleanup));
        }
        Ok(UniformSessionReport {
            frames: kind.chains(),
            exact: exact_total,
            chains_us: chain_us_total,
            chain_us_min,
            chain_us_max,
            prepare_us: prepare_us_total,
            stop_us: stop_us_total,
            setup_us,
            verify_us: verify_us_total,
            shutdown_us,
            max_gap_us,
            exact_updates,
            pads,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::power::lifecycle::tests::{Bus, Delay, Event};
    use core::cell::Cell;
    use embedded_hal::i2c::{ErrorKind, ErrorType, Operation};

    struct MockScan<'a> {
        event: &'a Cell<Option<Event>>,
        configure_calls: usize,
        route_calls: usize,
        attach_calls: usize,
        measure_calls: usize,
        quiesce_calls: usize,
        fail_configure: bool,
        fail_attach: bool,
        fail_stop: bool,
        checked_release: bool,
        initial: UniformCounts,
        released: Option<UniformCounts>,
        fail_route: bool,
        fail_measure: bool,
        counts: Option<UniformCounts>,
        exact: Option<Option<UniformExactCounts>>,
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
                fail_attach: false,
                fail_stop: false,
                checked_release: false,
                initial: UniformCounts::ZERO,
                released: None,
                fail_route: false,
                fail_measure: false,
                counts: None,
                exact: None,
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
            if self.fail_stop {
                return Err(ErrorKind::Other);
            }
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
            assert_eq!(self.attach_calls, 1);
            self.route_calls += 1;
            self.event.set(Some(Event::Idle));
            if self.fail_route {
                Err(ErrorKind::Other)
            } else {
                Ok(())
            }
        }

        fn attach_uniform_probe(&mut self, _: &mut ()) -> Result<(), Self::Error> {
            assert_eq!(self.configure_calls, 1);
            assert_eq!(self.route_calls, 0);
            self.attach_calls += 1;
            if self.fail_attach {
                return Err(ErrorKind::Other);
            }
            Ok(())
        }

        fn uniform_counts(&self, _: &()) -> UniformCounts {
            assert_eq!(self.route_calls, 1);
            if self.quiesce_calls == 0 {
                assert_eq!(self.measure_calls, 0);
                self.initial
            } else {
                self.released
                    .unwrap_or_else(|| self.last_plan.unwrap().expected_counts())
            }
        }

        fn clear_uniform_counts(&mut self, _: &mut ()) {}

        fn begin_uniform_session(&mut self) -> Result<(), Self::Error> {
            Err(ErrorKind::Other)
        }

        fn quiesce_uniform(&mut self, _: &()) -> Result<(), Self::Error> {
            assert_eq!(self.measure_calls, 1);
            assert!(!self.fail_measure);
            self.checked_release = true;
            self.quiesce()
        }

        fn measure_uniform_chain(
            &mut self,
            plan: UniformPlan,
            _: &mut (),
        ) -> Result<ChainMeasure, Self::Error> {
            self.measure_calls += 1;
            self.last_plan = Some(plan);
            if self.fail_measure {
                Err(ErrorKind::Other)
            } else {
                let exact = match self.exact {
                    Some(exact) => exact,
                    None => Some(plan.expected_exact_counts()),
                };
                Ok(ChainMeasure {
                    counts: self.counts.unwrap_or_else(|| plan.expected_counts()),
                    exact,
                    prepare_us: 100,
                    complete_us: 500,
                    chain_us: 794,
                    exact_max_gap_us: 80,
                    exact_updates: 4,
                    pads: PadTally::default(),
                })
            }
        }

        fn measure_uniform_session_chain(
            &mut self,
            _: UniformPlan,
            _: &mut (),
        ) -> Result<ChainMeasure, Self::Error> {
            Err(ErrorKind::Other)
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
        assert!(c.scan.checked_release);
        assert_eq!(report.rows, 32);
        assert_eq!(report.chain_us, 794);
        assert_eq!(report.counts, expected);
        assert_eq!(report.exact, UniformPlan::Uniform32.expected_exact_counts());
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
    fn uniform_pair_rejects_asymmetric_counts_and_stays_faulted() {
        let event = Cell::new(None);
        let time = Cell::new(0);
        let mut c = controller(&event);
        let mut delay = Delay(&time);
        c.initialize(&mut delay, || time.get()).unwrap();
        c.scan.counts = Some(UniformPlan::TwoAsymmetric.expected_counts());
        let Err(Error::Counts {
            plan: UniformPlan::TwoUniform,
            cleanup,
            ..
        }) = c.run_uniform_plan(Ok(UniformPlan::TwoUniform), &mut (), &mut delay, || {
            time.get()
        })
        else {
            panic!("wrong pattern must fail")
        };
        assert!(cleanup.verified());
        assert_eq!(c.state(), State::Faulted);
        assert!(!c.scan.checked_release);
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
                chain_us,
                exact: ExactStatus::Matched,
                expected: actual_expected,
                actual,
                cleanup,
            }) => {
                assert_eq!(actual_plan, plan);
                assert_eq!(chain_us, 794);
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
    fn one_row_in_uniform32_fails_before_diagnostic_release() {
        let event = Cell::new(None);
        let time = Cell::new(0);
        let mut c = controller(&event);
        let mut delay = Delay(&time);
        c.initialize(&mut delay, || time.get()).unwrap();
        let observed = UniformCounts {
            cl: 336,
            sph_low: 320,
            le: 1,
            d0_high: 0,
            d1_high: 320,
        };
        c.scan.counts = Some(observed);
        let Err(Error::Counts {
            plan: UniformPlan::Uniform32,
            expected,
            actual,
            chain_us,
            exact: ExactStatus::Matched,
            cleanup,
        }) = c.uniform_logic(32, &mut (), &mut delay, || time.get())
        else {
            panic!("expected failed 32-row counts")
        };
        assert_eq!(
            expected,
            UniformCounts {
                cl: 10752,
                sph_low: 10240,
                le: 32,
                d0_high: 0,
                d1_high: 10240
            }
        );
        assert_eq!(actual, observed);
        assert_eq!(chain_us, 794);
        assert!(!c.scan.checked_release);
        assert!(cleanup.verified());
        assert_eq!(c.scan.quiesce_calls, 1);
        assert_eq!(c.state(), State::Faulted);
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
    fn release_failure_retains_shutdown_report_even_with_correct_counts() {
        let event = Cell::new(None);
        let time = Cell::new(0);
        let mut c = controller(&event);
        let mut delay = Delay(&time);
        c.initialize(&mut delay, || time.get()).unwrap();
        c.scan.fail_stop = true;
        let Err(Error::Shutdown(cleanup)) = c.uniform_logic(1, &mut (), &mut delay, || time.get())
        else {
            panic!("expected shutdown failure")
        };
        assert!(c.scan.checked_release);
        assert_eq!(cleanup.transport, Err(ErrorKind::Other));
        assert!(cleanup.power.unwrap().digital_shutdown_verified());
        assert_eq!(c.state(), State::Faulted);
        assert_eq!(c.scan.quiesce_calls, 1);
    }

    #[test]
    fn probe_failure_prevents_routing() {
        let event = Cell::new(None);
        let time = Cell::new(0);
        let mut c = controller(&event);
        let mut delay = Delay(&time);
        c.initialize(&mut delay, || time.get()).unwrap();
        c.scan.fail_attach = true;
        let result = c.uniform_logic(1, &mut (), &mut delay, || time.get());
        assert!(matches!(result, Err(Error::Transport { cleanup, .. }) if cleanup.verified()));
        assert_eq!(
            (
                c.scan.route_calls,
                c.scan.measure_calls,
                c.scan.quiesce_calls
            ),
            (0, 0, 1)
        );
        assert_eq!(c.state(), State::Faulted);
    }

    #[test]
    fn unexpected_handover_clock_stops_progress_and_preserves_cleanup() {
        for (before, fail_stop) in [(true, false), (false, false), (false, true)] {
            let event = Cell::new(None);
            let time = Cell::new(0);
            let mut c = controller(&event);
            let mut delay = Delay(&time);
            c.initialize(&mut delay, || time.get()).unwrap();
            c.scan.fail_stop = fail_stop;
            if before {
                c.scan.initial.cl = 1;
            } else {
                c.scan.released = Some(UniformCounts {
                    cl: 337,
                    sph_low: 320,
                    le: 1,
                    d0_high: 320,
                    d1_high: 0,
                });
            }
            let Err(Error::Handover {
                before_chain,
                expected,
                actual,
                cleanup,
            }) = c.uniform_logic(1, &mut (), &mut delay, || time.get())
            else {
                panic!("expected handover failure")
            };
            assert_eq!(c.scan.checked_release, !before);
            assert_eq!(before_chain, before);
            assert_eq!(expected.cl, if before { 0 } else { 336 });
            assert_eq!(actual.cl, expected.cl + 1);
            assert_eq!(cleanup.transport.is_err(), fail_stop);
            assert_eq!(cleanup.verified(), !fail_stop);
            assert_eq!(c.scan.measure_calls, usize::from(!before));
            assert_eq!(c.scan.quiesce_calls, 1);
            assert_eq!((c.bus.out, c.bus.gate), (0xc0, 0xfe));
            assert_eq!(c.state(), State::Faulted);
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
            c.uniform_logic(5, &mut (), &mut delay, || time.get()),
            Err(Error::InvalidRows(5))
        ));
        assert_eq!(c.scan.configure_calls, 0);
        assert_eq!(c.scan.route_calls, 0);
        assert_eq!(c.scan.measure_calls, 0);
        assert_eq!(c.scan.quiesce_calls, 0);
        assert_eq!(c.state(), State::Faulted);
    }

    #[test]
    fn one_shot_exact_unknown_or_mismatch_fails_closed() {
        for (exact, status) in [
            (None, ExactStatus::Missing),
            (
                Some(UniformExactCounts {
                    cl: 1,
                    ..UniformPlan::TwoAsymmetric.expected_exact_counts()
                }),
                ExactStatus::Mismatch,
            ),
        ] {
            let event = Cell::new(None);
            let time = Cell::new(0);
            let mut c = controller(&event);
            let mut delay = Delay(&time);
            c.initialize(&mut delay, || time.get()).unwrap();
            let plan = UniformPlan::TwoAsymmetric;
            c.scan.counts = Some(plan.expected_counts());
            c.scan.exact = Some(exact);
            match c.uniform_logic(2, &mut (), &mut delay, || time.get()) {
                Err(Error::Counts {
                    plan: actual_plan,
                    exact: actual_status,
                    expected,
                    actual,
                    cleanup,
                    ..
                }) => {
                    assert_eq!(actual_plan, plan);
                    assert_eq!(actual_status, status);
                    assert_eq!(expected, actual);
                    assert_eq!(actual, plan.expected_counts());
                    assert!(cleanup.verified());
                }
                _ => panic!("expected exact-count failure"),
            }
            assert!(!c.scan.checked_release);
            assert_eq!(c.scan.quiesce_calls, 1);
            assert_eq!(c.state(), State::Faulted);
            assert_eq!((c.bus.out, c.bus.gate), (0xc0, 0xfe));
        }
    }

    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    struct SessionProbe {
        current: UniformCounts,
        last: UniformCounts,
    }

    struct MockSession<'a> {
        event: &'a Cell<Option<Event>>,
        trigger_fail: Option<&'a Cell<bool>>,
        configure_calls: usize,
        route_calls: usize,
        attach_calls: usize,
        begin_calls: usize,
        clear_calls: usize,
        session_calls: usize,
        quiesce_calls: usize,
        fail_begin: bool,
        fail_at: Option<usize>,
        mismatch_at: Option<usize>,
        missing_exact_at: Option<usize>,
        extra_between_at: Option<usize>,
        fail_stop: bool,
        checked_release: bool,
        released: Option<UniformCounts>,
        patterns: [u8; 49],
    }

    impl<'a> MockSession<'a> {
        fn new(event: &'a Cell<Option<Event>>) -> Self {
            Self {
                event,
                trigger_fail: None,
                configure_calls: 0,
                route_calls: 0,
                attach_calls: 0,
                begin_calls: 0,
                clear_calls: 0,
                session_calls: 0,
                quiesce_calls: 0,
                fail_begin: false,
                fail_at: None,
                mismatch_at: None,
                missing_exact_at: None,
                extra_between_at: None,
                fail_stop: false,
                checked_release: false,
                released: None,
                patterns: [0; 49],
            }
        }
    }

    impl ScanControl for MockSession<'_> {
        type Error = ErrorKind;

        fn establish_idle(&mut self) -> Result<(), Self::Error> {
            Err(ErrorKind::Other)
        }

        fn quiesce(&mut self) -> Result<(), Self::Error> {
            self.quiesce_calls += 1;
            self.event.set(Some(Event::Stop));
            if self.fail_stop {
                Err(ErrorKind::Other)
            } else {
                Ok(())
            }
        }
    }

    impl UniformLogicScan for MockSession<'_> {
        type Probe = SessionProbe;

        fn configure_explicit(&mut self) -> Result<(), Self::Error> {
            self.configure_calls += 1;
            Ok(())
        }

        fn route_explicit_idle(&mut self) -> Result<(), Self::Error> {
            assert_eq!(self.attach_calls, 1);
            self.route_calls += 1;
            self.event.set(Some(Event::Idle));
            Ok(())
        }

        fn attach_uniform_probe(&mut self, probe: &mut SessionProbe) -> Result<(), Self::Error> {
            assert_eq!(self.configure_calls, 1);
            assert_eq!(self.route_calls, 0);
            *probe = SessionProbe::default();
            self.attach_calls += 1;
            Ok(())
        }

        fn uniform_counts(&self, probe: &SessionProbe) -> UniformCounts {
            assert_eq!(self.route_calls, 1);
            if self.quiesce_calls != 0 {
                return self.released.unwrap_or(probe.last);
            }
            if self.extra_between_at == Some(self.session_calls) {
                return UniformCounts {
                    cl: probe.current.cl.wrapping_add(1),
                    ..probe.current
                };
            }
            probe.current
        }

        fn clear_uniform_counts(&mut self, probe: &mut SessionProbe) {
            assert_eq!(self.route_calls, 1);
            probe.current = UniformCounts::ZERO;
            self.clear_calls += 1;
        }

        fn begin_uniform_session(&mut self) -> Result<(), Self::Error> {
            assert_eq!(self.route_calls, 1);
            self.begin_calls += 1;
            if self.fail_begin {
                Err(ErrorKind::Other)
            } else {
                Ok(())
            }
        }

        fn quiesce_uniform(&mut self, _: &SessionProbe) -> Result<(), Self::Error> {
            self.checked_release = true;
            self.quiesce()
        }

        fn measure_uniform_chain(
            &mut self,
            _: UniformPlan,
            _: &mut SessionProbe,
        ) -> Result<ChainMeasure, Self::Error> {
            Err(ErrorKind::Other)
        }

        fn measure_uniform_session_chain(
            &mut self,
            plan: UniformPlan,
            probe: &mut SessionProbe,
        ) -> Result<ChainMeasure, Self::Error> {
            self.session_calls += 1;
            let UniformPlan::Session { frame, pattern } = plan else {
                panic!("expected session plan");
            };
            assert_eq!(probe.current, UniformCounts::ZERO);
            self.patterns[frame] = pattern;
            if frame == 0
                && let Some(trigger) = self.trigger_fail
            {
                trigger.set(true);
            }
            if self.fail_at == Some(frame) {
                return Err(ErrorKind::Other);
            }
            let mut counts = plan.expected_counts();
            if self.mismatch_at == Some(frame) {
                counts.le = counts.le.wrapping_add(1);
            }
            let exact = if self.missing_exact_at == Some(frame) {
                None
            } else {
                Some(plan.expected_exact_counts())
            };
            probe.current = counts;
            probe.last = counts;
            Ok(ChainMeasure {
                counts,
                exact,
                prepare_us: 100,
                complete_us: 500,
                chain_us: 600,
                exact_max_gap_us: 80,
                exact_updates: 3,
                pads: PadTally {
                    saw_high: 0x17,
                    saw_low: 0x1f,
                    last: 2,
                    transitions: 4,
                    samples: 10,
                },
            })
        }
    }

    fn session_controller<'a>(
        event: &'a Cell<Option<Event>>,
    ) -> Controller<Bus<'a>, MockSession<'a>> {
        let mut bus = Bus::new(event);
        bus.forbid_bias = true;
        bus.forbid_oe = true;
        Controller::new(bus, MockSession::new(event))
    }

    #[test]
    fn uniform_session_two_chains_checks_each_frame_and_reports_totals() {
        let event = Cell::new(None);
        let time = Cell::new(0);
        let mut c = session_controller(&event);
        let mut delay = Delay(&time);
        c.initialize(&mut delay, || time.get()).unwrap();
        let mut probe = SessionProbe::default();
        let report = c
            .uniform_session(2, &mut probe, &mut delay, || time.get())
            .unwrap();
        assert_eq!(report.frames, 2);
        assert_eq!(
            report.exact,
            UniformExactCounts {
                cl: 483_840,
                sph_low: 460_800,
                le: 1_440,
                d0_high: 230_400,
                d1_high: 230_400,
            }
        );
        assert_eq!(report.chains_us, 1200);
        assert_eq!(report.chain_us_min, 600);
        assert_eq!(report.chain_us_max, 600);
        assert_eq!(report.prepare_us, 200);
        assert_eq!(report.stop_us, 200);
        assert_eq!(report.max_gap_us, 80);
        assert_eq!(report.exact_updates, 6);
        assert_eq!(report.pads.saw_high, 0x17);
        assert_eq!(report.pads.saw_low, 0x1f);
        assert_eq!(report.pads.transitions, 8);
        assert_eq!(report.pads.samples, 20);
        assert_eq!(&c.scan.patterns[..2], &[0xaa, 0x55]);
        assert_eq!(c.scan.begin_calls, 1);
        assert_eq!(c.scan.clear_calls, 1);
        assert_eq!(c.scan.session_calls, 2);
        assert!(c.scan.checked_release);
        assert_eq!(c.scan.quiesce_calls, 1);
        assert_eq!(c.state(), State::Faulted);
        assert_eq!((c.bus.out, c.bus.gate), (0xc0, 0xfe));
        assert!(matches!(
            c.uniform_session(2, &mut probe, &mut delay, || time.get()),
            Err(Error::Start(OperationError::InvalidState(State::Faulted)))
        ));
        assert_eq!(c.scan.session_calls, 2);
        assert_eq!(c.scan.begin_calls, 1);
        assert_eq!(c.scan.quiesce_calls, 1);
    }

    #[test]
    fn uniform_session_cleaning_parking_chain_sequence_matches_plan() {
        let event = Cell::new(None);
        let time = Cell::new(0);
        let mut c = session_controller(&event);
        let mut delay = Delay(&time);
        c.initialize(&mut delay, || time.get()).unwrap();
        let mut probe = SessionProbe::default();
        let report = c
            .uniform_session(49, &mut probe, &mut delay, || time.get())
            .unwrap();
        assert_eq!(report.frames, 49);
        assert_eq!(
            report.exact,
            UniformExactCounts {
                cl: 11_854_080,
                sph_low: 11_289_600,
                le: 35_280,
                d0_high: 5_299_200,
                d1_high: 5_529_600,
            }
        );
        assert_eq!(report.chains_us, 49 * 600);
        assert_eq!(c.scan.clear_calls, 48);
        assert_eq!(c.scan.session_calls, 49);
        for (index, &pattern) in c.scan.patterns[..49].iter().enumerate() {
            assert_eq!(
                Some(pattern),
                UniformSessionKind::CleaningParking.pattern(index)
            );
        }
        assert_eq!(c.scan.patterns[48], 0xff);
    }

    #[test]
    fn uniform_session_rejects_invalid_chains_without_touching_scan() {
        let event = Cell::new(None);
        let time = Cell::new(0);
        let mut c = session_controller(&event);
        let mut delay = Delay(&time);
        c.initialize(&mut delay, || time.get()).unwrap();
        let mut probe = SessionProbe::default();
        assert!(matches!(
            c.uniform_session(3, &mut probe, &mut delay, || time.get()),
            Err(Error::InvalidRows(3))
        ));
        assert_eq!(c.scan.configure_calls, 0);
        assert_eq!(c.scan.begin_calls, 0);
        assert_eq!(c.scan.session_calls, 0);
        assert_eq!(c.state(), State::Faulted);
    }

    #[test]
    fn uniform_session_stops_on_count_mismatch_and_retains_cleanup() {
        let event = Cell::new(None);
        let time = Cell::new(0);
        let mut c = session_controller(&event);
        let mut delay = Delay(&time);
        c.initialize(&mut delay, || time.get()).unwrap();
        c.scan.mismatch_at = Some(1);
        let mut probe = SessionProbe::default();
        let Err(Error::Counts {
            plan,
            exact,
            expected,
            actual,
            cleanup,
            ..
        }) = c.uniform_session(2, &mut probe, &mut delay, || time.get())
        else {
            panic!("expected session count mismatch");
        };
        assert_eq!(
            plan,
            UniformPlan::Session {
                frame: 1,
                pattern: 0x55
            }
        );
        assert_eq!(exact, ExactStatus::Matched);
        assert_eq!(expected, plan.expected_counts());
        assert_eq!(actual.le, expected.le.wrapping_add(1));
        assert!(cleanup.verified());
        assert_eq!(c.scan.session_calls, 2);
        assert_eq!(c.scan.clear_calls, 1);
        assert!(!c.scan.checked_release);
        assert_eq!(c.scan.quiesce_calls, 1);
        assert_eq!(c.state(), State::Faulted);
        assert_eq!((c.bus.out, c.bus.gate), (0xc0, 0xfe));
    }

    #[test]
    fn uniform_session_exact_missing_and_transport_failure_stop_immediately() {
        for missing in [true, false] {
            let event = Cell::new(None);
            let time = Cell::new(0);
            let mut c = session_controller(&event);
            let mut delay = Delay(&time);
            c.initialize(&mut delay, || time.get()).unwrap();
            if missing {
                c.scan.missing_exact_at = Some(0);
            } else {
                c.scan.fail_at = Some(1);
            }
            let mut probe = SessionProbe::default();
            let result = c.uniform_session(2, &mut probe, &mut delay, || time.get());
            match result {
                Err(Error::Counts {
                    plan,
                    exact: ExactStatus::Missing,
                    expected,
                    actual,
                    cleanup,
                    ..
                }) if missing => {
                    assert_eq!(
                        plan,
                        UniformPlan::Session {
                            frame: 0,
                            pattern: 0xaa
                        }
                    );
                    assert_eq!(expected, actual);
                    assert!(cleanup.verified());
                }
                Err(Error::Row {
                    plan,
                    primary,
                    cleanup,
                }) if !missing => {
                    assert_eq!(
                        plan,
                        UniformPlan::Session {
                            frame: 1,
                            pattern: 0x55
                        }
                    );
                    assert_eq!(primary, ErrorKind::Other);
                    assert!(cleanup.verified());
                }
                _ => panic!("expected session failure"),
            }
            assert_eq!(c.scan.session_calls, if missing { 1 } else { 2 });
            assert_eq!(c.scan.clear_calls, if missing { 0 } else { 1 });
            assert!(!c.scan.checked_release);
            assert_eq!(c.scan.quiesce_calls, 1);
            assert_eq!(c.state(), State::Faulted);
            assert_eq!((c.bus.out, c.bus.gate), (0xc0, 0xfe));
        }
    }

    #[test]
    fn uniform_session_between_frame_edge_fails_before_clearing() {
        let event = Cell::new(None);
        let time = Cell::new(0);
        let mut c = session_controller(&event);
        let mut delay = Delay(&time);
        c.initialize(&mut delay, || time.get()).unwrap();
        c.scan.extra_between_at = Some(1);
        let mut probe = SessionProbe::default();
        let Err(Error::SessionBetween {
            frame,
            expected,
            actual,
            cleanup,
        }) = c.uniform_session(2, &mut probe, &mut delay, || time.get())
        else {
            panic!("expected between-frame edge failure");
        };
        assert_eq!(frame, 1);
        assert_eq!(
            expected,
            UniformPlan::Session {
                frame: 0,
                pattern: 0xaa
            }
            .expected_counts()
        );
        assert_eq!(actual.cl, expected.cl.wrapping_add(1));
        assert!(cleanup.verified());
        assert_eq!(c.scan.session_calls, 1);
        assert_eq!(c.scan.clear_calls, 0);
        assert!(!c.scan.checked_release);
        assert_eq!(c.scan.quiesce_calls, 1);
        assert_eq!(c.state(), State::Faulted);
        assert_eq!((c.bus.out, c.bus.gate), (0xc0, 0xfe));
    }

    struct OnceFailingBus<'a> {
        inner: Bus<'a>,
        fail: &'a Cell<bool>,
    }

    impl ErrorType for OnceFailingBus<'_> {
        type Error = ErrorKind;
    }

    impl I2c for OnceFailingBus<'_> {
        fn transaction(
            &mut self,
            address: u8,
            operations: &mut [Operation<'_>],
        ) -> Result<(), Self::Error> {
            if self.fail.get()
                && operations.len() == 2
                && matches!(operations[1], Operation::Read(_))
            {
                self.fail.set(false);
                return Err(ErrorKind::Other);
            }
            self.inner.transaction(address, operations)
        }
    }

    #[test]
    fn uniform_session_control_verification_failure_retains_primary_and_cleanup() {
        let event = Cell::new(None);
        let time = Cell::new(0);
        let fail = Cell::new(false);
        let mut bus = Bus::new(&event);
        bus.forbid_bias = true;
        bus.forbid_oe = true;
        let mut scan = MockSession::new(&event);
        scan.trigger_fail = Some(&fail);
        let mut c = Controller::new(
            OnceFailingBus {
                inner: bus,
                fail: &fail,
            },
            scan,
        );
        let mut delay = Delay(&time);
        c.initialize(&mut delay, || time.get()).unwrap();
        let mut probe = SessionProbe::default();
        let Err(Error::SessionLogic {
            frame,
            pattern,
            primary,
            cleanup,
        }) = c.uniform_session(2, &mut probe, &mut delay, || time.get())
        else {
            panic!("expected control verification failure");
        };
        assert_eq!(frame, 0);
        assert_eq!(pattern, 0xaa);
        assert!(matches!(
            primary,
            logic::Error::Sample(crate::power::discharge::Error::Bus(ErrorKind::Other))
        ));
        assert!(cleanup.verified());
        assert_eq!(c.scan.session_calls, 1);
        assert_eq!(c.scan.clear_calls, 0);
        assert!(!c.scan.checked_release);
        assert_eq!(c.scan.quiesce_calls, 1);
        assert_eq!(c.state(), State::Faulted);
    }

    #[test]
    fn uniform_session_storage_claim_failure_is_contained() {
        let event = Cell::new(None);
        let time = Cell::new(0);
        let mut c = session_controller(&event);
        let mut delay = Delay(&time);
        c.initialize(&mut delay, || time.get()).unwrap();
        c.scan.fail_begin = true;
        let mut probe = SessionProbe::default();
        let result = c.uniform_session(2, &mut probe, &mut delay, || time.get());
        assert!(matches!(
            result,
            Err(Error::Transport { primary, cleanup })
                if primary == ErrorKind::Other && cleanup.verified()
        ));
        assert_eq!(c.scan.begin_calls, 1);
        assert_eq!(c.scan.session_calls, 0);
        assert_eq!(c.scan.quiesce_calls, 1);
        assert_eq!(c.state(), State::Faulted);
    }
}
