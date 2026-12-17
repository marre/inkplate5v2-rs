// SPDX-License-Identifier: Apache-2.0

//! Detached finite-block DMA benchmark. No panel GPIO routing, no
//! continuous descriptor ring, and no new system clock configuration.

use super::{
    FailedTransfer, ROW_TIMEOUT_US, TransferError, now_us, request_link_stop, reset_stopped,
};
#[cfg(feature = "native16-probe")]
use crate::power::lifecycle::diagnostic::{NativeCounts, NativeRowsStrategy};
use crate::{
    DmaTimingReport, TIMING_BLOCK_BYTES,
    compact_phase::{BLOCK_ROWS, COMPACT_BYTES},
    dma_poll::{PollError, completed, wait, wait_edge},
    dma_timing::{EXPLICIT_LUT, EXPLICIT_ROW_BYTES, expand_explicit},
    ping_pong::{self, Event, Schedule},
    row_attempt::{Failure, TransferState},
    scan_profile::clock_matches,
    timing_bench::DmaTimingTrial,
    transport::{DetachedScan, Routing, ScanError, ScanSlot},
    waveform::DRIVE_ROW_BYTES,
};
use core::{
    hint::black_box,
    sync::atomic::{Ordering, fence},
};
use esp_hal::{
    delay::Delay,
    dma::{BurstConfig, DmaTxBuf, DmaTxBuffer},
    peripherals::I2S1,
};

const INPUT_BLOCK_BYTES: usize = BLOCK_ROWS * DRIVE_ROW_BYTES;
const BLOCKS: usize = COMPACT_BYTES / INPUT_BLOCK_BYTES;
const BENCH_TIMEOUT_US: u64 = 5_000_000;
const _: () = assert!(COMPACT_BYTES.is_multiple_of(INPUT_BLOCK_BYTES));

fn elapsed(start: u64, budget: u64) -> Result<u64, TransferError> {
    match now_us().checked_sub(start) {
        None => Err(TransferError::Poll(PollError::ClockRegressed)),
        Some(us) if us >= budget => Err(TransferError::Poll(PollError::Timeout)),
        Some(us) => Ok(us),
    }
}

fn configure_detached_16bit() -> Result<(), TransferError> {
    let regs = I2S1::regs();
    if !clock_matches(regs.clkm_conf().read().bits())
        || regs.conf().read().tx_start().bit_is_set()
        || regs.conf().read().rx_start().bit_is_set()
    {
        return Err(TransferError::TimingProfile);
    }
    // Only the owning stopped, detached I2S instance calls this. Keep
    // the HAL-managed MCLK (32 MHz normally, 64 MHz in the explicit-rate
    // benchmark build); local BCK divisor 1 is the pinned HAL's 16-bit
    // setup. No shared clock or pad routing changes.
    regs.conf2().write(|w| w.lcd_en().set_bit());
    // SAFETY: documented local field values from pinned HAL setup.
    unsafe {
        regs.sample_rate_conf().modify(|_, w| {
            w.rx_bits_mod().bits(16);
            w.tx_bits_mod().bits(16);
            w.rx_bck_div_num().bits(1);
            w.tx_bck_div_num().bits(1)
        });
        regs.fifo_conf().write(|w| {
            w.rx_fifo_mod_force_en().set_bit();
            w.tx_fifo_mod_force_en().set_bit();
            w.rx_fifo_mod().bits(1);
            w.tx_fifo_mod().bits(1);
            w.rx_data_num().bits(32);
            w.tx_data_num().bits(32);
            w.dscr_en().set_bit()
        });
        regs.conf_chan().write(|w| {
            w.rx_chan_mod().bits(1);
            w.tx_chan_mod().bits(1)
        });
    }
    regs.conf1().write(|w| {
        w.tx_stop_en().set_bit();
        w.rx_pcm_bypass().set_bit();
        w.tx_pcm_bypass().set_bit()
    });
    regs.conf().modify(|_, w| {
        w.rx_mono().set_bit();
        w.tx_mono().set_bit();
        w.rx_right_first().set_bit();
        w.tx_right_first().set_bit()
    });

    let conf2 = regs.conf2().read();
    let sample = regs.sample_rate_conf().read();
    let fifo = regs.fifo_conf().read();
    let conf1 = regs.conf1().read();
    let chan = regs.conf_chan().read();
    let conf = regs.conf().read();
    if !clock_matches(regs.clkm_conf().read().bits())
        || !conf2.lcd_en().bit_is_set()
        || conf2.lcd_tx_wrx2_en().bit_is_set()
        || conf2.lcd_tx_sdx2_en().bit_is_set()
        || sample.tx_bits_mod().bits() != 16
        || sample.rx_bits_mod().bits() != 16
        || sample.tx_bck_div_num().bits() != 1
        || sample.rx_bck_div_num().bits() != 1
        || !fifo.dscr_en().bit_is_set()
        || !fifo.tx_fifo_mod_force_en().bit_is_set()
        || !fifo.rx_fifo_mod_force_en().bit_is_set()
        || fifo.tx_fifo_mod().bits() != 1
        || fifo.rx_fifo_mod().bits() != 1
        || fifo.tx_data_num().bits() != 32
        || fifo.rx_data_num().bits() != 32
        || !conf1.tx_stop_en().bit_is_set()
        || !conf1.tx_pcm_bypass().bit_is_set()
        || !conf1.rx_pcm_bypass().bit_is_set()
        || chan.tx_chan_mod().bits() != 1
        || chan.rx_chan_mod().bits() != 1
        || !conf.tx_mono().bit_is_set()
        || !conf.rx_mono().bit_is_set()
        || !conf.tx_right_first().bit_is_set()
        || !conf.rx_right_first().bit_is_set()
        || conf.tx_start().bit_is_set()
        || conf.rx_start().bit_is_set()
        || regs.timing().read().bits() != 0
    {
        return Err(TransferError::TimingProfile);
    }
    Ok(())
}

