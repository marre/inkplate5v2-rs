// SPDX-License-Identifier: Apache-2.0

//! Local I2S1 register access. Never writes the shared clock tree.
//! The explicit logic probe also needs software-controlled GPIO output enables.

use super::{DetachedScan, Pins, TransferState};
use crate::dma_poll::{PollError, completed, stopped, wait, wait_edge};
use crate::row_attempt::{self, RowIo};
use crate::scan_profile::{
    PROFILE, Register, SOURCE_RELEASE_GUARD_PERIODS, clock_matches, source_release_guard_cycles,
};
use core::sync::atomic::{Ordering, fence};
use esp_hal::{
    dma::{BurstConfig, DmaTxBuffer},
    peripherals::I2S1,
    time::Instant,
};

/// Classic ESP32 TRM v5.9 ch. 6, GPIO_FUNCn_OUT_SEL_CFG. HAL connect_to selects
/// peripheral OE, which is constant high for these lanes. Set software
/// OE in the same write as OUT_SEL, never after connecting the signal.
#[cfg(feature = "explicit-uniform-logic")]
pub(super) fn route_explicit_lane(
    pad: &mut esp_hal::gpio::Flex<'_>,
    signal: esp_hal::gpio::OutputSignal,
) -> Result<(), super::pins::RouteError> {
    use super::pins::RouteError::MatrixReadback;
    use esp_hal::{gpio::OutputSignal, peripherals::GPIO};

    // Flex::new selected the GPIO function. Use the owned pad to identify
    // its register. Restore input-disable on lanes without PCNT taps.
    pad.set_output_enable(false);
    let number = pad.peripheral_input().gpio_number();
    if !matches!(
        signal,
        OutputSignal::I2S1O_DATA_8
            | OutputSignal::I2S1O_DATA_9
            | OutputSignal::I2S1O_DATA_16
            | OutputSignal::I2S1O_DATA_17
            | OutputSignal::I2S1O_DATA_19
    ) {
        pad.set_input_enable(false);
    }
    let pin = number.ok_or(MatrixReadback)?;
    let regs = GPIO::regs();
    let route = regs
        .func_out_sel_cfg_iter()
        .nth(usize::from(pin))
        .ok_or(MatrixReadback)?;
    let enabled = match pin {
        0..=31 => regs.enable().read().bits() & (1u32 << pin),
        32..=33 => regs.enable1().read().bits() & (1u32 << (pin - 32)),
        _ => return Err(MatrixReadback),
    };
    let lane = signal as u16;
    if enabled != 0 || !(174..=185).contains(&lane) {
        return Err(MatrixReadback);
    }
    // SAFETY: the exclusively borrowed Flex identifies this one pad.
    // 174..185 are I2S1 DATA8..19, valid 9-bit matrix selectors. Preserve
    // reserved bits, disable both inversions and select the cleared GPIO
    // enable bit in this single per-pad configuration register.
    route.modify(|_, w| unsafe {
        w.out_sel()
            .bits(lane)
            .inv_sel()
            .clear_bit()
            .oen_sel()
            .set_bit()
            .oen_inv_sel()
            .clear_bit()
    });
    if !crate::explicit_frame::uniform::route_matches(lane, route.read().bits()) {
        return Err(MatrixReadback);
    }
    Ok(())
}

