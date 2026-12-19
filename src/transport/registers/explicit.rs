// SPDX-License-Identifier: Apache-2.0

//! Terminal detached finite-chain experiment. No panel GPIO operations.

use super::{FailedTransfer, TransferError, now_us, request_link_stop, reset_stopped_with};
use crate::{
    EncoderTrial, ExplicitFrameReport, Frame, FrameTrial, ROW_BYTES,
    dma_poll::{PollError, completed, wait, wait_edge},
    explicit_frame::{
        FusedPhase, Plan, ROW_STREAM_BYTES, STAGED_BYTES, STREAM_BYTES, clock_matches,
        encode_drive, encode_drive_active, initialize_tail,
    },
    row_attempt::{Failure, TransferState},
    transport::{DetachedScan, StreamRequest},
    waveform::{DRIVE_ROW_BYTES, GrayPhase, PHASES},
};
use core::{
    hint::black_box,
    sync::atomic::{AtomicU32, Ordering, fence},
};
use esp_hal::{
    delay::Delay, dma::DmaDescriptor, dma_buffers_chunk_size, dma_descriptors_chunk_size,
    peripherals::I2S1,
};

#[cfg(feature = "explicit-input-controls")]
use crate::explicit_frame::word::{WordKernel, WordTables};

mod stream;
#[cfg(feature = "explicit-uniform-logic")]
mod uniform;

