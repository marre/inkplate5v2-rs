// SPDX-License-Identifier: Apache-2.0

//! Local I2S1 register access. Never writes the shared clock tree.
//! GPIO routing is handled separately by the owning scan transport.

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
    #[cfg(feature = "uniform-fast-probe")]
    UniformMode,
    #[cfg(all(feature = "uniform-frame", feature = "demo"))]
    UniformCounts {
        index: usize,
        sample: crate::power::lifecycle::diagnostic::TimingSample,
    },
    Poll(PollError),
    Stop(StopFailure),
}

pub(crate) type FailedTransfer = row_attempt::Failure<TransferError, StopFailure>;

fn now_us() -> u64 {
    Instant::now().duration_since_epoch().as_micros()
}

/// Reset only after DMA quiescence has been established. The time guard ensures
/// TX_RESET is held for more than a module-clock period.
#[cfg_attr(feature = "iram-transport", esp_hal::ram)]
fn reset_stopped() {
    let regs = I2S1::regs();
    regs.conf().modify(|_, w| w.tx_fifo_reset().set_bit());
    regs.conf().modify(|_, w| w.tx_fifo_reset().clear_bit());
    regs.lc_conf().modify(|_, w| w.out_rst().set_bit());
    regs.lc_conf().modify(|_, w| w.out_rst().clear_bit());
    regs.conf().modify(|_, w| w.tx_reset().set_bit());
    esp_hal::delay::Delay::new().delay_micros(1);
    regs.conf().modify(|_, w| w.tx_reset().clear_bit());
    fence(Ordering::SeqCst);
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

    #[inline(always)]
    fn prepare_descriptor(&mut self, repeat: bool) -> Result<usize, TransferError> {
        if !repeat {
            self.buffer
                .set_burst_config(BurstConfig::Enabled)
                .map_err(|_| TransferError::BurstConfiguration)?;
        }
        let descriptor = self.buffer.prepare().start as usize;
        if !(0x3ff0_0000..0x4000_0000).contains(&descriptor) || descriptor & 3 != 0 {
            return Err(TransferError::DescriptorAddress);
        }
        Ok(descriptor)
    }

    #[cfg(feature = "uniform-frame")]
    #[esp_hal::ram]
    pub(super) fn send_uniform_rows(
        &mut self,
        start_ms: u64,
        mut observe: Option<&mut dyn FnMut(usize, bool) -> Result<(), TransferError>>,
    ) -> Result<(), FailedTransfer> {
        let valid = self.state == TransferState::Staged && !self.dma_pending && self.routed;
        self.state = TransferState::Faulted;
        let result = (|| {
            if !valid {
                return Err(TransferError::InvalidState);
            }
            self.verify_stopped().map_err(TransferError::Stop)?;
            // Fixed immutable finite descriptor; classic ESP32 TX has
            // auto write-back disabled. Each row still proves quiescence.
            let descriptor = self.prepare_descriptor(false)?;
            crate::frame_scan::uniform_loop(
                start_ms,
                || now_us() / 1000,
                |index| {
                    if let Some(callback) = observe.as_mut() {
                        callback(index, false)?;
                    }
                    #[cfg(feature = "transport-profile")]
                    let mut stamps = self.begin_context();
                    self.transfer(
                        SOURCE_RELEASE_GUARD_PERIODS,
                        index != 0,
                        Some(descriptor),
                        #[cfg(feature = "transport-profile")]
                        &mut stamps,
                    )?;
                    #[cfg(feature = "transport-profile")]
                    self.latch(index != 0, stamps);
                    #[cfg(not(feature = "transport-profile"))]
                    self.pins.latch_row();
                    if let Some(callback) = observe.as_mut() {
                        callback(index, true)?;
                    }
                    Ok(())
                },
            )
            .map_err(|error| match error {
                crate::frame_scan::Error::Io(primary) => primary,
                crate::frame_scan::Error::ClockRegressed => {
                    TransferError::Poll(PollError::ClockRegressed)
                }
                crate::frame_scan::Error::Timeout => TransferError::Poll(PollError::Timeout),
                crate::frame_scan::Error::InvalidPhase => TransferError::InvalidState,
            })?;
            // Last transfer already established finite EOF, idle and stop.
            self.verify_stopped().map_err(TransferError::Stop)
        })();
        match result {
            Ok(()) => {
                self.state = TransferState::Completed;
                Ok(())
            }
            Err(primary) => Err(row_attempt::Failure {
                primary,
                stop: self.stop(),
            }),
        }
    }

    /// Characterization only. No ordinary frame sender selects this mode.
    #[cfg(feature = "uniform-fast-probe")]
    #[esp_hal::ram]
    pub(super) fn send_fast_uniform_rows(
        &mut self,
        trial: crate::FastTrial,
        start_ms: u64,
        mut observe: impl FnMut(usize, bool) -> Result<(), TransferError>,
    ) -> Result<(), FailedTransfer> {
        let valid = self.state == TransferState::Staged && !self.dma_pending && self.routed;
        self.state = TransferState::Faulted;
        let result = (|| {
            if !valid {
                return Err(TransferError::InvalidState);
            }
            self.verify_stopped().map_err(TransferError::Stop)?;
            let descriptor = self.prepare_descriptor(false)?;
            let regs = I2S1::regs();
            regs.conf1().modify(|_, w| w.tx_stop_en().clear_bit());
            if regs.conf1().read().tx_stop_en().bit_is_set() {
                return Err(TransferError::UniformMode);
            }
            crate::frame_scan::uniform_loop(
                start_ms,
                || now_us() / 1000,
                |index| {
                    observe(index, false)?;
                    self.fast_uniform_row(descriptor, trial)?;
                    self.pins.latch_row();
                    observe(index, true)
                },
            )
            .map_err(|error| match error {
                crate::frame_scan::Error::Io(primary) => primary,
                crate::frame_scan::Error::ClockRegressed => {
                    TransferError::Poll(PollError::ClockRegressed)
                }
                crate::frame_scan::Error::Timeout => TransferError::Poll(PollError::Timeout),
                crate::frame_scan::Error::InvalidPhase => TransferError::InvalidState,
            })?;
            self.verify_stopped().map_err(TransferError::Stop)?;
            regs.conf1().modify(|_, w| w.tx_stop_en().set_bit());
            if regs.conf1().read().tx_stop_en().bit_is_clear() {
                return Err(TransferError::UniformMode);
            }
            Ok(())
        })();
        match result {
            Ok(()) => {
                self.state = TransferState::Completed;
                Ok(())
            }
            // Faulted owner cannot rearm. Do not change mode on uncertain stop.
            Err(primary) => Err(row_attempt::Failure {
                primary,
                stop: self.stop(),
            }),
        }
    }

    #[cfg(feature = "uniform-fast-probe")]
    #[esp_hal::ram]
    fn fast_uniform_row(
        &mut self,
        descriptor: usize,
        trial: crate::FastTrial,
    ) -> Result<(), TransferError> {
        use crate::StopDelay;
        let (guard, dwell) = trial.timing();
        // Compute before starting DMA. Fixed trials request at most 16 periods.
        let cycles = match dwell {
            StopDelay::Periods(n) | StopDelay::TxFirstPeriods(n) => {
                source_release_guard_cycles(esp_hal::clock::cpu_clock().as_hz()) * n
            }
            StopDelay::Micros(_) => 0,
        };
        reset_stopped();
        let regs = I2S1::regs();
        let pending = regs.int_raw().read().bits();
        // SAFETY: exclusive I2S1 owner, stopped link, immutable finite
        // descriptor prepared and address-checked once at batch entry.
        unsafe {
            regs.int_clr().write(|w| w.bits(pending));
            regs.lc_conf().write(|w| w.bits(0x0a00));
            regs.out_link()
                .modify(|_, w| w.outlink_addr().bits((descriptor & 0x000f_ffff) as u32));
        }
        let raw = regs.int_raw().read();
        if raw.out_total_eof().bit_is_set() || raw.out_dscr_err().bit_is_set() {
            return Err(TransferError::StaleDmaStatus(raw.bits()));
        }
        self.dma_pending = true;
        fence(Ordering::SeqCst);
        regs.out_link().modify(|_, w| w.outlink_start().set_bit());

        // Omit the separate FIFO readiness wait, apply the selected guard at
        // fresh EOF, then allow nominal trailing clocks before stopping.
        // This is not a proof of physical drain.
        start_and_release(&mut self.pins, guard).map_err(TransferError::Poll)?;
        match dwell {
            StopDelay::Micros(us) => esp_hal::delay::Delay::new().delay_micros(us),
            StopDelay::Periods(0) | StopDelay::TxFirstPeriods(0) => {}
            StopDelay::Periods(_) | StopDelay::TxFirstPeriods(_) => {
                esp_hal::xtensa_lx::timer::delay(cycles)
            }
        }
        // Compare the order used by stop() against the link-first control.
        // Neither command releases ownership. Both precede the same checks.
        if matches!(dwell, StopDelay::TxFirstPeriods(_)) {
            regs.conf().modify(|_, w| w.tx_start().clear_bit());
            request_link_stop();
        } else {
            request_link_stop();
            regs.conf().modify(|_, w| w.tx_start().clear_bit());
        }
        wait(ROW_TIMEOUT_US, now_us, || {
            let raw = regs.int_raw().read();
            if raw.out_dscr_err().bit_is_set() {
                return Err(PollError::Descriptor);
            }
            Ok(raw.out_total_eof().bit_is_set()
                && !regs.conf().read().tx_start().bit_is_set()
                && regs.state().read().tx_idle().bit_is_set())
        })
        .map_err(TransferError::Poll)?;
        fence(Ordering::SeqCst);
        self.dma_pending = false;
        Ok(())
    }

    #[cfg_attr(feature = "iram-transport", esp_hal::ram)]
    fn transfer(
        &mut self,
        guard_periods: u32,
        repeat: bool,
        #[cfg(feature = "uniform-frame")] prepared_descriptor: Option<usize>,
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
        #[cfg(feature = "uniform-frame")]
        let descriptor = match prepared_descriptor {
            Some(descriptor) => descriptor,
            None => self.prepare_descriptor(repeat)?,
        };
        #[cfg(not(feature = "uniform-frame"))]
        let descriptor = self.prepare_descriptor(repeat)?;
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
            #[cfg(feature = "uniform-frame")]
            None,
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