/// Re-route only the explicit CKV lane between GPIO_OUT and I2S1 DATA18 while
/// its software output enable stays active. The caller must preload the GPIO
/// latch at the level both sources currently hold so the switch produces no
/// edge. Readback verifies OEN_SEL, inversions and the selected signal.
#[cfg(feature = "explicit-optical-demo")]
pub(super) fn switch_explicit_ckv(
    pad: &mut esp_hal::gpio::Flex<'_>,
    to_i2s: bool,
) -> Result<(), super::pins::RouteError> {
    use super::pins::RouteError;
    use esp_hal::{gpio::OutputSignal, peripherals::GPIO};

    let number = pad
        .peripheral_input()
        .gpio_number()
        .ok_or(RouteError::MatrixReadback)?;
    let regs = GPIO::regs();
    let route = regs
        .func_out_sel_cfg_iter()
        .nth(usize::from(number))
        .ok_or(RouteError::MatrixReadback)?;
    let enabled = match number {
        0..=31 => regs.enable().read().bits() & (1u32 << number),
        32..=33 => regs.enable1().read().bits() & (1u32 << (number - 32)),
        _ => return Err(RouteError::MatrixReadback),
    };
    if number != 32 || enabled == 0 {
        return Err(RouteError::MatrixReadback);
    }
    let (previous, lane) = if to_i2s {
        (
            OutputSignal::GPIO as u16,
            OutputSignal::I2S1O_DATA_18 as u16,
        )
    } else {
        (
            OutputSignal::I2S1O_DATA_18 as u16,
            OutputSignal::GPIO as u16,
        )
    };
    let current = route.read().bits();
    if (current & 0xfff) != ((1u32 << 10) | u32::from(previous)) {
        return Err(RouteError::MatrixReadback);
    }
    // SAFETY: the exclusively borrowed Flex identifies GPIO32; the selected
    // signal is either its GPIO latch or I2S1 DATA18 (184, 9-bit matrix
    // selector). Preserve software output enable and clear both inversions.
    route.modify(|_, w| unsafe {
        w.out_sel()
            .bits(lane)
            .inv_sel()
            .clear_bit()
            .oen_sel()
            .set_bit()
            .oen_inv_sel()
            .clear_bit()
    });
    let actual = route.read().bits();
    if (actual & 0xfff) != ((1u32 << 10) | u32::from(lane)) {
        return Err(RouteError::MatrixReadback);
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ConfigError {
    UnexpectedClock(u32),
    Busy,
    Readback {
        register: Register,
        expected: u32,
        actual: u32,
    },
}

impl DetachedScan<'_> {
    /// Apply the panel's fixed LCD configuration with every pad detached.
    /// This method is deliberately available only on the owning transport.
    /// The HAL has already reset/configured I2S and owns its clock guards.
    /// Refuse a clock mismatch rather than overriding HAL clock bookkeeping.
    pub(crate) fn configure_scan_profile(&mut self) -> Result<(), ConfigError> {
        if self.state != TransferState::Unconfigured {
            return Err(ConfigError::Busy);
        }
        self.state = TransferState::Faulted;
        let regs = I2S1::regs();
        let clock = regs.clkm_conf().read().bits();
        #[cfg(feature = "explicit-frame-demo")]
        {
            if !crate::explicit_frame::clock_matches(clock) {
                return Err(ConfigError::UnexpectedClock(clock));
            }
            if regs.conf().read().tx_start().bit_is_set()
                || regs.conf().read().rx_start().bit_is_set()
            {
                return Err(ConfigError::Busy);
            }
        }
        // In the detached experiment the 16-bit local profile is applied
        // only after the terminal benchmark has rechecked standby.
        if cfg!(feature = "explicit-frame-demo") {
            self.state = TransferState::Ready;
            return Ok(());
        }
        if !clock_matches(clock) {
            return Err(ConfigError::UnexpectedClock(clock));
        }
        let conf = regs.conf().read();
        if conf.tx_start().bit_is_set() || conf.rx_start().bit_is_set() {
            return Err(ConfigError::Busy);
        }

        for (register, value) in PROFILE {
            // SAFETY: this method requires exclusive access to the owner
            // of I2S1 and DMA_I2S1. No DMA transfer exists in this owner;
            // all GPIO routes are detached. These fixed words contain only
            // documented local configuration bits, not start/reset commands.
            // No other I2S instance or system clock register is accessed.
            unsafe {
                match register {
                    Register::Conf => regs.conf().write(|w| w.bits(value)),
                    Register::Conf2 => regs.conf2().write(|w| w.bits(value)),
                    Register::SampleRate => regs.sample_rate_conf().write(|w| w.bits(value)),
                    Register::Fifo => regs.fifo_conf().write(|w| w.bits(value)),
                    Register::Conf1 => regs.conf1().write(|w| w.bits(value)),
                    Register::Channel => regs.conf_chan().write(|w| w.bits(value)),
                    Register::Timing => regs.timing().write(|w| w.bits(value)),
                };
            }
            let actual = match register {
                Register::Conf => regs.conf().read().bits(),
                Register::Conf2 => regs.conf2().read().bits(),
                Register::SampleRate => regs.sample_rate_conf().read().bits(),
                Register::Fifo => regs.fifo_conf().read().bits(),
                Register::Conf1 => regs.conf1().read().bits(),
                Register::Channel => regs.conf_chan().read().bits(),
                Register::Timing => regs.timing().read().bits(),
            };
            if actual != value {
                return Err(ConfigError::Readback {
                    register,
                    expected: value,
                    actual,
                });
            }
        }
        let clock = regs.clkm_conf().read().bits();
        if !clock_matches(clock) {
            return Err(ConfigError::UnexpectedClock(clock));
        }
        self.state = TransferState::Ready;
        Ok(())
    }
}

const ROW_TIMEOUT_US: u64 = 25_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum TransferError {
    InvalidState,
    BurstConfiguration,
    DescriptorAddress,
    StaleDmaStatus(u32),
    #[cfg(feature = "explicit-uniform-logic")]
    PreStartEdges(crate::explicit_frame::uniform::UniformCounts),
    #[cfg(feature = "explicit-uniform-logic")]
    UniformDescriptor(usize),
    #[cfg(any(
        feature = "explicit-uniform-logic",
        feature = "explicit-input-controls"
    ))]
    EofDescriptor {
        expected: u32,
        observed: u32,
    },
    #[cfg(feature = "explicit-frame-demo")]
    ExplicitProfile,
    #[cfg(feature = "explicit-frame-demo")]
    ExplicitStorage,
    #[cfg(feature = "explicit-frame-demo")]
    ExplicitEncoding,
    #[cfg(feature = "explicit-frame-demo")]
    ExplicitWorker,
    #[cfg(feature = "explicit-input-controls")]
    CycleControl(usize),
    #[cfg(feature = "explicit-input-controls")]
    CycleRefill {
        frame: usize,
        block: usize,
        reason: crate::explicit_frame::cadence::TimingFault,
        link_us: u64,
        refill_us: u64,
        tx_started_us: u32,
        launched: explicit::CycleStatus,
        sampled: explicit::CycleStatus,
        expected_eof: u32,
    },
    #[cfg(feature = "explicit-input-controls")]
    CycleTiming {
        frame: usize,
        block: usize,
        reason: crate::explicit_frame::cadence::TimingFault,
        us: u64,
    },
    Poll(PollError),
    Stop(StopFailure),
}

