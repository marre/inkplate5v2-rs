// SPDX-License-Identifier: Apache-2.0

//! Explicit 16-bit I2S1 DMA transport helpers for the powered optical engine.

use super::{TransferError, now_us, request_link_stop, reset_stopped_with};
use crate::{
    dma_poll::{PollError, completed, wait, wait_edge},
    explicit_frame::{
        Plan, ROW_STREAM_BYTES, STAGED_BYTES, STREAM_BYTES, cadence::ProgressWatch, clock_matches,
    },
    transport::DetachedScan,
};
use core::sync::atomic::{AtomicU32, Ordering, fence};
use esp_hal::{
    dma::DmaDescriptor, dma_buffers_chunk_size, dma_descriptors_chunk_size, peripherals::I2S1,
};

mod stream;

/// Non-atomic diagnostic samples. Never a completion/ownership predicate.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(crate) struct CycleStatus {
    raw: u32,
    state: u32,
    conf: u32,
    current: u32,
    eof_address: u32,
}

impl CycleStatus {
    pub(crate) fn capture(raw: u32, state: u32) -> Self {
        let regs = I2S1::regs();
        Self {
            raw,
            state,
            conf: regs.conf().read().bits(),
            current: regs.outlink_dscr().read().bits(),
            eof_address: regs.out_eof_des_addr().read().bits(),
        }
    }
}

/// Nominal 1 us synchronous guard for the explicit cycle path.
fn delay_one_microsecond() {
    let cycles = (esp_hal::clock::cpu_clock().as_hz() / 1_000_000).max(1);
    esp_hal::xtensa_lx::timer::delay(cycles);
}

fn reset_stopped_cycles() {
    reset_stopped_with(delay_one_microsecond);
}

const CHAIN_TIMEOUT_US: u64 = 50_000;

// Persistent singleton storage claim. The powered optical session acquires
// this once per boot; its active-session flag gates reuse across verified
// refreshes after stop/detach and shutdown.
static CLAIMED: AtomicU32 = AtomicU32::new(0);

fn configure() -> Result<(), TransferError> {
    let regs = I2S1::regs();
    if !clock_matches(regs.clkm_conf().read().bits())
        || regs.conf().read().tx_start().bit_is_set()
        || regs.conf().read().rx_start().bit_is_set()
    {
        return Err(TransferError::ExplicitProfile);
    }
    // Explicit 16-bit LCD profile, same local fields as the measured
    // detached profile except CONF1 clears TX_STOP_EN for finite chains.
    // SAFETY: the caller owns stopped I2S1 and its DMA/clock guards;
    // all output routes are disconnected. No shared clock access.
    unsafe {
        regs.conf2().write(|w| w.bits(0x20));
        regs.sample_rate_conf().write(|w| w.bits(0x0041_0041));
        regs.fifo_conf().write(|w| w.bits(0x0019_3820));
        regs.conf1()
            .write(|w| w.bits(crate::explicit_frame::EXPLICIT_CONF1));
        regs.conf_chan().write(|w| w.bits(9));
        regs.timing().write(|w| w.bits(0));
    }
    regs.conf().modify(|_, w| {
        w.rx_mono().set_bit();
        w.tx_mono().set_bit();
        w.rx_right_first().set_bit();
        w.tx_right_first().set_bit()
    });
    let conf = regs.conf().read();
    if !clock_matches(regs.clkm_conf().read().bits())
        || regs.conf2().read().bits() != 0x20
        || regs.sample_rate_conf().read().bits() != 0x0041_0041
        || regs.fifo_conf().read().bits() != 0x0019_3820
        || regs.conf1().read().bits() != crate::explicit_frame::EXPLICIT_CONF1
        || regs.conf_chan().read().bits() != 9
        || regs.timing().read().bits() != 0
        || !conf.tx_mono().bit_is_set()
        || !conf.rx_mono().bit_is_set()
        || !conf.tx_right_first().bit_is_set()
        || !conf.rx_right_first().bit_is_set()
        || conf.tx_start().bit_is_set()
        || conf.rx_start().bit_is_set()
    {
        return Err(TransferError::ExplicitProfile);
    }
    Ok(())
}

fn claim_storage() -> (&'static mut [u8], &'static mut [DmaDescriptor]) {
    // HAL macro allocations are singleton static internal memory. The
    // caller must hold CLAIMED and never expose them after uncertain stop.
    let (_, _, arena, _) = dma_buffers_chunk_size!(0, STREAM_BYTES, ROW_STREAM_BYTES);
    let (_, descriptors) =
        dma_descriptors_chunk_size!(0, crate::HEIGHT * ROW_STREAM_BYTES, ROW_STREAM_BYTES);
    (arena, descriptors)
}

fn in_dram(address: usize, bytes: usize) -> bool {
    // HAL's internal-memory allocation establishes the region. Also
    // verify alignment and the full range encodable by OUT_LINK.ADDR.
    address & 3 == 0
        && (0x3ff0_0000..0x4000_0000).contains(&address)
        && address
            .checked_add(bytes)
            .is_some_and(|end| end <= 0x4000_0000)
}

