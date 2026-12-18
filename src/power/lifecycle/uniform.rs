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
    /// CPU time from link start through checked stop, excluding power cleanup.
    pub chain_us: u64,
}

/// Sparse PCNT observations for a failed 32-row probe. Times are CPU
/// observations relative to link start, not physical row boundaries.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Progress {
    pub samples: [Option<(u32, u16, u16)>; 3],
}

impl Progress {
    pub(crate) fn observe(&mut self, us: u64, read: impl FnOnce() -> (u16, u16)) {
        // Leave missed windows empty. Never label one late read as
        // multiple observations. Only sample at existing deadline polls.
        let index = match us {
            0..=299 => 0,
            300..=599 => 1,
            600..=999 => 2,
            _ => return,
        };
        if self.samples[index].is_none() {
            let (cl, le) = read();
            self.samples[index] = Some((us as u32, cl, le));
        }
    }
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
    Handover {
        before_chain: bool,
        expected: UniformCounts,
        actual: UniformCounts,
        cleanup: Cleanup<I, T>,
    },
    Counts {
        plan: UniformPlan,
        chain_us: u64,
        progress: Progress,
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
    fn quiesce_uniform(&mut self, probe: &Self::Probe) -> Result<(), Self::Error>;
    fn measure_uniform_chain(
        &mut self,
        plan: UniformPlan,
        probe: &mut Self::Probe,
    ) -> Result<(UniformCounts, u64, Progress), Self::Error>;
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
        let (counts, chain_us, progress) = match self.scan.measure_uniform_chain(plan, probe) {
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
                chain_us,
                progress,
                expected,
                actual: counts,
                cleanup: self.cleanup(delay, now_ms),
            });
        }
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
            chain_us,
        })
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
        fail_attach: bool,
        fail_stop: bool,
        checked_release: bool,
        initial: UniformCounts,
        released: Option<UniformCounts>,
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
                fail_attach: false,
                fail_stop: false,
                checked_release: false,
                initial: UniformCounts::ZERO,
                released: None,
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
        ) -> Result<(UniformCounts, u64, Progress), Self::Error> {
            self.measure_calls += 1;
            self.last_plan = Some(plan);
            if self.fail_measure {
                Err(ErrorKind::Other)
            } else {
                let mut progress = Progress::default();
                if plan == UniformPlan::Uniform32 {
                    progress.observe(475, || (336, 1));
                }
                Ok((
                    self.counts.unwrap_or_else(|| plan.expected_counts()),
                    794,
                    progress,
                ))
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
        assert!(c.scan.checked_release);
        assert_eq!(report.rows, 32);
        assert_eq!(report.chain_us, 794);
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
                progress: _,
                chain_us,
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
    fn progress_reads_once_per_window_without_backfilling_missed_samples() {
        let mut progress = Progress::default();
        progress.observe(299, || (123, 1));
        progress.observe(600, || (456, 2));
        progress.observe(999, || panic!("duplicate read"));
        progress.observe(1000, || panic!("late read"));
        assert_eq!(
            progress.samples,
            [Some((299, 123, 1)), None, Some((600, 456, 2))]
        );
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
            progress,
            expected,
            actual,
            chain_us,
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
        assert_eq!(progress.samples, [None, Some((475, 336, 1)), None]);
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
