// SPDX-License-Identifier: Apache-2.0

//! One-shot demo-only PGOOD IRQ shadow experiment. No latching, no
//! scan, no OE and no replacement of the existing full bias audits.

use super::{Cleanup, Controller, OperationError, ScanControl, State, bias, cold_start, inspect};
use crate::power::{EXPANDER_ADDRESS, PGOOD, read_register};
use core::{
    cell::RefCell,
    sync::atomic::{AtomicU32, Ordering},
};
use critical_section::Mutex;
use embedded_hal::{delay::DelayNs, i2c::I2c};
use esp_hal::{
    gpio::{Event, Input, InputConfig, Io},
    peripherals::{GPIO34, IO_MUX},
    time::Instant,
};

const MASK: u8 = 0x4a;
const SAMPLES: usize = 8;
const SAMPLE_BUDGET_US: u64 = 250_000;
static INT: Mutex<RefCell<Option<Input<'static>>>> = Mutex::new(RefCell::new(None));
static EDGES: AtomicU32 = AtomicU32::new(0);

#[esp_hal::handler]
fn interrupt() {
    critical_section::with(|cs| {
        if let Some(pin) = INT.borrow_ref_mut(cs).as_mut()
            && pin.is_interrupt_set()
        {
            EDGES.fetch_add(1, Ordering::Relaxed);
            pin.clear_interrupt();
        }
    });
}

#[derive(Clone, Copy, Debug, Default)]
pub struct PgoodObservation {
    pub falling_edges: u32,
    pub int_low: bool,
    pub pending: bool,
}

fn observe() -> PgoodObservation {
    critical_section::with(|cs| {
        let pin = INT.borrow_ref(cs);
        PgoodObservation {
            falling_edges: EDGES.load(Ordering::Relaxed),
            int_low: pin.as_ref().is_some_and(Input::is_low),
            pending: pin.as_ref().is_some_and(Input::is_interrupt_set),
        }
    })
}

struct Probe {
    _io: Io<'static>,
}

impl Probe {
    fn new(io: IO_MUX<'static>, pin: GPIO34<'static>) -> Self {
        let mut io = Io::new(io);
        io.set_interrupt_handler(interrupt);
        let mut pin = Input::new(pin, InputConfig::default());
        critical_section::with(|cs| {
            EDGES.store(0, Ordering::Relaxed);
            pin.clear_interrupt();
            pin.listen(Event::FallingEdge);
            INT.borrow_ref_mut(cs).replace(pin);
        });
        Self { _io: io }
    }

