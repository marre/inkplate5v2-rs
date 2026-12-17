// SPDX-License-Identifier: Apache-2.0

//! Shared row-attempt sequencing. Only the target adapter owns DMA or pins.
//! Host tests inject failures into the same sequencing used by that adapter.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum TransferState {
    Unconfigured,
    #[cfg(all(feature = "native16-probe", target_arch = "xtensa"))]
    NativeStaged,
    #[cfg(all(feature = "native16-probe", target_arch = "xtensa"))]
    NativeActive,
    Ready,
    Staged,
    // Last finite row completed, its immutable DMA bytes remain available.
    Completed,
    Faulted,
}

impl TransferState {
    pub(crate) fn can_stage(self, dma_pending: bool) -> bool {
        !dma_pending && matches!(self, Self::Ready | Self::Staged | Self::Completed)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Failure<E, S> {
    pub(crate) primary: E,
    pub(crate) stop: Result<(), S>,
}

pub(crate) trait RowIo {
    type Error;
    type StopError;
    type Context;

    fn status(&self) -> (TransferState, bool, bool);
    fn set_state(&mut self, state: TransferState);
    fn invalid_error() -> Self::Error;
    fn stop_error(error: Self::StopError) -> Self::Error;
    fn begin_context(&mut self) -> Self::Context;
    fn verify(&mut self) -> Result<(), Self::StopError>;
    fn stop(&mut self) -> Result<(), Self::StopError>;
    // Must run only after successful pre-stop verification.
    // Includes reset, descriptor preparation, finite DMA, drain and stop.
    fn transfer_stopped(
        &mut self,
        guard_periods: u32,
        repeat: bool,
        context: &mut Self::Context,
    ) -> Result<(), Self::Error>;
    fn latch(&mut self, repeat: bool, context: Self::Context);
}

type AttemptResult<I> = Result<(), Failure<<I as RowIo>::Error, <I as RowIo>::StopError>>;

#[inline(always)]
pub(crate) fn run<I: RowIo>(io: &mut I, guard_periods: u32, repeat: bool) -> AttemptResult<I> {
    let (state, dma_pending, routed) = io.status();
    let required = if repeat {
        TransferState::Completed
    } else {
        TransferState::Staged
    };
    io.set_state(TransferState::Faulted);
    if state != required || dma_pending || !routed || guard_periods > 12 {
        return Err(Failure {
            primary: I::invalid_error(),
            stop: io.stop(),
        });
    }

    let mut context = io.begin_context();
    // Completed follows finite EOF, drain, explicit stop/clear and latch.
    // Staged follows a buffer-only operation from Ready, Completed or
    // Staged; routing from Ready already explicitly stopped the link.
    // Preserve the full stopped predicate before reset or buffer prepare.
    let preflight = if repeat || cfg!(feature = "lean-transport") {
        io.verify()
    } else {
        io.stop()
    };
    let result = preflight
        .map_err(I::stop_error)
        .and_then(|()| io.transfer_stopped(guard_periods, repeat, &mut context));
    match result {
        Ok(()) => {
            io.latch(repeat, context);
            io.set_state(TransferState::Completed);
            Ok(())
        }
        Err(primary) => Err(Failure {
            primary,
            stop: io.stop(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    enum Event {
        Fault,
        Verify,
        Stop,
        Transfer,
        Latch,
        Complete,
    }

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    enum Error {
        Invalid,
        Preflight,
        Transfer,
    }

    struct Mock {
        state: TransferState,
        pending: bool,
        routed: bool,
        fail_verify: bool,
        fail_transfer: bool,
        fail_stop: bool,
        trace: [Option<Event>; 12],
        len: usize,
    }

    impl Mock {
        fn new() -> Self {
            Self {
                state: TransferState::Ready,
                pending: false,
                routed: true,
                fail_verify: false,
                fail_transfer: false,
                fail_stop: false,
                trace: [None; 12],
                len: 0,
            }
        }

        fn record(&mut self, event: Event) {
            self.trace[self.len] = Some(event);
            self.len += 1;
        }

        fn expect(&self, events: &[Event]) {
            assert_eq!(self.len, events.len());
            for (actual, expected) in self.trace.iter().zip(events) {
                assert_eq!(*actual, Some(*expected));
            }
        }

        fn stage(&mut self) {
            assert!(self.state.can_stage(self.pending));
            self.state = TransferState::Staged;
        }
    }

    impl RowIo for Mock {
        type Error = Error;
        type StopError = u8;
        type Context = ();

        fn status(&self) -> (TransferState, bool, bool) {
            (self.state, self.pending, self.routed)
        }

        fn set_state(&mut self, state: TransferState) {
            self.state = state;
            self.record(match state {
                TransferState::Faulted => Event::Fault,
                TransferState::Completed => Event::Complete,
                _ => panic!("unexpected row state"),
            });
        }

        fn invalid_error() -> Self::Error {
            Error::Invalid
        }

        fn stop_error(_: Self::StopError) -> Self::Error {
            Error::Preflight
        }

        fn begin_context(&mut self) -> Self::Context {}

        fn verify(&mut self) -> Result<(), Self::StopError> {
            assert_eq!(self.state, TransferState::Faulted);
            self.record(Event::Verify);
            if self.fail_verify { Err(1) } else { Ok(()) }
        }

        fn stop(&mut self) -> Result<(), Self::StopError> {
            assert_eq!(self.state, TransferState::Faulted);
            self.record(Event::Stop);
            if self.fail_stop { Err(2) } else { Ok(()) }
        }

        fn transfer_stopped(
            &mut self,
            _: u32,
            _: bool,
            _: &mut Self::Context,
        ) -> Result<(), Self::Error> {
            assert_eq!(self.state, TransferState::Faulted);
            self.record(Event::Transfer);
            if self.fail_transfer {
                Err(Error::Transfer)
            } else {
                Ok(())
            }
        }

        fn latch(&mut self, _: bool, _: Self::Context) {
            assert_eq!(self.state, TransferState::Faulted);
            self.record(Event::Latch);
        }
    }

    #[test]
    fn first_and_subsequent_staged_rows_check_before_transfer() {
        let mut io = Mock::new();
        let preflight = if cfg!(feature = "lean-transport") {
            Event::Verify
        } else {
            Event::Stop
        };
        for _ in 0..2 {
            io.stage();
            io.len = 0;
            assert_eq!(run(&mut io, 2, false), Ok(()));
            io.expect(&[
                Event::Fault,
                preflight,
                Event::Transfer,
                Event::Latch,
                Event::Complete,
            ]);
            assert_eq!(io.state, TransferState::Completed);
        }
    }

    #[test]
    fn repeated_row_always_verifies_before_transfer() {
        let mut io = Mock::new();
        io.state = TransferState::Completed;
        assert_eq!(run(&mut io, 2, true), Ok(()));
        io.expect(&[
            Event::Fault,
            Event::Verify,
            Event::Transfer,
            Event::Latch,
            Event::Complete,
        ]);
    }

    #[test]
    fn preflight_failure_stops_without_transfer_or_latch() {
        for initial in [TransferState::Ready, TransferState::Completed] {
            for fail_cleanup in [false, true] {
                let mut io = Mock::new();
                io.state = initial;
                io.stage();
                io.fail_verify = true;
                io.fail_stop = fail_cleanup || !cfg!(feature = "lean-transport");
                let preflight = if cfg!(feature = "lean-transport") {
                    Event::Verify
                } else {
                    Event::Stop
                };
                let expected_stop = if io.fail_stop { Err(2) } else { Ok(()) };
                assert_eq!(
                    run(&mut io, 2, false),
                    Err(Failure {
                        primary: Error::Preflight,
                        stop: expected_stop,
                    })
                );
                io.expect(&[Event::Fault, preflight, Event::Stop]);
                assert_eq!(io.state, TransferState::Faulted);
                assert!(!io.state.can_stage(io.pending));
            }
        }
    }

    #[test]
    fn uncertain_or_faulted_owner_cannot_transfer() {
        for (state, pending, routed, guard) in [
            (TransferState::Faulted, false, true, 2),
            (TransferState::Staged, true, true, 2),
            (TransferState::Staged, false, false, 2),
            (TransferState::Staged, false, true, 13),
            (TransferState::Ready, false, true, 2),
        ] {
            let mut io = Mock::new();
            io.state = state;
            io.pending = pending;
            io.routed = routed;
            assert_eq!(
                run(&mut io, guard, false),
                Err(Failure {
                    primary: Error::Invalid,
                    stop: Ok(()),
                })
            );
            io.expect(&[Event::Fault, Event::Stop]);
            assert_eq!(io.state, TransferState::Faulted);
        }
    }

    #[test]
    fn transfer_failure_retains_cleanup_error_without_latch() {
        let mut io = Mock::new();
        io.state = TransferState::Completed;
        io.fail_transfer = true;
        io.fail_stop = true;
        assert_eq!(
            run(&mut io, 2, true),
            Err(Failure {
                primary: Error::Transfer,
                stop: Err(2),
            })
        );
        io.expect(&[Event::Fault, Event::Verify, Event::Transfer, Event::Stop]);
        assert_eq!(io.state, TransferState::Faulted);
    }
}