/// Non-atomic diagnostic samples. Never a completion/ownership predicate.
#[cfg(feature = "explicit-input-controls")]
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(crate) struct CycleStatus {
    raw: u32,
    state: u32,
    conf: u32,
    current: u32,
    eof_address: u32,
}
#[cfg(feature = "explicit-input-controls")]
impl CycleStatus {
    fn capture(raw: u32, state: u32) -> Self {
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

/// Nominal 1 us synchronous guard for the detached cycle's explicit path.
fn delay_one_microsecond() {
    let cycles = (esp_hal::clock::cpu_clock().as_hz() / 1_000_000).max(1);
    esp_hal::xtensa_lx::timer::delay(cycles);
}

fn reset_stopped() {
    reset_stopped_with(|| Delay::new().delay_micros(1));
}

fn reset_stopped_cycles() {
    reset_stopped_with(delay_one_microsecond);
}

const CHAIN_TIMEOUT_US: u64 = 50_000;
// HAL macro allocations are singleton static internal memory. A terminal
// attempt never returns a reference, even if stop cannot be established.
// Singleton static-storage claim. Detached experiments and uniform sessions
// keep the one-shot claim; the powered optical session keeps the claim once
// acquired and reuses its persistent storage across sessions only after
// verified stop/detach and shutdown.
static CLAIMED: AtomicU32 = AtomicU32::new(0);
// One-shot diagnostic report storage; CLAIMED guarantees no second write
// while a returned reference exists.
static mut REPORT: core::mem::MaybeUninit<ExplicitFrameReport> = core::mem::MaybeUninit::uninit();

fn store_report(report: ExplicitFrameReport) -> &'static ExplicitFrameReport {
    // SAFETY: explicit_inner acquires CLAIMED before calling this function
    // and never releases it, so this is the only initialization and the
    // report is immutable after the returned reference escapes.
    unsafe {
        let slot = &mut *core::ptr::addr_of_mut!(REPORT);
        slot.write(report);
        &*core::ptr::addr_of!(REPORT).cast::<ExplicitFrameReport>()
    }
}

fn configure() -> Result<(), TransferError> {
    let regs = I2S1::regs();
    if !clock_matches(regs.clkm_conf().read().bits())
        || regs.conf().read().tx_start().bit_is_set()
        || regs.conf().read().rx_start().bit_is_set()
    {
        return Err(TransferError::ExplicitProfile);
    }
    // Explicit 16-bit LCD profile, same local fields as the measured
    // detached profile except CONF1 clears TX_STOP_EN for finite chains
    // (see EXPLICIT_CONF1 and docs/uniform-logic-qualification.md).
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

#[derive(Clone, Copy)]
enum EncoderMode {
    TwoStage,
    FusedDirect,
    FusedCached,
    #[cfg(feature = "explicit-input-controls")]
    Words(WordKernel),
}

impl EncoderMode {
    const ALL: [Self; 3] = [Self::TwoStage, Self::FusedDirect, Self::FusedCached];
}

#[inline(always)]
fn fill_cached(
    phase: &FusedPhase,
    source: &[u8; ROW_BYTES],
    cache: &mut [u8; ROW_BYTES],
    dest: &mut [u8; ROW_STREAM_BYTES],
) {
    cache.copy_from_slice(source);
    phase.fill_active(black_box(&*cache), dest);
}

// CPU-only, same PSRAM image, phase order and internal DMA destination.
// Time LUT setup and row conversion, not the independent validation pass.
// Rotate modes across three trials to reduce order/cache-warmth bias.
#[inline(never)]
fn benchmark_encoder(
    frame: Frame<'_>,
    rows: &mut [u8],
    #[cfg(feature = "explicit-input-controls")] kernel: Option<WordKernel>,
) -> Result<([EncoderTrial; 3], u64), TransferError> {
    let source = frame.as_bytes().as_chunks::<ROW_BYTES>().0;
    let (first, rest) = rows.split_at_mut(ROW_STREAM_BYTES);
    let first: &mut [u8; ROW_STREAM_BYTES] = first
        .try_into()
        .map_err(|_| TransferError::ExplicitStorage)?;
    let second: &mut [u8; ROW_STREAM_BYTES] = rest
        .try_into()
        .map_err(|_| TransferError::ExplicitStorage)?;
    let mut logical = [0; DRIVE_ROW_BYTES];
    let mut cache = [0; ROW_BYTES];
    let mut trials = [EncoderTrial::default(); 3];
    #[cfg(feature = "explicit-input-controls")]
    static mut TABLES: WordTables = WordTables::EMPTY;
    // SAFETY: explicit_inner permanently claims this one-shot path; only
    // PRO initializes and reads this table, and no worker runs here.
    #[cfg(feature = "explicit-input-controls")]
    let tables = unsafe { &mut *core::ptr::addr_of_mut!(TABLES) };
    #[cfg(feature = "explicit-input-controls")]
    let modes = kernel.map(|k| {
        [
            EncoderMode::TwoStage,
            EncoderMode::FusedDirect,
            EncoderMode::FusedCached,
            EncoderMode::Words(k),
        ]
    });
    #[cfg(feature = "explicit-input-controls")]
    let order = modes.as_ref().map_or(&EncoderMode::ALL[..], |m| &m[..]);
    #[cfg(not(feature = "explicit-input-controls"))]
    let order = &EncoderMode::ALL;

    for (trial_index, trial) in trials.iter_mut().enumerate() {
        for offset in 0..order.len() {
            let mode = order[(trial_index + offset) % order.len()];
            initialize_tail(first);
            let start = now_us();
            for index in 0..PHASES - 1 {
                match mode {
                    #[cfg(feature = "explicit-input-controls")]
                    EncoderMode::Words(kernel) => {
                        let phase =
                            FusedPhase::new(index).ok_or(TransferError::ExplicitEncoding)?;
                        if kernel.positioned() {
                            tables.prepare(&phase);
                        }
                        for row in source {
                            kernel
                                .fill(&phase, tables, black_box(row), first)
                                .ok_or(TransferError::ExplicitStorage)?;
                            black_box(&*first);
                        }
                    }
                    EncoderMode::TwoStage => {
                        let phase = GrayPhase::new(index).ok_or(TransferError::ExplicitEncoding)?;
                        for row in source {
                            phase.encode(black_box(row), &mut logical);
                            encode_drive_active(&logical, first);
                            black_box(&*first);
                        }
                    }
                    EncoderMode::FusedDirect => {
                        let phase =
                            FusedPhase::new(index).ok_or(TransferError::ExplicitEncoding)?;
                        for row in source {
                            phase.fill_active(black_box(row), first);
                            black_box(&*first);
                        }
                    }
                    EncoderMode::FusedCached => {
                        let phase =
                            FusedPhase::new(index).ok_or(TransferError::ExplicitEncoding)?;
                        for row in source {
                            fill_cached(&phase, black_box(row), &mut cache, first);
                            black_box(&*first);
                        }
                    }
                }
            }
            let us = now_us()
                .checked_sub(start)
                .ok_or(TransferError::Poll(PollError::ClockRegressed))?;
            match mode {
                #[cfg(feature = "explicit-input-controls")]
                EncoderMode::Words(_) => trial.word_us = Some(us),
                EncoderMode::TwoStage => trial.two_stage_us = us,
                EncoderMode::FusedDirect => trial.fused_direct_us = us,
                EncoderMode::FusedCached => trial.fused_cached_us = us,
            }
        }
    }

    // Validate every row and all variable phases against the original
    // scalar full-row reference. The same kernels are timed above.
    initialize_tail(first);
    let start = now_us();
    for index in 0..PHASES - 1 {
        let phase = FusedPhase::new(index).ok_or(TransferError::ExplicitEncoding)?;
        let reference = GrayPhase::new(index).ok_or(TransferError::ExplicitEncoding)?;
        #[cfg(feature = "explicit-input-controls")]
        if let Some(kernel) = kernel {
            if kernel.positioned() {
                tables.prepare(&phase);
            }
            // Exercise every Gray4 quad on device, independently of chart
            // coverage. Reuse the cached encoder's scratch before timing DMA.
            for base in (0..=u16::MAX as usize).step_by(DRIVE_ROW_BYTES) {
                for (i, pair) in cache.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                    *pair = ((base + i) as u16).to_be_bytes();
                }
                reference.encode(&cache, &mut logical);
                encode_drive(&logical, second);
                first[..DRIVE_ROW_BYTES * 4].fill(0xff);
                kernel
                    .fill(&phase, tables, &cache, first)
                    .ok_or(TransferError::ExplicitStorage)?;
                if first != second {
                    return Err(TransferError::ExplicitEncoding);
                }
            }
        }
        for row in source {
            reference.encode(row, &mut logical);
            encode_drive(&logical, second);
            encode_drive_active(&logical, first);
            if first != second {
                return Err(TransferError::ExplicitEncoding);
            }
            phase.fill_active(row, first);
            if first != second {
                return Err(TransferError::ExplicitEncoding);
            }
            #[cfg(feature = "explicit-input-controls")]
            if let Some(kernel) = kernel {
                // Invert the previous correct active bytes so a skipped
                // store cannot pass by inheriting the direct encoder output.
                for b in &mut first[..DRIVE_ROW_BYTES * 4] {
                    *b = !*b;
                }
                kernel
                    .fill(&phase, tables, row, first)
                    .ok_or(TransferError::ExplicitStorage)?;
                if first != second {
                    return Err(TransferError::ExplicitEncoding);
                }
            }
            fill_cached(&phase, row, &mut cache, first);
            if first != second {
                return Err(TransferError::ExplicitEncoding);
            }
        }
    }
    let validation_us = now_us()
        .checked_sub(start)
        .ok_or(TransferError::Poll(PollError::ClockRegressed))?;
    Ok((trials, validation_us))
}

impl DetachedScan<'_> {
    pub(in crate::transport) fn detached_explicit_frames(
        &mut self,
        frame: Frame<'static>,
        stream: Option<StreamRequest<'_, '_>>,
        boundary: impl FnMut() -> bool,
    ) -> Result<&'static ExplicitFrameReport, FailedTransfer> {
        let result = self.explicit_inner(frame, stream, boundary);
        result.map_err(|primary| Failure {
            primary,
            stop: self.stop(),
        })
    }

    fn explicit_inner(
        &mut self,
        frame: Frame<'static>,
        stream: Option<StreamRequest<'_, '_>>,
        boundary: impl FnMut() -> bool,
    ) -> Result<&'static ExplicitFrameReport, TransferError> {
        if self.state != TransferState::Ready
            || self.routed
            || self.explicit_routed
            || self.dma_pending
        {
            return Err(TransferError::InvalidState);
        }
        self.state = TransferState::Faulted;
        self.verify_stopped().map_err(TransferError::Stop)?;
        if CLAIMED.swap(1, Ordering::AcqRel) != 0 {
            return Err(TransferError::ExplicitStorage);
        }
        #[cfg(not(feature = "explicit-input-controls"))]
        let _ = boundary;
        let (arena, descriptors) = claim_storage();
        #[cfg(feature = "explicit-input-controls")]
        if let Some(
            mode @ (crate::StreamInput::DetachedCycle | crate::StreamInput::DetachedPrefill),
        ) = stream.as_ref().map(|s| s.input)
        {
            if !cfg!(feature = "explicit-normal-control") {
                return Err(TransferError::InvalidState);
            }
            configure()?;
            let regs = I2S1::regs();
            return Ok(store_report(ExplicitFrameReport {
                trials: Default::default(),
                fused_rows: 0,
                fused_encode_us: 0,
                encoder_trials: Default::default(),
                reference_validation_us: 0,
                clkm_conf: regs.clkm_conf().read().bits(),
                sample_rate_conf: regs.sample_rate_conf().read().bits(),
                fifo_conf: regs.fifo_conf().read().bits(),
                image_stream: None,
                stream: None,
                cycle: Some(self.detached_cycle(
                    frame,
                    arena,
                    descriptors,
                    boundary,
                    mode == crate::StreamInput::DetachedPrefill,
                )?),
            }));
        }
        let rows = &mut arena[..STAGED_BYTES];
        #[cfg(feature = "explicit-input-controls")]
        let kernel = stream.as_ref().and_then(|request| match request.input {
            crate::StreamInput::Words(kernel) => Some(kernel),
            _ => None,
        });
        let (encoder_trials, reference_validation_us) = benchmark_encoder(
            frame,
            rows,
            #[cfg(feature = "explicit-input-controls")]
            kernel,
        )?;
        configure()?;
        let regs = I2S1::regs();
        let mut report = ExplicitFrameReport {
            trials: [FrameTrial::default(); 3],
            fused_rows: (PHASES - 1) * crate::HEIGHT,
            fused_encode_us: encoder_trials[0].fused_direct_us,
            encoder_trials,
            reference_validation_us,
            clkm_conf: regs.clkm_conf().read().bits(),
            sample_rate_conf: regs.sample_rate_conf().read().bits(),
            fifo_conf: regs.fifo_conf().read().bits(),
            #[cfg(feature = "explicit-input-controls")]
            image_stream: None,
            #[cfg(feature = "explicit-input-controls")]
            cycle: None,
            stream: None,
        };
        for (index, plan) in Plan::ALL.into_iter().enumerate() {
            // Previous transfer has independently drained; on any error
            // this method exits permanently without touching static storage.
            let prepare_start = now_us();
            self.verify_stopped().map_err(TransferError::Stop)?;
            reset_stopped();
            let row_slots = rows.as_chunks_mut::<ROW_STREAM_BYTES>().0;
            let mut logical = [0xaa; DRIVE_ROW_BYTES];
            if plan == Plan::Asymmetric {
                logical.fill(0);
                logical[16..112].fill(0x55);
            }
            encode_drive(&logical, &mut row_slots[0]);
            logical.fill(0);
            logical[128..288].fill(0xaa);
            encode_drive(&logical, &mut row_slots[1]);
            let descriptor = prepare(plan, rows, descriptors)?;
            let prepare_us = now_us()
                .checked_sub(prepare_start)
                .ok_or(TransferError::Poll(PollError::ClockRegressed))?;
            let elapsed_us = self.execute_chain(descriptor)?;
            report.trials[index] = FrameTrial {
                rows: plan.rows(),
                bytes: plan.rows() * ROW_STREAM_BYTES,
                prepare_us,
                elapsed_us,
            };
        }
        if let Some(request) = stream {
            #[cfg(feature = "explicit-input-controls")]
            {
                let image = match request.input {
                    crate::StreamInput::WordsImage(kernel) => Some((kernel, false)),
                    crate::StreamInput::WordsImagePaced(kernel) => Some((kernel, true)),
                    _ => None,
                };
                if let Some((kernel, paced)) = image {
                    let cadence = if paced {
                        Some(
                            crate::explicit_frame::cadence::ImageCadence::new(
                                crate::explicit_frame::cadence::PROVISIONAL_IMAGE_EXTRA_PAIRS,
                            )
                            .ok_or(TransferError::ExplicitStorage)?,
                        )
                    } else {
                        None
                    };
                    report.image_stream = Some(self.stream_image_matrix(
                        frame,
                        kernel,
                        arena,
                        descriptors,
                        cadence,
                    )?);
                } else {
                    report.stream = Some(self.stream_matrix(frame, request, arena, descriptors)?);
                }
            }
            #[cfg(not(feature = "explicit-input-controls"))]
            {
                report.stream = Some(self.stream_matrix(frame, request, arena, descriptors)?);
            }
        }
        Ok(store_report(report))
    }

    fn execute_chain(&mut self, descriptor: usize) -> Result<u64, TransferError> {
        let start = self.start_chain(descriptor)?.start;
        self.finish_chain(start)
    }

    fn start_chain(&mut self, descriptor: usize) -> Result<ChainStart, TransferError> {
        self.start_checked(descriptor, |_| Ok(()))
    }

    fn start_checked(
        &mut self,
        descriptor: usize,
        check: impl FnOnce(u64) -> Result<(), TransferError>,
    ) -> Result<ChainStart, TransferError> {
        self.start_checked_with(
            descriptor,
            || Ok(now_us()),
            check,
            || Delay::new().delay_micros(1),
        )
    }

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
        let fifo_ready_us = elapsed_u32(start)?;
        delay_one_us();
        regs.conf().modify(|_, w| w.tx_start().set_bit());
        let tx_started_us = elapsed_u32(start)?;
        delay_one_us();
        Ok(ChainStart {
            start,
            fifo_ready_us,
            tx_started_us,
        })
    }

    fn finish_chain(&mut self, start: u64) -> Result<u64, TransferError> {
        self.finish_chain_observed(start, |_| {})
            .map(|(_, chain_us)| chain_us)
    }

    fn finish_chain_observed(
        &mut self,
        start: u64,
        observe: impl FnMut(Option<u64>),
    ) -> Result<(u64, u64), TransferError> {
        let regs = I2S1::regs();
        let observe = core::cell::RefCell::new(observe);
        wait_edge(
            start,
            CHAIN_TIMEOUT_US,
            || {
                let now = now_us();
                observe.borrow_mut()(Some(now.saturating_sub(start)));
                now
            },
            || {
                observe.borrow_mut()(None);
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
        let complete_us = now_us()
            .checked_sub(start)
            .ok_or(TransferError::Poll(PollError::ClockRegressed))?;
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

/// CPU-observed startup stages of one finite chain. Diagnostics only.
pub(super) struct ChainStart {
    pub(super) start: u64,
    pub(super) fifo_ready_us: u32,
    pub(super) tx_started_us: u32,
}

fn elapsed_u32(start: u64) -> Result<u32, TransferError> {
    let us = now_us()
        .checked_sub(start)
        .ok_or(TransferError::Poll(PollError::ClockRegressed))?;
    Ok(us.min(u64::from(u32::MAX)) as u32)
}