    fn stop(&mut self) {
        critical_section::with(|cs| {
            if let Some(pin) = INT.borrow_ref_mut(cs).as_mut() {
                pin.unlisten();
                pin.clear_interrupt();
            }
        });
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct PgoodReport {
    pub before_ramp: PgoodObservation,
    pub biased: PgoodObservation,
    pub before_shutdown: PgoodObservation,
    pub after_shutdown: PgoodObservation,
    pub full_us: [u64; SAMPLES],
    pub pmic_us: [u64; SAMPLES],
    pub expander_us: [u64; SAMPLES],
    pub ramp_us: u64,
    pub shutdown_us: u64,
}

#[derive(Debug)]
pub(crate) enum MaskError<E> {
    Bus(E),
    Mismatch { expected: u8, actual: u8 },
}

fn set_mask<I: I2c>(bus: &mut I, masked: bool) -> Result<(), MaskError<I::Error>> {
    let old = read_register(bus, MASK).map_err(MaskError::Bus)?;
    let expected = if masked { old | PGOOD } else { old & !PGOOD };
    if old != expected {
        bus.write(EXPANDER_ADDRESS, &[MASK, expected])
            .map_err(MaskError::Bus)?;
    }
    let actual = read_register(bus, MASK).map_err(MaskError::Bus)?;
    if actual != expected {
        return Err(MaskError::Mismatch { expected, actual });
    }
    Ok(())
}

#[derive(Debug)]
pub(crate) enum SampleError<E> {
    Bias(bias::Error<E>),
    Mask(MaskError<E>),
    Event(PgoodObservation),
    Deadline,
}

#[derive(Debug)]
pub(crate) enum Error<I, T> {
    InvalidState(State),
    Preflight(Result<bool, I>),
    Arm {
        primary: MaskError<I>,
        restore: Result<(), MaskError<I>>,
    },
    Ramp {
        primary: OperationError<I, T>,
        restore: Result<(), MaskError<I>>,
        observed: PgoodObservation,
    },
    Finish {
        primary: Result<(), SampleError<I>>,
        cleanup: Cleanup<I, T>,
        restore: Result<(), MaskError<I>>,
        report: PgoodReport,
    },
}

fn elapsed(start: Instant) -> u64 {
    start.elapsed().as_micros()
}

fn stable<I>(baseline: PgoodObservation, start: Instant) -> Result<(), SampleError<I>> {
    let now = observe();
    if now.falling_edges != baseline.falling_edges || now.int_low || now.pending {
        return Err(SampleError::Event(now));
    }
    if elapsed(start) >= SAMPLE_BUDGET_US {
        return Err(SampleError::Deadline);
    }
    Ok(())
}

impl<I: I2c, T: ScanControl> Controller<I, T> {
    fn sample_pgood(
        &mut self,
        report: &mut PgoodReport,
    ) -> Result<(), SampleError<I::Error>> {
        let start = Instant::now();
        let baseline = report.biased;
        for i in 0..SAMPLES {
            stable(baseline, start)?;
            let stamp = Instant::now();
            bias::verify_bias(&mut self.bus).map_err(SampleError::Bias)?;
            report.full_us[i] = elapsed(stamp);
            stable(baseline, start)?;

            let stamp = Instant::now();
            bias::probe_pmic(&mut self.bus).map_err(SampleError::Bias)?;
            report.pmic_us[i] = elapsed(stamp);
            stable(baseline, start)?;

            let stamp = Instant::now();
            bias::probe_expander(&mut self.bus).map_err(SampleError::Bias)?;
            report.expander_us[i] = elapsed(stamp);
            let mask = read_register(&mut self.bus, MASK)
                .map_err(|error| SampleError::Mask(MaskError::Bus(error)))?;
            if mask & PGOOD != 0 {
                return Err(SampleError::Mask(MaskError::Mismatch {
                    expected: mask & !PGOOD,
                    actual: mask,
                }));
            }
            // No lean-only authorization: close each sample with a full
            // existing live check, and reject any unexpected stable IRQ.
            bias::verify_bias(&mut self.bus).map_err(SampleError::Bias)?;
            stable(baseline, start)?;
        }
        Ok(())
    }

    pub(crate) fn pgood_check<D: DelayNs>(
        &mut self,
        io: IO_MUX<'static>,
        int: GPIO34<'static>,
        delay: &mut D,
        mut now_ms: impl FnMut() -> u64,
    ) -> Result<PgoodReport, Error<I::Error, T::Error>> {
        if self.state != State::Idle {
            return Err(Error::InvalidState(self.state));
        }
        // Only accept the existing unlatched standby configuration
        // and a masked PGOOD source. No unrelated mask bit changes.
        let preflight = inspect(&mut self.bus).and_then(|s| {
            read_register(&mut self.bus, MASK)
                .map(|mask| cold_start::prepared(&s) && mask & PGOOD != 0)
        });
        if !matches!(preflight, Ok(true)) {
            self.state = State::Faulted;
            return Err(Error::Preflight(preflight));
        }
        let mut probe = Probe::new(io, int);
        if let Err(primary) = set_mask(&mut self.bus, false) {
            self.state = State::Faulted;
            let restore = set_mask(&mut self.bus, true);
            probe.stop();
            return Err(Error::Arm { primary, restore });
        }
        let mut report = PgoodReport {
            before_ramp: observe(),
            ..Default::default()
        };
        // Same checked ramp as the existing bias-only command.
        // prepare_bias fault-latches and performs its existing cleanup
        // on uncertain activation; never request OE or a row.
        let start = Instant::now();
        if let Err(primary) = self.prepare_bias(delay, &mut now_ms) {
            let observed = observe();
            let restore = set_mask(&mut self.bus, true);
            probe.stop();
            return Err(Error::Ramp {
                primary,
                restore,
                observed,
            });
        }
        report.ramp_us = elapsed(start);
        report.biased = observe();
        let primary = self.sample_pgood(&mut report);
        report.before_shutdown = observe();
        let start = Instant::now();
        // Always run the existing ordered cleanup, even after an IRQ,
        // deadline or failed I2C read. Keep OE low and never rearm.
        let cleanup = self.cleanup(delay, now_ms);
        report.shutdown_us = elapsed(start);
        report.after_shutdown = observe();
        let restore = set_mask(&mut self.bus, true);
        probe.stop();
        if primary.is_err() || !cleanup.verified() || restore.is_err() {
            return Err(Error::Finish {
                primary,
                cleanup,
                restore,
                report,
            });
        }
        Ok(report)
    }
}
