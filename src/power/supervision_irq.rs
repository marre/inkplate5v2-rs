// SPDX-License-Identifier: Apache-2.0

//! Target-only GPIO34 expander-INT input and IRAM-resident sticky ISR.
//!
//! GPIO34 is input-only on classic ESP32 and relies on the board's external
//! INT pull-up (R48/JP6). The ISR only inspects/clears the owned GPIO34 status
//! bit and updates bounded atomics: no I2C, locks, allocation or unbounded
//! loops. One GPIO interrupt dispatcher is registered when the caller hands
//! over the optional `IO_MUX`/`GPIO34` tokens.

use super::supervision::{IrqLine, LineObservation};
use crate::resources::PgoodInterruptResources;
use core::sync::atomic::{AtomicU32, Ordering};
use esp_hal::{
    gpio::{Event, Input, InputConfig, Io},
    peripherals::GPIO,
};

const GPIO34_STATUS_MASK: u8 = 1 << (34 - 32);

static STICKY_EDGES: AtomicU32 = AtomicU32::new(0);
static FIRST_EDGE_CYCLES: AtomicU32 = AtomicU32::new(0);

/// Sticky bounded event record. At most one compare-exchange attempt is made
/// per interrupt; saturated or contended state remains non-zero and sticky.
#[esp_hal::ram]
fn record_edge() {
    let cycles = esp_hal::xtensa_lx::timer::get_cycle_count();
    let count = STICKY_EDGES.load(Ordering::Relaxed);
    if count != u32::MAX {
        let _ =
            STICKY_EDGES.compare_exchange(count, count + 1, Ordering::Relaxed, Ordering::Relaxed);
    }
    let _ =
        FIRST_EDGE_CYCLES.compare_exchange(0, cycles.max(1), Ordering::Relaxed, Ordering::Relaxed);
}

#[esp_hal::ram]
#[esp_hal::handler]
fn pgood_gpio_interrupt() {
    let regs = GPIO::regs();
    if regs.status1().read().bits() & u32::from(GPIO34_STATUS_MASK) == 0 {
        return;
    }
    record_edge();
    // SAFETY: the board exclusively owns GPIO34 through the handed-over
    // token. STATUS1_W1TC is write-one-to-clear and this write clears only
    // the owned GPIO34 status bit, preserving every other bank bit.
    unsafe {
        regs.status1_w1tc()
            .write(|w| w.status1_int_w1tc().bits(GPIO34_STATUS_MASK));
    }
}

pub(crate) struct TargetIrqLine<'d> {
    _io: Io<'d>,
    pin: Input<'d>,
}

impl<'d> TargetIrqLine<'d> {
    /// Consumes the explicitly supplied interrupt tokens and registers the
    /// single shared GPIO handler. The line is left disarmed.
    pub(crate) fn new(resources: PgoodInterruptResources<'d>) -> Self {
        let mut io = Io::new(resources.io_mux);
        io.set_interrupt_handler(pgood_gpio_interrupt);
        let pin = Input::new(resources.pin, InputConfig::default());
        Self { _io: io, pin }
    }
}

impl IrqLine for TargetIrqLine<'_> {
    fn arm(&mut self) {
        STICKY_EDGES.store(0, Ordering::Release);
        FIRST_EDGE_CYCLES.store(0, Ordering::Release);
        self.pin.clear_interrupt();
        self.pin.listen(Event::FallingEdge);
    }

    fn observe(&mut self) -> LineObservation {
        let initial = FIRST_EDGE_CYCLES.load(Ordering::Acquire);
        LineObservation {
            high: self.pin.is_high(),
            pending: self.pin.is_interrupt_set(),
            sticky: STICKY_EDGES.load(Ordering::Acquire),
            first_edge_cycles: (initial != 0).then_some(initial),
            observed_cycles: Some(esp_hal::xtensa_lx::timer::get_cycle_count()),
        }
    }

    fn disarm(&mut self) {
        self.pin.unlisten();
        self.pin.clear_interrupt();
        // Preserve sticky/first-cycle evidence until the next controlled
        // arm. Clearing here could race a late ISR edge after observation.
    }
}