pub(crate) type FailedTransfer = row_attempt::Failure<TransferError, StopFailure>;

// Keep the monotonic microsecond helper in IRAM for explicit-frame builds so
// flash instruction-cache misses during bounded launch spins cannot consume
// the documented microsecond timing envelope. It still uses the pinned HAL
// LACT clock source and does not alter shared clock configuration.
#[cfg_attr(
    all(target_arch = "xtensa", feature = "explicit-frame-demo"),
    esp_hal::ram
)]
fn now_us() -> u64 {
    Instant::now().duration_since_epoch().as_micros()
}

/// Reset only after DMA quiescence has been established. The guard ensures
/// TX_RESET is held for more than a module-clock period.
#[cfg_attr(feature = "iram-transport", esp_hal::ram)]
fn reset_stopped_with(guard: impl FnOnce()) {
    let regs = I2S1::regs();
    regs.conf().modify(|_, w| w.tx_fifo_reset().set_bit());
    regs.conf().modify(|_, w| w.tx_fifo_reset().clear_bit());
    regs.lc_conf().modify(|_, w| w.out_rst().set_bit());
    regs.lc_conf().modify(|_, w| w.out_rst().clear_bit());
    regs.conf().modify(|_, w| w.tx_reset().set_bit());
    guard();
    regs.conf().modify(|_, w| w.tx_reset().clear_bit());
    fence(Ordering::SeqCst);
}

#[cfg_attr(feature = "iram-transport", esp_hal::ram)]
fn reset_stopped() {
    reset_stopped_with(|| esp_hal::delay::Delay::new().delay_micros(1));
}

