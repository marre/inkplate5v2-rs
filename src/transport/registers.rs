// SPDX-License-Identifier: Apache-2.0

//! Local I2S1 register access. Never writes the shared clock tree.
//! The explicit engine owns GPIO routing and checks its matrix readback.

use super::{DetachedScan, TransferState};
use crate::dma_poll::{PollError, stopped, wait};
use core::sync::atomic::{Ordering, fence};
use esp_hal::{peripherals::I2S1, time::Instant};

/// Classic ESP32 TRM v5.9 ch. 6, GPIO_FUNCn_OUT_SEL_CFG. HAL connect_to selects
/// peripheral OE, which is constant high for these lanes. Set software
/// OE in the same write as OUT_SEL, never after connecting the signal.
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
    if !route_matches(lane, route.read().bits()) {
        return Err(MatrixReadback);
    }
    Ok(())
}

fn route_matches(lane: u16, readback: u32) -> bool {
    readback & 0xfff == (1u32 << 10) | u32::from(lane)
}

/// Re-route only the explicit CKV lane between GPIO_OUT and I2S1 DATA18 while
/// its software output enable stays active. The caller must preload the GPIO
/// latch at the level both sources currently hold so the switch produces no
/// edge. Readback verifies OEN_SEL, inversions and the selected signal.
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
}

impl DetachedScan<'_> {
    /// Validate the HAL-selected explicit clock and stopped state with every
    /// pad still detached. Profile registers are applied only when refresh starts.
    pub(crate) fn configure_scan_profile(&mut self) -> Result<(), ConfigError> {
        if self.state != TransferState::Unconfigured {
            return Err(ConfigError::Busy);
        }
        self.state = TransferState::Faulted;
        let regs = I2S1::regs();
        let clock = regs.clkm_conf().read().bits();
        if !crate::explicit_frame::clock_matches(clock) {
            return Err(ConfigError::UnexpectedClock(clock));
        }
        if regs.conf().read().tx_start().bit_is_set() || regs.conf().read().rx_start().bit_is_set()
        {
            return Err(ConfigError::Busy);
        }
        self.state = TransferState::Ready;
        Ok(())
    }
}

const ROW_TIMEOUT_US: u64 = 25_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum TransferError {
    InvalidState,
    StaleDmaStatus(u32),
    EofDescriptor {
        expected: u32,
        observed: u32,
    },
    ExplicitProfile,
    ExplicitStorage,
    ExplicitEncoding,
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
    CycleTiming {
        frame: usize,
        block: usize,
        reason: crate::explicit_frame::cadence::TimingFault,
        us: u64,
    },
    SupervisionEvent,
    PadCounts,
    Poll(PollError),
    Stop(StopFailure),
}

// Keep the explicit monotonic microsecond helper in IRAM so flash
// instruction-cache misses during bounded launch spins cannot consume the
// documented microsecond timing envelope. It still uses the pinned HAL
// LACT clock source and does not alter shared clock configuration.
#[esp_hal::ram]
fn now_us() -> u64 {
    Instant::now().duration_since_epoch().as_micros()
}

/// Reset only after DMA quiescence has been established. The guard ensures
/// TX_RESET is held for more than a module-clock period.
#[esp_hal::ram]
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

#[esp_hal::ram]
fn request_link_stop() {
    I2S1::regs().out_link().modify(|_, w| {
        w.outlink_stop().set_bit();
        w.outlink_start().clear_bit()
    });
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
    #[esp_hal::ram]
    pub(super) fn stop(&mut self) -> Result<(), StopFailure> {
        let regs = I2S1::regs();
        regs.conf().modify(|_, w| w.tx_start().clear_bit());
        request_link_stop();
        self.verify_stopped()
    }

    /// Check the same bounded stop predicate without issuing commands.
    /// This does not establish DMA completion: dma_pending must already
    /// be false, based on the owner's successful finite-transfer evidence.
    #[esp_hal::ram]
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
}

#[allow(unsafe_code)]
mod explicit;

#[cfg(feature = "compact-native16")]
#[allow(unsafe_code)]
mod native;

#[cfg(feature = "compact-native16")]
pub(crate) use native::NativeError;