fn validate_descriptor(descriptor: usize) -> Result<usize, TransferError> {
    // The link register stores the low 20 bits of a DRAM descriptor
    // address. Refuse truncation of an unexpected address.
    if !(0x3ff0_0000..0x4000_0000).contains(&descriptor) || descriptor & 3 != 0 {
        return Err(TransferError::DescriptorAddress);
    }
    Ok(descriptor)
}

impl DetachedScan<'_> {
    fn fill_timing_block(
        &mut self,
        slot: usize,
        input: &[u8],
        lut: &[[u8; 4]; 256],
        cache_row: bool,
    ) -> Result<(), TransferError> {
        let buffer = &mut self
            .timing_buffers
            .as_mut()
            .ok_or(TransferError::InvalidState)?[slot];
        let dest = buffer.as_mut_slice();
        let mut cached = [0; DRIVE_ROW_BYTES];
        for (wire, row) in input
            .as_chunks::<DRIVE_ROW_BYTES>()
            .0
            .iter()
            .zip(dest.as_chunks_mut::<EXPLICIT_ROW_BYTES>().0)
        {
            let wire = if cache_row {
                cached.copy_from_slice(black_box(wire));
                black_box(&cached)
            } else {
                black_box(wire)
            };
            expand_explicit(wire, row, lut);
        }
        black_box(&*dest);
        Ok(())
    }

    fn start_timing_block(&mut self, slot: usize) -> Result<u64, TransferError> {
        self.verify_stopped().map_err(TransferError::Stop)?;
        reset_stopped();
        #[cfg(feature = "transport-profile")]
        let mut stamps = [now_us(); 8];
        self.start_prepared_block(
            slot,
            |_| {},
            #[cfg(feature = "transport-profile")]
            &mut stamps,
        )
    }

    fn prepare_descriptor(&mut self, slot: usize) -> Result<usize, TransferError> {
        let buffer = &mut self
            .timing_buffers
            .as_mut()
            .ok_or(TransferError::InvalidState)?[slot];
        validate_descriptor(buffer.prepare().start as usize)
    }

    fn start_prepared_block(
        &mut self,
        slot: usize,
        before_tx: impl FnOnce(&mut crate::transport::Pins<'_>),
        #[cfg(feature = "transport-profile")] stamps: &mut [u64; 8],
    ) -> Result<u64, TransferError> {
        let descriptor = self.prepare_descriptor(slot)?;
        self.start_prepared_block_with_descriptor(
            slot,
            descriptor,
            before_tx,
            #[cfg(feature = "transport-profile")]
            stamps,
        )
    }

    fn start_prepared_block_with_descriptor(
        &mut self,
        slot: usize,
        descriptor: usize,
        before_tx: impl FnOnce(&mut crate::transport::Pins<'_>),
        #[cfg(feature = "transport-profile")] stamps: &mut [u64; 8],
    ) -> Result<u64, TransferError> {
        if slot >= 2 {
            return Err(TransferError::InvalidState);
        }
        let regs = I2S1::regs();
        let pending = regs.int_raw().read().bits();
        // SAFETY: exclusive I2S1/DMA owner, verified previous finite
        // completion, static HAL descriptor list, address checked above.
        // Match ordinary sender: observed W1C bits, bursts, no writeback.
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

        let start = now_us();
        #[cfg(feature = "transport-profile")]
        {
            stamps[3] = start;
        }
        self.dma_pending = true;
        fence(Ordering::SeqCst);
        regs.out_link().modify(|_, w| w.outlink_start().set_bit());
        wait_edge(
            start,
            ROW_TIMEOUT_US,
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
        Delay::new().delay_micros(1);
        before_tx(&mut self.pins);
        regs.conf().modify(|_, w| w.tx_start().set_bit());
        // Keep the existing guard against initially stale TX_IDLE.
        Delay::new().delay_micros(1);
        #[cfg(feature = "transport-profile")]
        {
            stamps[4] = now_us();
        }
        Ok(start)
    }

    fn finish_timing_block(
        &mut self,
        start: u64,
        #[cfg(feature = "transport-profile")] stamps: &mut [u64; 8],
    ) -> Result<(), TransferError> {
        let regs = I2S1::regs();
        // The deadline begins before OUTLINK_START and includes CPU
        // refill time, not just the wait after refill.
        wait_edge(
            start,
            ROW_TIMEOUT_US,
            now_us,
            || {
                let raw = regs.int_raw().read();
                completed(
                    raw.out_total_eof().bit_is_set(),
                    regs.state().read().tx_idle().bit_is_set(),
                    raw.out_dscr_err().bit_is_set(),
                )
            },
            || {},
        )
        .map_err(TransferError::Poll)?;
        #[cfg(feature = "transport-profile")]
        {
            stamps[5] = now_us();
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
            stamps[6] = now_us();
        }
        Ok(())
    }

    fn run_timing_dma(
        &mut self,
        compact: &[u8],
        buffers: [DmaTxBuf; 2],
    ) -> Result<DmaTimingReport, FailedTransfer> {
        let result = self.run_timing_dma_inner(compact, buffers);
        result.map_err(|primary| Failure {
            primary,
            stop: self.stop(),
        })
    }

    fn run_timing_dma_inner(
        &mut self,
        compact: &[u8],
        buffers: [DmaTxBuf; 2],
    ) -> Result<DmaTimingReport, TransferError> {
        let ready = self.state == TransferState::Ready
            && self.route == Routing::Detached
            && !self.dma_pending;
        // Terminal experiment; never restore the ordinary powered mode.
        self.state = TransferState::Faulted;
        if !ready || self.timing_buffers.is_some() {
            return Err(TransferError::InvalidState);
        }
        self.timing_buffers = Some(buffers);
        if compact.len() != COMPACT_BYTES {
            return Err(TransferError::TimingInput);
        }
        self.verify_stopped().map_err(TransferError::Stop)?;
        for buffer in self.timing_buffers.as_mut().expect("owned buffers") {
            if buffer.capacity() != TIMING_BLOCK_BYTES || buffer.len() != TIMING_BLOCK_BYTES {
                return Err(TransferError::TimingInput);
            }
            buffer
                .set_burst_config(BurstConfig::Enabled)
                .map_err(|_| TransferError::BurstConfiguration)?;
        }
        configure_detached_16bit()?;
        let regs = I2S1::regs();
        let mut report = DmaTimingReport {
            word_rate_mhz: if cfg!(feature = "explicit32-dma") {
                32
            } else {
                16
            },
            clkm_conf: regs.clkm_conf().read().bits(),
            sample_rate_conf: regs.sample_rate_conf().read().bits(),
            fifo_conf: regs.fifo_conf().read().bits(),
            conf2: regs.conf2().read().bits(),
            conf1: regs.conf1().read().bits(),
            ..Default::default()
        };
        report.bytes_per_trial = BLOCKS * TIMING_BLOCK_BYTES;
        let lut = black_box(EXPLICIT_LUT);
        let begin = now_us();
        report.prefilled = self.timing_trial(compact, &lut, Schedule::Prefilled, false, begin)?;
        report.sequential = self.timing_trial(compact, &lut, Schedule::Sequential, false, begin)?;
        report.overlap_direct =
            self.timing_trial(compact, &lut, Schedule::Overlap, false, begin)?;
        report.overlap_cached = self.timing_trial(compact, &lut, Schedule::Overlap, true, begin)?;
        Ok(report)
    }

    fn timing_trial(
        &mut self,
        compact: &[u8],
        lut: &[[u8; 4]; 256],
        schedule: Schedule,
        cache_row: bool,
        overall_start: u64,
    ) -> Result<DmaTimingTrial, TransferError> {
        let regs = I2S1::regs();
        let mut report = DmaTimingTrial::default();
        let mut active = None;
        let begin = now_us();
        ping_pong::run(BLOCKS, schedule, |event| {
            elapsed(overall_start, BENCH_TIMEOUT_US)?;
            match event {
                Event::Fill { block, slot } => {
                    // In addition to the pure schedule, check that the
                    // producer never writes the slot currently in flight.
                    if active.is_some_and(|(current, _)| current == slot)
                        || self.dma_pending != active.is_some()
                    {
                        return Err(TransferError::InvalidState);
                    }
                    let fill_start = now_us();
                    let offset = block * INPUT_BLOCK_BYTES;
                    self.fill_timing_block(
                        slot,
                        &compact[offset..offset + INPUT_BLOCK_BYTES],
                        lut,
                        cache_row,
                    )?;
                    let fill_us = elapsed(fill_start, ROW_TIMEOUT_US)?;
                    report.fill_count += 1;
                    if report.blocks == 0 && active.is_none() {
                        report.initial_fill_us += fill_us;
                    } else {
                        report.refill_total_us += fill_us;
                        report.max_refill_us = report.max_refill_us.max(fill_us);
                    }
                    if active.is_some() {
                        let raw = regs.int_raw().read();
                        if completed(
                            raw.out_total_eof().bit_is_set(),
                            regs.state().read().tx_idle().bit_is_set(),
                            raw.out_dscr_err().bit_is_set(),
                        )
                        .map_err(TransferError::Poll)?
                        {
                            report.dma_already_idle_after_refill += 1;
                        }
                    }
                }
                Event::Start { slot } => {
                    if active.is_some() || self.dma_pending {
                        return Err(TransferError::InvalidState);
                    }
                    let before = now_us();
                    active = Some((slot, self.start_timing_block(slot)?));
                    report.start_total_us += elapsed(before, ROW_TIMEOUT_US)?;
                }
                Event::Finish { slot } => {
                    let Some((current, start)) = active else {
                        return Err(TransferError::InvalidState);
                    };
                    if current != slot || !self.dma_pending {
                        return Err(TransferError::InvalidState);
                    }
                    let before = now_us();
                    #[cfg(feature = "transport-profile")]
                    let mut stamps = [now_us(); 8];
                    self.finish_timing_block(
                        start,
                        #[cfg(feature = "transport-profile")]
                        &mut stamps,
                    )?;
                    report.wait_total_us += elapsed(before, ROW_TIMEOUT_US)?;
                    report.max_transfer_and_refill_us = report
                        .max_transfer_and_refill_us
                        .max(elapsed(start, ROW_TIMEOUT_US)?);
                    active = None;
                    report.blocks += 1;
                }
            }
            Ok(())
        })?;
        if active.is_some() || self.dma_pending {
            return Err(TransferError::InvalidState);
        }
        self.verify_stopped().map_err(TransferError::Stop)?;
        report.total_us = elapsed(begin, BENCH_TIMEOUT_US)?;
        elapsed(overall_start, BENCH_TIMEOUT_US)?;
        Ok(report)
    }
}

impl ScanSlot<'_> {
    pub(crate) fn detached_timing_dma(
        &mut self,
        compact: &[u8],
        buffers: [DmaTxBuf; 2],
    ) -> Result<DmaTimingReport, ScanError> {
        self.active()?
            .run_timing_dma(compact, buffers)
            .map_err(ScanError::Transfer)
    }
}

#[cfg(feature = "native16-probe")]
impl crate::power::lifecycle::diagnostic::NativeScan for ScanSlot<'_> {
    type Storage = [DmaTxBuf; 2];

    fn stage_native(&mut self, storage: Self::Storage) -> Result<(), ScanError> {
        use crate::dma_timing::{NATIVE_ROW_BYTES, native_probe_row};
        if cfg!(feature = "explicit32-dma") {
            return Err(ScanError::Stage(TransferError::InvalidState));
        }
        let scan = self.active()?;
        if scan.state != TransferState::Ready
            || scan.route != Routing::Detached
            || scan.dma_pending
            || scan.timing_buffers.is_some()
        {
            return Err(ScanError::Stage(TransferError::InvalidState));
        }
        scan.state = TransferState::Faulted;
        scan.stop()
            .map_err(|e| ScanError::Stage(TransferError::Stop(e)))?;
        let buffer = &mut scan.timing_buffers.insert(storage)[0];
        if buffer.capacity() != TIMING_BLOCK_BYTES || buffer.len() != TIMING_BLOCK_BYTES {
            return Err(ScanError::Stage(TransferError::TimingInput));
        }
        buffer
            .set_burst_config(BurstConfig::Enabled)
            .map_err(|_| ScanError::Stage(TransferError::BurstConfiguration))?;
        let mut row = [0; NATIVE_ROW_BYTES];
        native_probe_row(&mut row);
        // Capacity checked above. This aligned row fits a single descriptor.
        buffer.fill(&row);
        if buffer.len() != NATIVE_ROW_BYTES {
            return Err(ScanError::Stage(TransferError::TimingInput));
        }
        configure_detached_16bit().map_err(ScanError::Stage)?;
        reset_stopped();
        scan.verify_stopped()
            .map_err(|e| ScanError::Stage(TransferError::Stop(e)))?;
        scan.state = TransferState::NativeStaged;
        Ok(())
    }

    fn native_row(&mut self, probe: &mut Self::Probe) -> Result<NativeCounts, ScanError> {
        use crate::power::lifecycle::diagnostic::DiagnosticScan;
        let scan = self.active()?;
        if scan.route != Routing::Detached
            || scan.dma_pending
            || scan.state != TransferState::NativeStaged
            || !scan
                .timing_buffers
                .as_ref()
                .is_some_and(|b| b[0].len() == crate::dma_timing::NATIVE_ROW_BYTES)
        {
            return Err(ScanError::Stage(TransferError::InvalidState));
        }
        scan.verify_stopped()
            .map_err(|e| ScanError::Stage(TransferError::Stop(e)))?;
        scan.state = TransferState::Faulted;
        self.attach_probe(probe)?;
        let scan = self.active()?;
        // Count from before routing through release, including unwanted
        // BCK edges introduced by connection or idle transitions.
        probe.begin_row();
        scan.route = Routing::Native;
        scan.pins.route_native();
        // No early returns while routed. SPH is entirely hardware driven.
        // Observe without pausing or clearing PCNT. Keep the CKV-to-TX
        // and idle-to-latch paths free of additional reads.
        let mut cl_before_tx = 0;
        #[cfg(feature = "transport-profile")]
        let mut stamps = [now_us(); 8];
        let result = scan
            .start_prepared_block(
                0,
                |pins| {
                    cl_before_tx = probe.clock_count();
                    pins.ckv.set_high()
                },
                #[cfg(feature = "transport-profile")]
                &mut stamps,
            )
            .and_then(|start| {
                scan.finish_timing_block(
                    start,
                    #[cfg(feature = "transport-profile")]
                    &mut stamps,
                )
            })
            .map(|()| scan.pins.latch_row())
            .map_err(|primary| {
                ScanError::Transfer(Failure {
                    primary,
                    stop: scan.stop(),
                })
            });
        let cl_after_latch = probe.clock_count();
        esp_hal::delay::Delay::new().delay_micros(2);
        let cl_after_settle = probe.clock_count();
        let mut release = crate::power::lifecycle::diagnostic::ClockRelease::default();
        scan.pins.detach_native(probe, &mut release);
        scan.route = Routing::Detached;
        let sample = probe.end_row(0, 0);
        scan.pins.release_native_clock(probe, &mut release);
        result.map(|()| NativeCounts {
            cl_before_tx,
            cl_after_settle,
            cl_after_latch,
            release,
            final_sample: sample,
        })
    }
}