#[cfg_attr(feature = "iram-transport", esp_hal::ram)]
fn request_link_stop() {
    I2S1::regs().out_link().modify(|_, w| {
        w.outlink_stop().set_bit();
        w.outlink_start().clear_bit()
    });
}

/// Keep the TX_START-to-SPH edge path in instruction RAM to avoid flash
/// instruction-cache stalls in the short trailing-clock window. The caller
/// still requires normal cache access for the rest of the transfer.
#[esp_hal::ram]
fn start_and_release(pins: &mut Pins<'_>, guard_periods: u32) -> Result<(), PollError> {
    let regs = I2S1::regs();
    let guard = source_release_guard_cycles(esp_hal::clock::cpu_clock().as_hz()) * guard_periods;
    let start = now_us();
    pins.begin_row();
    regs.conf().modify(|_, w| w.tx_start().set_bit());

    wait_edge(
        start,
        ROW_TIMEOUT_US,
        now_us,
        || {
            let raw = regs.int_raw().read();
            if raw.out_dscr_err().bit_is_set() {
                Err(PollError::Descriptor)
            } else {
                Ok(raw.out_total_eof().bit_is_set())
            }
        },
        || {
            // A nominal cycle guard, not a CL-synchronized edge. A
            // zero guard skips the delay for the logic-only sweep.
            if guard != 0 {
                esp_hal::xtensa_lx::timer::delay(guard);
            }
            pins.release_source_start();
        },
    )
}

/// Read-only failure evidence; status can change after the deadline.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct StopFailure {
    pub(crate) reason: PollError,
    pub(crate) dma_pending: bool,
    pub(crate) out_total_eof: bool,
    pub(crate) tx_idle: bool,
    pub(crate) out_link: u32,
    pub(crate) state: u32,
    pub(crate) conf: u32,
    pub(crate) conf1: u32,
    pub(crate) clkm_conf: u32,
    pub(crate) lc_conf: u32,
    pub(crate) int_raw: u32,
}

fn stop_failure(reason: PollError, dma_pending: bool) -> StopFailure {
    let regs = I2S1::regs();
    let link = regs.out_link().read();
    let state = regs.state().read();
    let raw = regs.int_raw().read();
    StopFailure {
        reason,
        dma_pending,
        out_total_eof: raw.out_total_eof().bit_is_set(),
        tx_idle: state.tx_idle().bit_is_set(),
        out_link: link.bits(),
        state: state.bits(),
        conf: regs.conf().read().bits(),
        conf1: regs.conf1().read().bits(),
        clkm_conf: regs.clkm_conf().read().bits(),
        lc_conf: regs.lc_conf().read().bits(),
        int_raw: raw.bits(),
    }
}