fn prepare(
    plan: Plan,
    rows: &mut [u8],
    descriptors: &mut [DmaDescriptor],
) -> Result<usize, TransferError> {
    if rows.len() != STAGED_BYTES
        || descriptors.len() < plan.rows()
        || core::mem::size_of::<DmaDescriptor>() != 12
    {
        return Err(TransferError::ExplicitStorage);
    }
    let row_base = rows.as_mut_ptr();
    let base = descriptors.as_mut_ptr();
    if !in_dram(row_base as usize, rows.len())
        || !in_dram(base as usize, core::mem::size_of_val(descriptors))
    {
        return Err(TransferError::ExplicitStorage);
    }
    for (i, desc) in descriptors.iter_mut().take(plan.rows()).enumerate() {
        let (slot, next) = plan.entry(i).ok_or(TransferError::ExplicitStorage)?;
        *desc = DmaDescriptor::EMPTY;
        desc.set_size(ROW_STREAM_BYTES);
        desc.set_length(ROW_STREAM_BYTES);
        desc.buffer = row_base.wrapping_add(slot * ROW_STREAM_BYTES);
        desc.next = next.map_or(core::ptr::null_mut(), |n| base.wrapping_add(n));
        desc.reset_for_tx(next.is_none());
    }
    Ok(base as usize)
}

impl DetachedScan<'_> {
    fn start_checked_with(
        &mut self,
        descriptor: usize,
        before_start: impl FnOnce() -> Result<u64, TransferError>,
        check: impl FnOnce(u64) -> Result<(), TransferError>,
        delay_one_us: impl Fn(),
    ) -> Result<ChainStart, TransferError> {
        let regs = I2S1::regs();
        let pending = regs.int_raw().read().bits();
        // SAFETY: only called after prepare on the HAL singleton internal
        // memory. All descriptors are aligned, finite, DMA-owned, and
        // point into immutable staged rows. No auto write-back. No CPU
        // access to rows/list until fresh total EOF and TX idle plus stop.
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
        let start = before_start()?;
        // Catch a late handoff during register setup before granting DMA
        // access. An interrupt after this sample can still delay TX.
        check(start)?;
        self.dma_pending = true;
        fence(Ordering::SeqCst);
        regs.out_link().modify(|_, w| w.outlink_start().set_bit());
        wait_edge(
            start,
            CHAIN_TIMEOUT_US,
            now_us,
            || {
                let raw = regs.int_raw().read();
                if raw.out_dscr_err().bit_is_set() {
                    Err(PollError::Descriptor)
                } else {
                    Ok(raw.tx_rempty().bit_is_set())
                }
            },
            || {},
        )
        .map_err(TransferError::Poll)?;
        delay_one_us();
        regs.conf().modify(|_, w| w.tx_start().set_bit());
        let tx_started_us = elapsed_u32(start)?;
        delay_one_us();
        Ok(ChainStart {
            start,
            tx_started_us,
        })
    }

    fn finish_chain_observed(
        &mut self,
        start: u64,
        mut progress: Option<&mut ProgressWatch>,
        frame_index: usize,
        block: usize,
        supervision: &mut dyn FnMut() -> bool,
    ) -> Result<(u64, u64), TransferError> {
        let regs = I2S1::regs();
        let mut completed_ok = false;
        for index in 1..=1_000_000usize {
            if (index == 1 || index % 64 == 0) && supervision() {
                return Err(TransferError::SupervisionEvent);
            }
            let raw = regs.int_raw().read();
            if raw.out_dscr_err().bit_is_set() {
                return Err(TransferError::Poll(PollError::Descriptor));
            }
            let total_eof = raw.out_total_eof().bit_is_set();
            if completed(total_eof, regs.state().read().tx_idle().bit_is_set(), false)
                .map_err(TransferError::Poll)?
            {
                completed_ok = true;
                break;
            }
            if !total_eof {
                if let Some(watch) = progress.as_mut() {
                    let used = now_us()
                        .checked_sub(start)
                        .ok_or(TransferError::Poll(PollError::ClockRegressed))?;
                    let current = regs.outlink_dscr().read().bits();
                    watch.observe_completion(used, current).map_err(|reason| {
                        TransferError::CycleTiming {
                            frame: frame_index,
                            block,
                            reason,
                            us: used,
                        }
                    })?;
                }
            }
            if index % 256 == 0 {
                let elapsed = now_us()
                    .checked_sub(start)
                    .ok_or(TransferError::Poll(PollError::ClockRegressed))?;
                if elapsed >= CHAIN_TIMEOUT_US {
                    return Err(TransferError::Poll(PollError::Timeout));
                }
            }
        }
        if !completed_ok {
            return Err(TransferError::Poll(PollError::Timeout));
        }
        let complete_us = now_us()
            .checked_sub(start)
            .ok_or(TransferError::Poll(PollError::ClockRegressed))?;
        if complete_us >= CHAIN_TIMEOUT_US {
            return Err(TransferError::Poll(PollError::Timeout));
        }
        request_link_stop();
        regs.conf().modify(|_, w| w.tx_start().clear_bit());
        wait(CHAIN_TIMEOUT_US, now_us, || {
            if regs.int_raw().read().out_dscr_err().bit_is_set() {
                return Err(PollError::Descriptor);
            }
            Ok(!regs.conf().read().tx_start().bit_is_set()
                && regs.state().read().tx_idle().bit_is_set())
        })
        .map_err(TransferError::Poll)?;
        fence(Ordering::SeqCst);
        self.dma_pending = false;
        let chain_us = now_us()
            .checked_sub(start)
            .ok_or(TransferError::Poll(PollError::ClockRegressed))?;
        Ok((complete_us, chain_us))
    }
}

/// CPU-observed startup stage of one finite chain. Diagnostics only.
pub(super) struct ChainStart {
    pub(super) start: u64,
    pub(super) tx_started_us: u32,
}

fn elapsed_u32(start: u64) -> Result<u32, TransferError> {
    let us = now_us()
        .checked_sub(start)
        .ok_or(TransferError::Poll(PollError::ClockRegressed))?;
    Ok(us.min(u64::from(u32::MAX)) as u32)
}
