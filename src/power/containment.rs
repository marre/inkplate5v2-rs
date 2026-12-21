// SPDX-License-Identifier: Apache-2.0

//! First stage of retained-power containment: request rail shutdown without
//! waking the PMIC or interrupting its discharge sequencer.

use super::{
    Control, DISPLAY0, LatchError, Observation, PGOOD, Snapshot, deassert_latch, inspect,
    resume::{Step, WaitPhase, WaitRequest},
};
use embedded_hal::{delay::DelayNs, i2c::I2c};

const SUPPRESSED: u8 = 0x37;

#[derive(Debug, Eq, PartialEq)]
pub(crate) enum StartError<E> {
    Inspect(E),
    UntrustedConfiguration,
}

#[derive(Debug)]
pub(crate) struct RequestReport<E> {
    pub(crate) panel: Result<(), LatchError<E>>,
    pub(crate) vcom: Result<(), LatchError<E>>,
    pub(crate) pwrup: Result<(), LatchError<E>>,
    pub(crate) after: Result<Snapshot, E>,
}

fn controlled(snapshot: &Snapshot) -> bool {
    snapshot.observation() != Observation::Unreliable
        && snapshot.port0.direction & (DISPLAY0 | PGOOD) == PGOOD
}

impl<E> RequestReport<E> {
    /// Confirms only the shutdown request signals, not rail discharge.
    pub(crate) fn request_confirmed(&self) -> bool {
        self.panel.is_ok()
            && self.vcom.is_ok()
            && self.pwrup.is_ok()
            && self
                .after
                .as_ref()
                .is_ok_and(|s| controlled(s) && (s.port0.input | s.port0.output) & SUPPRESSED == 0)
    }
}

/// Resumable retained-power shutdown request. Each wait point is returned
/// only after the preceding deassertion was attempted; callers must honor the
/// requested duration before polling again. The machine fails closed if
/// polled after completion.
pub(crate) struct RequestMachine<E> {
    stage: Option<RequestStage<E>>,
}

enum RequestStage<E> {
    Begin,
    PanelGap(Result<(), LatchError<E>>),
    VcomGap {
        panel: Result<(), LatchError<E>>,
        vcom: Result<(), LatchError<E>>,
    },
}

impl<E> RequestMachine<E> {
    pub(crate) fn new() -> Self {
        Self {
            stage: Some(RequestStage::Begin),
        }
    }

    pub(crate) fn poll<I: I2c<Error = E>>(
        &mut self,
        bus: &mut I,
    ) -> Step<Result<RequestReport<E>, StartError<E>>> {
        let Some(stage) = self.stage.take() else {
            return Step::Done(Err(StartError::UntrustedConfiguration));
        };
        match stage {
            RequestStage::Begin => {
                let before = match inspect(bus) {
                    Ok(snapshot) => snapshot,
                    Err(error) => return Step::Done(Err(StartError::Inspect(error))),
                };
                if !controlled(&before) {
                    return Step::Done(Err(StartError::UntrustedConfiguration));
                }
                let panel = deassert_latch(bus, Control::PanelSignals);
                self.stage = Some(RequestStage::PanelGap(panel));
                Step::Wait(WaitRequest {
                    phase: WaitPhase::ContainmentPanelGap,
                    milliseconds: 1,
                })
            }
            RequestStage::PanelGap(panel) => {
                let vcom = deassert_latch(bus, Control::Vcom);
                self.stage = Some(RequestStage::VcomGap { panel, vcom });
                Step::Wait(WaitRequest {
                    phase: WaitPhase::ContainmentVcomGap,
                    milliseconds: 1,
                })
            }
            RequestStage::VcomGap { panel, vcom } => {
                let pwrup = deassert_latch(bus, Control::Pwrup);
                let after = inspect(bus);
                Step::Done(Ok(RequestReport {
                    panel,
                    vcom,
                    pwrup,
                    after,
                }))
            }
        }
    }
}