#[cfg(feature = "native16-probe")]
impl crate::power::lifecycle::diagnostic::NativeSequenceScan for ScanSlot<'_> {
    type Storage = [DmaTxBuf; 2];

    fn stage_native_sequence(
        &mut self,
        storage: Self::Storage,
        plan: crate::power::lifecycle::diagnostic::NativeRowsPlan,
    ) -> Result<(), ScanError> {
        use crate::dma_timing::{NATIVE_ROW_BYTES, NativeRowPattern};
        use crate::power::lifecycle::diagnostic::NativeRowsPlan;
        if cfg!(feature = "explicit32-dma") {
            return Err(ScanError::Stage(TransferError::InvalidState));
        }
        let scan = self.active()?;
        if scan.state != TransferState::Ready
            || scan.route != Routing::Detached
            || scan.dma_pending
            || scan.timing_buffers.is_some()
        {
            return Err(ScanError::Stage(TransferError::InvalidState));
        }
        scan.state = TransferState::Faulted;
        scan.stop()
            .map_err(|e| ScanError::Stage(TransferError::Stop(e)))?;
        let buffers = scan.timing_buffers.insert(storage);
        if buffers
            .iter()
            .any(|buffer| buffer.capacity() < NATIVE_ROW_BYTES)
        {
            return Err(ScanError::Stage(TransferError::TimingInput));
        }
        for (slot, buffer) in buffers.iter_mut().enumerate() {
            buffer
                .set_burst_config(BurstConfig::Enabled)
                .map_err(|_| ScanError::Stage(TransferError::BurstConfiguration))?;
            let pattern = match plan {
                NativeRowsPlan::TwoAsymmetric if slot == 0 => NativeRowPattern::ProbeD0,
                NativeRowsPlan::TwoAsymmetric => NativeRowPattern::ProbeD1,
                NativeRowsPlan::ThirtyTwo => NativeRowPattern::ProbeMixed,
                NativeRowsPlan::UniformFrame => NativeRowPattern::UniformAA,
            };
            let mut row = [0; NATIVE_ROW_BYTES];
            pattern.write(&mut row);
            // Capacity checked above. This aligned row fits one descriptor.
            buffer.fill(&row);
            if buffer.len() != NATIVE_ROW_BYTES {
                return Err(ScanError::Stage(TransferError::TimingInput));
            }
        }
        configure_detached_16bit().map_err(ScanError::Stage)?;
        reset_stopped();
        scan.verify_stopped()
            .map_err(|e| ScanError::Stage(TransferError::Stop(e)))?;
        scan.native_descriptors = [None, None];
        #[cfg(feature = "transport-profile")]
        {
            scan.native_profile = crate::NativeSequenceProfile::default();
        }
        scan.state = TransferState::NativeStaged;
        Ok(())
    }

    fn native_begin(&mut self, probe: &mut Self::Probe) -> Result<(), ScanError> {
        use crate::power::lifecycle::diagnostic::DiagnosticScan;
        let scan = self.active()?;
        if scan.state != TransferState::NativeStaged
            || scan.route != Routing::Detached
            || scan.dma_pending
            || !scan.timing_buffers.as_ref().is_some_and(|buffers| {
                buffers
                    .iter()
                    .all(|buffer| buffer.len() == crate::dma_timing::NATIVE_ROW_BYTES)
            })
        {
            return Err(ScanError::Stage(TransferError::InvalidState));
        }
        scan.verify_stopped()
            .map_err(|e| ScanError::Stage(TransferError::Stop(e)))?;
        scan.state = TransferState::Faulted;
        self.attach_probe(probe)?;
        let scan = self.active()?;
        // Count from before routing so the first row also detects any
        // connection or idle-transition clock edges.
        probe.begin_row();
        scan.route = Routing::Native;
        scan.pins.route_native();
        scan.state = TransferState::NativeActive;
        Ok(())
    }

    fn native_step(
        &mut self,
        probe: &mut Self::Probe,
        step: crate::power::lifecycle::diagnostic::NativeStep,
        strategy: NativeRowsStrategy,
    ) -> Result<crate::power::lifecycle::diagnostic::TimingSample, ScanError> {
        let scan = self.active()?;
        if scan.route != Routing::Native
            || scan.state != TransferState::NativeActive
            || scan.dma_pending
            || step.slot >= 2
            || !scan.timing_buffers.as_ref().is_some_and(|buffers| {
                buffers[step.slot].len() == crate::dma_timing::NATIVE_ROW_BYTES
            })
        {
            return Err(ScanError::Stage(TransferError::InvalidState));
        }
        scan.state = TransferState::Faulted;
        #[cfg(feature = "transport-profile")]
        let mut stamps = [now_us(); 8];
        let result = (|| {
            scan.verify_stopped()
                .map_err(|e| ScanError::Stage(TransferError::Stop(e)))?;
            #[cfg(feature = "transport-profile")]
            {
                stamps[1] = now_us();
            }
            if step.index != 0 {
                // One finite transfer per row: stop BCK between rows so no
                // source clock is emitted during the CKV/LE latch guards.
                probe.begin_row();
                if !matches!(
                    strategy,
                    NativeRowsStrategy::SkipReset | NativeRowsStrategy::ReuseAndSkipReset
                ) {
                    reset_stopped();
                    scan.verify_stopped()
                        .map_err(|e| ScanError::Stage(TransferError::Stop(e)))?;
                }
            }
            #[cfg(feature = "transport-profile")]
            {
                stamps[2] = now_us();
            }
            let reuse = matches!(
                strategy,
                NativeRowsStrategy::ReuseDescriptor | NativeRowsStrategy::ReuseAndSkipReset
            );
            let descriptor = if reuse {
                if let Some(descriptor) = scan.native_descriptors[step.slot] {
                    validate_descriptor(descriptor).map_err(|primary| {
                        ScanError::Transfer(Failure {
                            primary,
                            stop: scan.stop(),
                        })
                    })?
                } else {
                    let descriptor = scan.prepare_descriptor(step.slot).map_err(|primary| {
                        ScanError::Transfer(Failure {
                            primary,
                            stop: scan.stop(),
                        })
                    })?;
                    scan.native_descriptors[step.slot] = Some(descriptor);
                    descriptor
                }
            } else {
                scan.prepare_descriptor(step.slot).map_err(|primary| {
                    ScanError::Transfer(Failure {
                        primary,
                        stop: scan.stop(),
                    })
                })?
            };
            scan.start_prepared_block_with_descriptor(
                step.slot,
                descriptor,
                |pins| pins.ckv.set_high(),
                #[cfg(feature = "transport-profile")]
                &mut stamps,
            )
            .and_then(|start| {
                scan.finish_timing_block(
                    start,
                    #[cfg(feature = "transport-profile")]
                    &mut stamps,
                )
            })
            .map(|()| {
                scan.pins.latch_row();
                #[cfg(feature = "transport-profile")]
                {
                    stamps[7] = now_us();
                }
            })
            .map_err(|primary| {
                ScanError::Transfer(Failure {
                    primary,
                    stop: scan.stop(),
                })
            })
        })();
        // Always pause counters before returning or cleanup detaches pads.
        let sample = probe.end_row(0, 0);
        #[cfg(feature = "transport-profile")]
        if result.is_ok() {
            scan.native_profile.record_row(stamps);
        }
        result?;
        scan.state = TransferState::NativeActive;
        Ok(sample)
    }

    fn native_finish(
        &mut self,
        probe: &mut Self::Probe,
    ) -> Result<crate::power::lifecycle::diagnostic::ClockRelease, ScanError> {
        let scan = self.active()?;
        if scan.route != Routing::Native
            || scan.state != TransferState::NativeActive
            || scan.dma_pending
        {
            return Err(ScanError::Stage(TransferError::InvalidState));
        }
        scan.verify_stopped()
            .map_err(|e| ScanError::Stage(TransferError::Stop(e)))?;
        scan.state = TransferState::Faulted;
        let mut release = crate::power::lifecycle::diagnostic::ClockRelease::default();
        scan.pins.detach_native(probe, &mut release);
        scan.route = Routing::Detached;
        scan.pins.release_native_clock(probe, &mut release);
        Ok(release)
    }

    #[cfg(feature = "transport-profile")]
    fn native_profile(&self) -> crate::NativeSequenceProfile {
        self.active
            .as_ref()
            .map(|scan| scan.native_profile)
            .unwrap_or_default()
    }
}