impl DetachedScan<'_> {
    /// Classic ESP32 TRM v5.9 register 22.13 reserves OUT_LINK bit 31.
    /// No PARK indication is assumed. The HAL resets DMA at construction;
    /// after a start, only a successful finite transfer proves quiescence.
    /// A stop request or TX_IDLE alone cannot release DMA ownership.
    #[cfg_attr(feature = "iram-transport", esp_hal::ram)]
    pub(super) fn stop(&mut self) -> Result<(), StopFailure> {
        let regs = I2S1::regs();
        regs.conf().modify(|_, w| w.tx_start().clear_bit());
        request_link_stop();
        self.verify_stopped()
    }

    /// Check the same bounded stop predicate without issuing commands.
    /// This does not establish DMA completion: dma_pending must already
    /// be false, based on the owner's successful finite-transfer evidence.
    #[cfg_attr(feature = "iram-transport", esp_hal::ram)]
    fn verify_stopped(&self) -> Result<(), StopFailure> {
        let regs = I2S1::regs();
        wait(ROW_TIMEOUT_US, now_us, || {
            stopped(
                self.dma_pending,
                regs.conf().read().tx_start().bit_is_set(),
                regs.state().read().tx_idle().bit_is_set(),
            )
        })
        .map_err(|reason| stop_failure(reason, self.dma_pending))?;
        fence(Ordering::SeqCst);
        Ok(())
    }

    /// Transfer the staged row using the owned direct control pins.
    /// Source start is released at DMA EOF; latch only after TX idle.
    /// Requires powered routing established by the owning lifecycle.
    ///
    /// Failure attempts stop, retains both outcomes, and permanently
    /// faults this owner. There is no buffer release or retry path yet.
    pub(crate) fn send_staged(&mut self) -> Result<(), FailedTransfer> {
        self.send_staged_with_guard(SOURCE_RELEASE_GUARD_PERIODS)
    }

    /// The fixed logic-only diagnostic may vary the guard for one row.
    /// No persistent setting is stored or exposed to the display API.
    pub(super) fn send_staged_with_guard(
        &mut self,
        guard_periods: u32,
    ) -> Result<(), FailedTransfer> {
        self.send_row_with_guard(guard_periods, false)
    }

    /// Repeat only the last successfully completed immutable row. No
    /// buffer fill or burst-layout reconfiguration is needed. The HAL
    /// still prepares descriptors and the peripheral completes a fresh
    /// finite transfer, including all reset/idle checks and post-row stop.
    pub(super) fn send_repeated(&mut self) -> Result<(), FailedTransfer> {
        self.send_row_with_guard(SOURCE_RELEASE_GUARD_PERIODS, true)
    }

    #[cfg_attr(feature = "iram-transport", esp_hal::ram)]
    fn send_row_with_guard(
        &mut self,
        guard_periods: u32,
        repeat: bool,
    ) -> Result<(), FailedTransfer> {
        row_attempt::run(self, guard_periods, repeat)
    }

    #[cfg_attr(feature = "iram-transport", esp_hal::ram)]
    fn transfer(
        &mut self,
        guard_periods: u32,
        repeat: bool,
        #[cfg(feature = "transport-profile")] stamps: &mut [u64; 9],
    ) -> Result<(), TransferError> {
        #[cfg(feature = "transport-profile")]
        {
            stamps[1] = now_us();
        }
        reset_stopped();
        #[cfg(feature = "transport-profile")]
        {
            stamps[2] = now_us();
        }
        // Let the HAL validate alignment and descriptor configuration for
        // burst transfers before enabling them in the peripheral.
        if !repeat {
            self.buffer
                .set_burst_config(BurstConfig::Enabled)
                .map_err(|_| TransferError::BurstConfiguration)?;
        }
        let descriptor = self.buffer.prepare().start as usize;
        // The link register stores the low 20 bits of a DRAM descriptor
        // address. Refuse truncation of an unexpected address.
        if !(0x3ff0_0000..0x4000_0000).contains(&descriptor) || descriptor & 3 != 0 {
            return Err(TransferError::DescriptorAddress);
        }
        let regs = I2S1::regs();
        let pending = regs.int_raw().read().bits();
        // SAFETY: I2S1 is exclusively owned by self.parallel, the link
        // is known quiescent, and the HAL has prepared the static DMA buffer.
        // Clear only observed interrupt bits; configure burst mode without
        // auto write-back, and use only the validated descriptor address.
        unsafe {
            regs.int_clr().write(|w| w.bits(pending));
            regs.lc_conf().write(|w| w.bits(0x0a00));
            regs.out_link()
                .modify(|_, w| w.outlink_addr().bits((descriptor & 0x000f_ffff) as u32));
        }
        // A stale completion or descriptor error must not be attributed to
        // the next row. Check the W1C readback before publishing the start.
        let raw = regs.int_raw().read();
        if raw.out_total_eof().bit_is_set() || raw.out_dscr_err().bit_is_set() {
            return Err(TransferError::StaleDmaStatus(raw.bits()));
        }
        self.dma_pending = true;
        fence(Ordering::SeqCst);
        regs.out_link().modify(|_, w| w.outlink_start().set_bit());
        #[cfg(feature = "transport-profile")]
        {
            stamps[3] = now_us();
        }
        // The HAL waits for FIFO readiness before starting TX. Preserve
        // that requirement without its unbounded polling loop.
        wait(ROW_TIMEOUT_US, now_us, || {
            let raw = regs.int_raw().read();
            if raw.out_dscr_err().bit_is_set() {
                Err(PollError::Descriptor)
            } else {
                Ok(raw.tx_rempty().bit_is_set())
            }
        })
        .map_err(TransferError::Poll)?;
        esp_hal::delay::Delay::new().delay_micros(1);
        #[cfg(feature = "transport-profile")]
        {
            stamps[4] = now_us();
        }
        // EOF is a descriptor event, not an idle-transmitter indication.
        // The short trailing-clock window requires a prompt SPH release.
        start_and_release(&mut self.pins, guard_periods).map_err(TransferError::Poll)?;
        #[cfg(feature = "transport-profile")]
        {
            stamps[5] = now_us();
        }
        // TX_IDLE may initially be high after TX_START. Preserve the
        // HAL-derived guard before testing idle, not before the SPH edge.
        esp_hal::delay::Delay::new().delay_micros(1);
        // The HAL supplies a finite, non-circular descriptor list. Wait
        // for its fresh total EOF and the distinct transmitter-idle event
        // before clearing TX_START; never infer completion from STOP alone.
        wait(ROW_TIMEOUT_US, now_us, || {
            let raw = regs.int_raw().read();
            completed(
                raw.out_total_eof().bit_is_set(),
                regs.state().read().tx_idle().bit_is_set(),
                raw.out_dscr_err().bit_is_set(),
            )
        })
        .map_err(TransferError::Poll)?;
        #[cfg(feature = "transport-profile")]
        {
            stamps[6] = now_us();
        }
        request_link_stop();
        regs.conf().modify(|_, w| w.tx_start().clear_bit());
        wait(ROW_TIMEOUT_US, now_us, || {
            let raw = regs.int_raw().read();
            if raw.out_dscr_err().bit_is_set() {
                return Err(PollError::Descriptor);
            }
            Ok(!regs.conf().read().tx_start().bit_is_set()
                && regs.state().read().tx_idle().bit_is_set())
        })
        .map_err(TransferError::Poll)?;
        fence(Ordering::SeqCst);
        self.dma_pending = false;
        #[cfg(feature = "transport-profile")]
        {
            stamps[7] = now_us();
        }
        Ok(())
    }
}