/// Requires exclusive bus ownership and stopped/detached scan transport.
/// Refuse to change unknown pin directions or unreliable input settings.
/// Attempt every deassertion even if an earlier I2C transaction fails, and
/// retain all errors. Leave WAKEUP and the clock gate unchanged. Subsequent
/// PMIC polling, settling, sleep and final checks are mandatory; this
/// function cannot establish an idle or reusable board state.
pub(crate) fn request_shutdown<I: I2c, D: DelayNs>(
    bus: &mut I,
    delay: &mut D,
) -> Result<RequestReport<I::Error>, StartError<I::Error>> {
    let mut machine = RequestMachine::new();
    loop {
        match machine.poll(bus) {
            Step::Wait(wait) => delay.delay_ms(wait.milliseconds),
            Step::Done(result) => return result,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use embedded_hal::i2c::{ErrorKind, ErrorType, Operation};

    struct Mock {
        out: u8,
        direction: u8,
        writes: [u8; 3],
        count: usize,
        fail_first: bool,
    }

    impl Mock {
        fn active() -> Self {
            Self {
                out: 0xff,
                direction: 0x80,
                writes: [0; 3],
                count: 0,
                fail_first: false,
            }
        }
    }

    impl ErrorType for Mock {
        type Error = ErrorKind;
    }

    impl I2c for Mock {
        fn transaction(
            &mut self,
            address: u8,
            operations: &mut [Operation<'_>],
        ) -> Result<(), Self::Error> {
            assert_eq!(address, 0x20);
            match operations {
                [Operation::Write(pointer), Operation::Read(data)] => {
                    let registers = crate::power::test_read_registers(address, pointer, data.len());
                    for (value, register) in data.iter_mut().zip(registers) {
                        *value = match register {
                            0 => self.out,
                            1 | 3 => 1,
                            2 => self.out,
                            6 => self.direction,
                            4 | 5 | 7 | 0x44 | 0x45 => 0,
                            _ => panic!("unexpected register"),
                        };
                    }
                }
                [Operation::Write(data)] => {
                    assert_eq!(data.len(), 2);
                    assert_eq!(data[0], 2);
                    self.writes[self.count] = data[1];
                    self.count += 1;
                    if self.fail_first && self.count == 1 {
                        return Err(ErrorKind::Other);
                    }
                    self.out = data[1];
                }
                _ => panic!("unexpected transaction"),
            }
            Ok(())
        }
    }

    #[derive(Default)]
    struct Delay {
        calls: usize,
    }

    impl DelayNs for Delay {
        fn delay_ns(&mut self, ns: u32) {
            assert_eq!(ns, 1_000_000);
            self.calls += 1;
        }
    }

    #[test]
    fn requests_shutdown_in_order_without_sleep_or_clock_changes() {
        let mut bus = Mock::active();
        let mut delay = Delay::default();
        let report = request_shutdown(&mut bus, &mut delay).unwrap();
        assert_eq!(bus.writes, [0xf8, 0xd8, 0xc8]);
        assert_eq!(delay.calls, 2);
        // PGOOD stays high in this simulation. Only the request is confirmed.
        assert!(report.request_confirmed());
    }

    #[test]
    fn refuses_unknown_output_directions_without_writes() {
        let mut bus = Mock::active();
        bus.direction = 0xff;
        let mut delay = Delay::default();
        assert!(matches!(
            request_shutdown(&mut bus, &mut delay),
            Err(StartError::UntrustedConfiguration)
        ));
        assert_eq!(bus.count, 0);
        assert_eq!(delay.calls, 0);
    }

    #[test]
    fn later_deassertions_still_run_after_uncertain_write() {
        let mut bus = Mock::active();
        bus.fail_first = true;
        let mut delay = Delay::default();
        let report = request_shutdown(&mut bus, &mut delay).unwrap();
        assert_eq!(report.panel, Err(LatchError::Write(ErrorKind::Other)));
        assert!(report.vcom.is_ok());
        assert!(report.pwrup.is_ok());
        assert_eq!(bus.writes, [0xf8, 0xdf, 0xcf]);
        assert_eq!(delay.calls, 2);
        assert!(!report.request_confirmed());
    }
}