impl RowIo for DetachedScan<'_> {
    type Error = TransferError;
    type StopError = StopFailure;
    #[cfg(feature = "transport-profile")]
    type Context = [u64; 9];
    #[cfg(not(feature = "transport-profile"))]
    type Context = ();

    #[inline(always)]
    fn status(&self) -> (TransferState, bool, bool) {
        (self.state, self.dma_pending, self.routed)
    }

    #[inline(always)]
    fn set_state(&mut self, state: TransferState) {
        self.state = state;
    }

    #[inline(always)]
    fn invalid_error() -> Self::Error {
        TransferError::InvalidState
    }

    #[inline(always)]
    fn stop_error(error: Self::StopError) -> Self::Error {
        TransferError::Stop(error)
    }

    #[inline(always)]
    fn begin_context(&mut self) -> Self::Context {
        #[cfg(feature = "transport-profile")]
        {
            [now_us(); 9]
        }
    }

    #[inline(always)]
    fn verify(&mut self) -> Result<(), Self::StopError> {
        self.verify_stopped()
    }

    #[inline(always)]
    fn stop(&mut self) -> Result<(), Self::StopError> {
        DetachedScan::stop(self)
    }

    #[inline(always)]
    fn transfer_stopped(
        &mut self,
        guard_periods: u32,
        repeat: bool,
        _context: &mut Self::Context,
    ) -> Result<(), Self::Error> {
        self.transfer(
            guard_periods,
            repeat,
            #[cfg(feature = "transport-profile")]
            _context,
        )
    }

    #[inline(always)]
    fn latch(&mut self, _repeat: bool, _context: Self::Context) {
        self.pins.latch_row();
        #[cfg(feature = "transport-profile")]
        {
            let mut stamps = _context;
            stamps[8] = now_us();
            self.row_profile.record(_repeat, stamps);
        }
    }
}

#[cfg(feature = "explicit-frame-demo")]
mod explicit;
