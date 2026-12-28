// SPDX-License-Identifier: Apache-2.0

//! Powered explicit 16-bit frame engine.
//!
//! Uses the validated finite-chain transport and deterministic cadence while
//! adding only the minimum integration needed for the panel: a known I2S idle
//! word, checked CKV GPIO/I2S handover around vertical start, and the shared
//! 58-frame refresh plan. Bias/OE/SPV/PMIC checks remain owned by the power
//! lifecycle.

use super::super::{
    CLAIMED, CycleStatus, TransferError, claim_storage, configure, delay_one_microsecond, in_dram,
    now_us, prepare, reset_stopped_cycles,
};
#[cfg(feature = "diagnostics")]
use super::{FillProfile, cycle_count, fill_profiled};
use super::{Slot, elapsed, fill, optical_timing, prepare_optical_timing};
#[cfg(feature = "compact-native16")]
use super::{optical_timing_cadence, prepare_optical_timing_cadence};
#[cfg(feature = "diagnostics")]
use crate::explicit_frame::{PRODUCER_BLOCKS, ProducerProfileSample};
use crate::{
    Frame, HEIGHT, ROW_BYTES,
    dma_poll::PollError,
    explicit_frame::{
        FusedPhase, PadBlockCounts, Plan, ROW_STREAM_BYTES, STAGED_BYTES,
        cadence::{
            BLOCK_ROWS, LaunchWait, ProgressWatch, TimingFault, UNIFORM_US, completion,
            completion_with_budget,
            launch_offsets, launch_wait, paced_count, spin_result,
        },
        encode_drive, initialize_tail, row_pad_counts,
        word::{WordKernel, WordTables},
    },
    power::lifecycle::optical::{ExplicitOpticalScan, LogicPadProbe},
    refresh_plan::FrameStep,
    timing::Step,
    transport::{DetachedScan, OpticalStorage, ScanError, ScanSlot},
    waveform::DRIVE_ROW_BYTES,
};
use core::{
    mem::size_of,
    sync::atomic::{Ordering, fence},
};
use esp_hal::{delay::Delay, dma::DmaDescriptor, peripherals::I2S1};

const HALF: usize = BLOCK_ROWS / 2 * ROW_STREAM_BYTES;
const SLOTS_BYTES: usize = 4 * HALF;
const _: () = assert!(HEIGHT.is_multiple_of(BLOCK_ROWS) && BLOCK_ROWS.is_multiple_of(2));

#[repr(align(4))]
struct ExpectedRow([u8; ROW_STREAM_BYTES]);

#[cfg_attr(target_arch = "xtensa", esp_hal::ram)]
fn wait_launch_target(first: u64, target: u64) -> Result<u64, (TimingFault, u64)> {
    let now = now_us();
    let since = now.checked_sub(first).ok_or((TimingFault::Clock, 0))?;
    if launch_wait(since, target).map_err(|why| (why, since))? == LaunchWait::Ready {
        return Ok(now);
    }
    for _ in 0..100_000 {
        let now = now_us();
        let since = now.checked_sub(first).ok_or((TimingFault::Clock, 0))?;
        if since >= target {
            spin_result(since, target).map_err(|why| (why, since))?;
            return Ok(now);
        }
        core::hint::spin_loop();
    }
    let actual = now_us().checked_sub(first).ok_or((TimingFault::Clock, 0))?;
    Err((TimingFault::Handoff, actual))
}

#[repr(align(4))]
struct IdleWord([u8; 4]);
// All pre-roll/idle transfers repeat the same 16-bit sample so the parallel
// pins hold a single known level regardless of how many words remain buffered.
static mut IDLE_WORD: IdleWord = IdleWord([0; 4]);
static mut OPTICAL_TABLES: WordTables = WordTables::EMPTY;

fn explicit(error: TransferError) -> ScanError {
    ScanError::Explicit(error)
}

fn invalid() -> ScanError {
    explicit(TransferError::InvalidState)
}

fn stopped(error: crate::transport::registers::StopFailure) -> ScanError {
    explicit(TransferError::Stop(error))
}

fn storage_ptrs(scan: &DetachedScan<'_>) -> Result<(usize, usize, usize, usize), TransferError> {
    let storage = scan
        .optical_storage
        .as_ref()
        .filter(|_| scan.optical_session_active)
        .ok_or(TransferError::InvalidState)?;
    Ok((
        storage.arena as usize,
        storage.arena_len,
        storage.descriptors as usize,
        storage.descriptor_count,
    ))
}

fn write_idle_word(word: u16) -> *mut u8 {
    let bytes = word.to_le_bytes();
    // SAFETY: the singleton CLAIMED guard makes this static exclusive to the
    // powered explicit session. The CPU writes before start_checked_with's
    // release fence and no DMA reads it until OUTLINK_START.
    let ptr = unsafe { core::ptr::addr_of_mut!(IDLE_WORD.0) as *mut u8 };
    unsafe {
        core::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, 2);
        core::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr.add(2), 2);
    }
    fence(Ordering::SeqCst);
    ptr
}

impl DetachedScan<'_> {
    fn optical_configure_scan(&mut self) -> Result<(), ScanError> {
        if self.state != crate::transport::TransferState::Ready
            || self.explicit_routed
            || self.dma_pending
        {
            return Err(invalid());
        }
        configure().map_err(explicit)
    }

    fn optical_route_idle_scan(&mut self) -> Result<(), ScanError> {
        self.route_explicit_idle().map_err(ScanError::Route)
    }

    fn current_timing(&self) -> (*mut u8, usize) {
        #[cfg(feature = "compact-native16")]
        if let Some(cadence) = self.explicit_cadence {
            return optical_timing_cadence(cadence);
        }
        optical_timing(self.schedule)
    }

    fn image_block_us(&self) -> u64 {
        #[cfg(feature = "compact-native16")]
        {
            self.explicit_block_us
        }
        #[cfg(not(feature = "compact-native16"))]
        {
            self.schedule.block_us
        }
    }

    fn image_slot_us(&self) -> u64 {
        #[cfg(feature = "compact-native16")]
        {
            self.explicit_slot_us
        }
        #[cfg(not(feature = "compact-native16"))]
        {
            self.schedule.slot_us
        }
    }

    #[cfg(feature = "compact-native16")]
    fn optical_begin_session_cadence_scan(
        &mut self,
        cadence: crate::explicit_frame::cadence::ImageCadence,
    ) -> Result<(), ScanError> {
        self.optical_begin_session_common(Some(cadence))
    }

    fn optical_begin_session_common(
        &mut self,
        cadence: Option<crate::explicit_frame::cadence::ImageCadence>,
    ) -> Result<(), ScanError> {
        if self.state != crate::transport::TransferState::Ready
            || !self.explicit_routed
            || self.dma_pending
            || self.optical_session_active
            || self.ckv_direct
        {
            return Err(invalid());
        }
        self.state = crate::transport::TransferState::Faulted;
        if self.optical_storage.is_none() {
            if CLAIMED.swap(1, Ordering::AcqRel) != 0 {
                return Err(explicit(TransferError::ExplicitStorage));
            }
            let (arena, descriptors) = claim_storage();
            self.optical_storage = Some(OpticalStorage {
                arena: arena.as_mut_ptr(),
                arena_len: arena.len(),
                descriptors: descriptors.as_mut_ptr(),
                descriptor_count: descriptors.len(),
            });
        } else if CLAIMED.load(Ordering::Acquire) != 1 {
            return Err(explicit(TransferError::ExplicitStorage));
        }
        let (arena_len, descriptor_count) = self
            .optical_storage
            .as_ref()
            .map(|s| (s.arena_len, s.descriptor_count))
            .ok_or_else(|| explicit(TransferError::ExplicitStorage))?;
        if arena_len < SLOTS_BYTES || descriptor_count < HEIGHT {
            return Err(explicit(TransferError::ExplicitStorage));
        }
        #[cfg(feature = "compact-native16")]
        if let Some(cadence) = cadence {
            prepare_optical_timing_cadence(cadence)
                .ok_or(explicit(TransferError::ExplicitStorage))?;
            let block_us = cadence
                .frame_nanos(BLOCK_ROWS)
                .ok_or(explicit(TransferError::ExplicitStorage))?
                / 1000;
            self.explicit_cadence = Some(cadence);
            self.explicit_block_us = block_us;
            self.explicit_slot_us =
                block_us.saturating_add(crate::explicit_frame::cadence::REDUCED_SLOT_GAP_US);
        } else {
            prepare_optical_timing(self.schedule)
                .ok_or(explicit(TransferError::ExplicitStorage))?;
            self.explicit_cadence = None;
            self.explicit_block_us = self.schedule.block_us;
            self.explicit_slot_us = self.schedule.slot_us;
        }
        #[cfg(not(feature = "compact-native16"))]
        {
            let _ = cadence;
            prepare_optical_timing(self.schedule)
                .ok_or(explicit(TransferError::ExplicitStorage))?;
        }
        self.verify_stopped().map_err(stopped)?;
        reset_stopped_cycles();
        self.optical_session_active = true;
        self.run_idle_word(0x0100)?;
        self.state = crate::transport::TransferState::Ready;
        Ok(())
    }

    fn optical_begin_session_scan(&mut self) -> Result<(), ScanError> {
        self.optical_begin_session_common(None)
    }

    fn run_idle_word(&mut self, word: u16) -> Result<(), ScanError> {
        let (_, _, descriptor_base, descriptor_count) = storage_ptrs(self).map_err(explicit)?;
        if descriptor_count == 0 || !in_dram(descriptor_base, size_of::<DmaDescriptor>()) {
            return Err(explicit(TransferError::ExplicitStorage));
        }
        let word_ptr = write_idle_word(word);
        if !in_dram(word_ptr as usize, 4) {
            return Err(explicit(TransferError::ExplicitStorage));
        }
        // SAFETY: CLAIMED storage is exclusive to this session; the slice is
        // local and dropped before any other storage use. The descriptor
        // covers only the four-byte immutable idle word until verified stop.
        let descriptors = unsafe {
            core::slice::from_raw_parts_mut(descriptor_base as *mut DmaDescriptor, descriptor_count)
        };
        let base = descriptors.as_mut_ptr();
        let desc = descriptors
            .first_mut()
            .ok_or(explicit(TransferError::ExplicitStorage))?;
        *desc = DmaDescriptor::EMPTY;
        desc.set_size(4);
        desc.set_length(4);
        desc.buffer = word_ptr;
        desc.next = core::ptr::null_mut();
        desc.reset_for_tx(true);
        if desc.buffer.cast_const() != word_ptr
            || !desc.next.is_null()
            || desc.size() != 4
            || desc.len() != 4
            || desc.owner() != esp_hal::dma::Owner::Dma
            || !desc.flags.suc_eof()
        {
            return Err(explicit(TransferError::ExplicitStorage));
        }
        let descriptor = base as usize;
        let launch = self
            .start_checked_with(
                descriptor,
                || Ok(now_us()),
                |_| Ok(()),
                delay_one_microsecond,
            )
            .map_err(explicit)?;
        let _ = self
            .finish_chain_observed(launch.start, None, 0, 0, &mut || false)
            .map_err(explicit)?;
        let observed = I2S1::regs().out_eof_des_addr().read().bits();
        if observed != descriptor as u32 {
            return Err(explicit(TransferError::EofDescriptor {
                expected: descriptor as u32,
                observed,
            }));
        }
        Ok(())
    }

    fn optical_begin_frame_scan(&mut self) -> Result<(), ScanError> {
        if self.state != crate::transport::TransferState::Ready
            || !self.explicit_routed
            || self.dma_pending
            || !self.optical_session_active
            || self.ckv_direct
        {
            return Err(invalid());
        }
        self.state = crate::transport::TransferState::Faulted;
        self.verify_stopped().map_err(stopped)?;
        self.pins
            .explicit_ckv_to_gpio_low()
            .map_err(ScanError::Route)?;
        self.ckv_direct = true;
        reset_stopped_cycles();
        self.run_idle_word(0x0500)?;
        Ok(())
    }

    fn optical_prepare_frame_scan(
        &mut self,
        frame: Frame<'_>,
        step: FrameStep,
    ) -> Result<(), ScanError> {
        if !self.explicit_routed || !self.ckv_direct || !self.optical_session_active {
            return Err(invalid());
        }
        self.verify_stopped().map_err(stopped)?;
        let (arena_base, arena_len, descriptor_base, descriptor_count) =
            storage_ptrs(self).map_err(explicit)?;
        if arena_len < SLOTS_BYTES || descriptor_count < HEIGHT {
            return Err(explicit(TransferError::ExplicitStorage));
        }
        // SAFETY: CLAIMED storage is exclusive to this session; the slices
        // are short-lived and dropped before the next session operation.
        let arena = unsafe { core::slice::from_raw_parts_mut(arena_base as *mut u8, arena_len) };
        let descriptors = unsafe {
            core::slice::from_raw_parts_mut(descriptor_base as *mut DmaDescriptor, descriptor_count)
        };
        let (a, rest) = arena.split_at_mut(2 * HALF);
        let (b, _) = rest.split_at_mut(2 * HALF);
        let (al, ar) = a.split_at_mut(HALF);
        let (bl, br) = b.split_at_mut(HALF);
        let mut slots = [Slot::new(al, ar), Slot::new(bl, br)];
        match step {
            FrameStep::Uniform(byte) => {
                let row = slots[0]
                    .left
                    .first_chunk_mut::<ROW_STREAM_BYTES>()
                    .ok_or(explicit(TransferError::ExplicitStorage))?;
                encode_drive(&[byte; DRIVE_ROW_BYTES], row);
                prepare(
                    Plan::Uniform720,
                    &mut slots[0].left[..STAGED_BYTES],
                    descriptors,
                )
                .map_err(explicit)?;
            }
            FrameStep::Image(phase_index) => {
                let source = frame.as_bytes().as_chunks::<ROW_BYTES>().0;
                if source.len() != HEIGHT {
                    return Err(explicit(TransferError::ExplicitStorage));
                }
                let phase = FusedPhase::new(phase_index)
                    .ok_or(explicit(TransferError::ExplicitEncoding))?;
                // SAFETY: the singleton CLAIMED guard makes this table
                // exclusive to the powered explicit session; only PRO writes.
                let tables = unsafe { &mut *core::ptr::addr_of_mut!(OPTICAL_TABLES) };
                tables.prepare(&phase);
                for slot in &mut slots {
                    slot.initialize().map_err(explicit)?;
                }
                fill(&mut slots[0], &source[..BLOCK_ROWS], &phase, tables).map_err(explicit)?;
                if phase_index == 0 {
                    fill(
                        &mut slots[1],
                        &source[BLOCK_ROWS..2 * BLOCK_ROWS],
                        &phase,
                        tables,
                    )
                    .map_err(explicit)?;
                }
                let (timing_ptr, timing_bytes) = self.current_timing();
                slots[0]
                    .prepare_paced(BLOCK_ROWS, descriptors, timing_ptr, timing_bytes)
                    .map_err(explicit)?;
            }
        }
        Ok(())
    }

    fn optical_direct_step_scan(&mut self, step: Step) -> Result<(), ScanError> {
        match step {
            Step::Ckv(high) => {
                if !self.ckv_direct {
                    return Err(invalid());
                }
                self.pins
                    .explicit_ckv_direct_level(high)
                    .map_err(ScanError::Route)
            }
            Step::WaitUs(us) => {
                Delay::new().delay_micros(us);
                Ok(())
            }
            _ => Err(invalid()),
        }
    }

    fn optical_end_vertical_scan(&mut self) -> Result<(), ScanError> {
        if !self.explicit_routed || !self.ckv_direct || self.dma_pending {
            return Err(invalid());
        }
        self.verify_stopped().map_err(stopped)?;
        self.pins
            .explicit_ckv_to_i2s_high()
            .map_err(ScanError::Route)?;
        self.ckv_direct = false;
        Ok(())
    }

    #[cfg(any(test, feature = "diagnostics"))]
    fn optical_sample_pads_scan(&mut self) -> Result<u8, ScanError> {
        if !self.explicit_routed {
            return Err(invalid());
        }
        use esp_hal::peripherals::GPIO;
        self.pins.ckv.set_input_enable(true);
        let regs = GPIO::regs();
        let in0 = regs.in_().read().bits();
        let in1 = regs.in1().read().bits();
        self.pins.ckv.set_input_enable(false);
        let mask = ((in0 & 1) as u8)
            | ((((in1 >> 1) & 1) as u8) << 1)
            | ((((in0 >> 2) & 1) as u8) << 2)
            | (((in1 & 1) as u8) << 3)
            | ((((in0 >> 4) & 1) as u8) << 4)
            | ((((in0 >> 5) & 1) as u8) << 5);
        Ok(mask)
    }

    fn optical_run_rows_scan(
        &mut self,
        frame: Frame<'_>,
        step: FrameStep,
        frame_index: usize,
        cycle: &mut crate::explicit_frame::cadence::CycleReport,
        supervision: &mut dyn FnMut() -> bool,
        mut probe: Option<&mut dyn LogicPadProbe>,
    ) -> Result<(), ScanError> {
        if !self.explicit_routed
            || self.ckv_direct
            || self.dma_pending
            || !self.optical_session_active
        {
            return Err(invalid());
        }
        let (arena_base, arena_len, descriptor_base, descriptor_count) =
            storage_ptrs(self).map_err(explicit)?;
        if arena_len < SLOTS_BYTES || descriptor_count < HEIGHT {
            return Err(explicit(TransferError::ExplicitStorage));
        }
        // SAFETY: CLAIMED storage is exclusive; both slices end before the
        // next session operation. DMA still owns the buffers after starts,
        // and CPU never mutates an active slot.
        let arena = unsafe { core::slice::from_raw_parts_mut(arena_base as *mut u8, arena_len) };
        let descriptors = unsafe {
            core::slice::from_raw_parts_mut(descriptor_base as *mut DmaDescriptor, descriptor_count)
        };
        let base = descriptors.as_ptr();
        match step {
            FrameStep::Uniform(_) => {
                if supervision() {
                    return Err(explicit(TransferError::SupervisionEvent));
                }
                let expected = base.wrapping_add(HEIGHT - 1) as u32;
                let launch = self
                    .start_checked_with(
                        base as usize,
                        || Ok(now_us()),
                        |_| Ok(()),
                        delay_one_microsecond,
                    )
                    .map_err(explicit)?;
                let start = launch.start;
                let (complete, _) = self
                    .finish_chain_observed(start, None, frame_index, 0, supervision)
                    .map_err(explicit)?;
                let observed = I2S1::regs().out_eof_des_addr().read().bits();
                if observed != expected {
                    return Err(explicit(TransferError::EofDescriptor {
                        expected,
                        observed,
                    }));
                }
                completion(complete, UNIFORM_US).map_err(|reason| {
                    explicit(TransferError::CycleTiming {
                        frame: frame_index,
                        block: 0,
                        reason,
                        us: complete,
                    })
                })?;
                cycle.blocks += 1;
                self.state = crate::transport::TransferState::Ready;
                Ok(())
            }
            FrameStep::Image(phase_index) => {
                let source = frame.as_bytes().as_chunks::<ROW_BYTES>().0;
                if source.len() != HEIGHT {
                    return Err(explicit(TransferError::ExplicitStorage));
                }
                let phase = FusedPhase::new(phase_index)
                    .ok_or(explicit(TransferError::ExplicitEncoding))?;
                // SAFETY: prepared for this phase during optical_prepare_frame
                // under CLAIMED and read-only while rows execute.
                let tables = unsafe { &*core::ptr::addr_of!(OPTICAL_TABLES) };
                let (a, rest) = arena.split_at_mut(2 * HALF);
                let (b, _) = rest.split_at_mut(2 * HALF);
                let (al, ar) = a.split_at_mut(HALF);
                let (bl, br) = b.split_at_mut(HALF);
                let mut slots = [Slot::new(al, ar), Slot::new(bl, br)];
                let (timing_ptr, timing_bytes) = self.current_timing();
                let block_us = self.image_block_us();
                let slot_us = self.image_slot_us();
                let count =
                    paced_count(BLOCK_ROWS).ok_or(explicit(TransferError::ExplicitStorage))?;
                let blocks = HEIGHT / BLOCK_ROWS;
                let expected_blocks = if probe.is_some() {
                    let mut expected = [PadBlockCounts::default(); HEIGHT / BLOCK_ROWS];
                    let mut row = ExpectedRow([0; ROW_STREAM_BYTES]);
                    initialize_tail(&mut row.0);
                    for (block, expected_block) in expected.iter_mut().enumerate() {
                        let mut counts = PadBlockCounts::default();
                        for row_index in block * BLOCK_ROWS..(block + 1) * BLOCK_ROWS {
                            WordKernel::Positioned4
                                .fill(&phase, tables, &source[row_index], &mut row.0)
                                .ok_or(explicit(TransferError::ExplicitEncoding))?;
                            counts.add(row_pad_counts(&row.0));
                        }
                        *expected_block = counts;
                    }
                    Some(expected)
                } else {
                    None
                };
                let mut origin = None;
                let mut last_stop = None;
                let mut target = 0u64;
                for block in 0..blocks {
                    if supervision() {
                        return Err(explicit(TransferError::SupervisionEvent));
                    }
                    let fault = |reason, us| TransferError::CycleTiming {
                        frame: frame_index,
                        block,
                        reason,
                        us,
                    };
                    let (active, inactive) = if block % 2 == 0 {
                        let [a, b] = &mut slots;
                        (a, b)
                    } else {
                        let [a, b] = &mut slots;
                        (b, a)
                    };
                    let descriptor = if block == 0 {
                        base as usize
                    } else {
                        self.verify_stopped().map_err(stopped)?;
                        reset_stopped_cycles();
                        active
                            .prepare_paced(BLOCK_ROWS, descriptors, timing_ptr, timing_bytes)
                            .map_err(explicit)?
                    };
                    let expected = base.wrapping_add(count - 1) as u32;
                    if let Some(probe) = probe.as_deref_mut() {
                        probe.begin_block();
                    }
                    let launch = self
                        .start_checked_with(
                            descriptor,
                            || {
                                let Some(first) = origin else {
                                    return Ok(now_us());
                                };
                                wait_launch_target(first, target)
                                    .map_err(|(why, us)| fault(why, us))
                            },
                            |start| {
                                if let (Some(first), Some(stop)) = (origin, last_stop) {
                                    let (late, gap) = launch_offsets(first, stop, target, start)
                                        .map_err(|why| fault(why, start.saturating_sub(first)))?;
                                    cycle.max_late_us = cycle.max_late_us.max(late);
                                    cycle.max_handoff_us = cycle.max_handoff_us.max(gap);
                                }
                                Ok(())
                            },
                            delay_one_microsecond,
                        )
                        .map_err(explicit)?;
                    let start = launch.start;
                    origin.get_or_insert(start);
                    if supervision() {
                        return Err(explicit(TransferError::SupervisionEvent));
                    }
                    let regs = I2S1::regs();
                    let launched = CycleStatus::capture(
                        regs.int_raw().read().bits(),
                        regs.state().read().bits(),
                    );
                    let mut progress = ProgressWatch::new(launched.current, block_us);
                    if block + 1 < blocks {
                        let begin = now_us();
                        let filled = block != 0 || phase_index != 0;
                        if filled {
                            fill(
                                inactive,
                                &source[(block + 1) * BLOCK_ROWS..(block + 2) * BLOCK_ROWS],
                                &phase,
                                tables,
                            )
                            .map_err(explicit)?;
                        }
                        let refill_us = elapsed(begin).map_err(explicit)?;
                        #[cfg(feature = "compact-native16")]
                        if filled && usize::from(cycle.refill_count) < cycle.refill_us.len() {
                            cycle.refill_us[usize::from(cycle.refill_count)] = refill_us;
                            cycle.refill_count = cycle.refill_count.saturating_add(1);
                        }
                        cycle.max_refill_us = cycle.max_refill_us.max(refill_us);
                        if filled && let Some(probe) = probe.as_deref_mut() {
                            probe.record_refill(refill_us);
                        }
                        let raw = regs.int_raw().read();
                        if raw.out_dscr_err().bit_is_set() {
                            return Err(explicit(TransferError::Poll(PollError::Descriptor)));
                        }
                        let used = elapsed(start).map_err(explicit)?;
                        let current = regs.outlink_dscr().read().bits();
                        let remaining = progress
                            .observe(used, raw.out_total_eof().bit_is_set(), current)
                            .map_err(|reason| {
                                explicit(TransferError::CycleRefill {
                                    frame: frame_index,
                                    block,
                                    reason,
                                    link_us: used,
                                    refill_us,
                                    tx_started_us: launch.tx_started_us,
                                    launched,
                                    sampled: CycleStatus::capture(
                                        raw.bits(),
                                        regs.state().read().bits(),
                                    ),
                                    expected_eof: expected,
                                })
                            })?;
                        cycle.min_margin_us = cycle.min_margin_us.min(remaining);
                    }
                    let (complete, _) = self
                        .finish_chain_observed(
                            start,
                            Some(&mut progress),
                            frame_index,
                            block,
                            supervision,
                        )
                        .map_err(explicit)?;
                    if let Some(probe) = probe.as_deref_mut() {
                        let expected_pads = expected_blocks
                            .as_ref()
                            .and_then(|blocks| blocks.get(block))
                            .copied()
                            .ok_or(explicit(TransferError::PadCounts))?;
                        if !probe.end_block(expected_pads) {
                            return Err(explicit(TransferError::PadCounts));
                        }
                    }
                    last_stop = Some(now_us());
                    let observed = I2S1::regs().out_eof_des_addr().read().bits();
                    if observed != expected {
                        return Err(explicit(TransferError::EofDescriptor {
                            expected,
                            observed,
                        }));
                    }
                    completion_with_budget(complete, block_us)
                        .map_err(|reason| explicit(fault(reason, complete)))?;
                    cycle.blocks += 1;
                    target = target.checked_add(slot_us).ok_or_else(|| {
                        explicit(TransferError::CycleTiming {
                            frame: frame_index,
                            block,
                            reason: crate::explicit_frame::cadence::TimingFault::Clock,
                            us: target,
                        })
                    })?;
                }
                #[cfg(feature = "compact-native16")]
                if self.explicit_cadence.is_some() {
                    cycle.elapsed_us = last_stop.unwrap_or(0).saturating_sub(origin.unwrap_or(0));
                }
                self.state = crate::transport::TransferState::Ready;
                Ok(())
            }
        }
    }
    #[cfg(feature = "diagnostics")]
    fn optical_profile_producer_scan(
        &mut self,
        frame: Frame<'_>,
        pairs: u16,
        on_sample: &mut dyn FnMut(ProducerProfileSample),
    ) -> Result<u32, ScanError> {
        if !self.explicit_routed
            || self.ckv_direct
            || self.dma_pending
            || !self.optical_session_active
        {
            return Err(invalid());
        }
        let (arena_base, arena_len, descriptor_base, descriptor_count) =
            storage_ptrs(self).map_err(explicit)?;
        if arena_len < SLOTS_BYTES || descriptor_count < HEIGHT {
            return Err(explicit(TransferError::ExplicitStorage));
        }
        let source = frame.as_bytes().as_chunks::<ROW_BYTES>().0;
        if source.len() != HEIGHT {
            return Err(explicit(TransferError::ExplicitStorage));
        }
        let count = paced_count(BLOCK_ROWS).ok_or(explicit(TransferError::ExplicitStorage))?;
        let phase = FusedPhase::new(0).ok_or(explicit(TransferError::ExplicitEncoding))?;
        // SAFETY: CLAIMED storage is exclusive to this diagnostic session.
        let arena = unsafe { core::slice::from_raw_parts_mut(arena_base as *mut u8, arena_len) };
        let descriptors = unsafe {
            core::slice::from_raw_parts_mut(descriptor_base as *mut DmaDescriptor, descriptor_count)
        };
        let base = descriptors.as_ptr();
        let (a, rest) = arena.split_at_mut(2 * HALF);
        let (b, _) = rest.split_at_mut(2 * HALF);
        let (al, ar) = a.split_at_mut(HALF);
        let (bl, br) = b.split_at_mut(HALF);
        let mut slots = [Slot::new(al, ar), Slot::new(bl, br)];
        // SAFETY: the singleton CLAIMED guard makes this table exclusive to
        // the diagnostic session; only PRO writes it.
        let tables = unsafe { &mut *core::ptr::addr_of_mut!(OPTICAL_TABLES) };
        tables.prepare(&phase);
        for slot in &mut slots {
            slot.initialize().map_err(explicit)?;
        }
        prepare_optical_timing(self.schedule).ok_or(explicit(TransferError::ExplicitStorage))?;
        let (timing_ptr, timing_bytes) = optical_timing(self.schedule);
        let expected = base.wrapping_add(count - 1) as u32;
        self.state = crate::transport::TransferState::Faulted;
        let mut emitted = 0u32;
        for pair in 0..pairs {
            let detail_first = pair.is_multiple_of(2);
            for position in 0..2 {
                let detail = if position == 0 {
                    detail_first
                } else {
                    !detail_first
                };
                let repeat = pair.wrapping_mul(2).wrapping_add(position as u16);
                for block in 0..PRODUCER_BLOCKS {
                    let active = &mut slots[block % 2];
                    let source_block = &source[block * BLOCK_ROWS..(block + 1) * BLOCK_ROWS];
                    let mut sample = ProducerProfileSample {
                        detail,
                        repeat,
                        block: block as u16,
                        ..Default::default()
                    };

                    let fill_start = cycle_count();
                    if detail {
                        let mut fill_stats = FillProfile::default();
                        fill_profiled(active, source_block, &phase, &*tables, &mut fill_stats)
                            .map_err(explicit)?;
                        sample.psram_read_cycles = fill_stats.psram_read_cycles;
                        sample.psram_warm_cycles = fill_stats.psram_warm_cycles;
                        sample.encode_cycles = fill_stats.encode_cycles;
                        sample.sram_write_cycles = fill_stats.sram_write_cycles;
                    } else {
                        fill(active, source_block, &phase, &*tables).map_err(explicit)?;
                    }
                    sample.fill_total_cycles = cycle_count().wrapping_sub(fill_start);

                    let prepare_start = cycle_count();
                    self.verify_stopped().map_err(stopped)?;
                    reset_stopped_cycles();
                    let descriptor = active
                        .prepare_paced(BLOCK_ROWS, descriptors, timing_ptr, timing_bytes)
                        .map_err(explicit)?;
                    sample.descriptor_cycles = cycle_count().wrapping_sub(prepare_start);

                    let handoff_start = cycle_count();
                    let launch = self
                        .start_checked_with(
                            descriptor,
                            || Ok(now_us()),
                            |_| Ok(()),
                            delay_one_microsecond,
                        )
                        .map_err(explicit)?;
                    sample.handoff_cycles = cycle_count().wrapping_sub(handoff_start);

                    let wait_start = cycle_count();
                    let (complete, _) = self
                        .finish_chain_observed(launch.start, None, 0, block, &mut || false)
                        .map_err(explicit)?;
                    sample.dma_wait_cycles = cycle_count().wrapping_sub(wait_start);
                    let observed = I2S1::regs().out_eof_des_addr().read().bits();
                    if observed != expected {
                        return Err(explicit(TransferError::EofDescriptor {
                            expected,
                            observed,
                        }));
                    }
                    completion(complete, self.schedule.block_us).map_err(|reason| {
                        explicit(TransferError::CycleTiming {
                            frame: 0,
                            block,
                            reason,
                            us: complete,
                        })
                    })?;
                    sample.finish();
                    on_sample(sample);
                    emitted = emitted.saturating_add(1);
                }
            }
        }
        self.state = crate::transport::TransferState::Ready;
        Ok(emitted)
    }

    fn optical_end_session_scan(&mut self) -> Result<(), ScanError> {
        if self.state != crate::transport::TransferState::Faulted
            || self.explicit_routed
            || self.ckv_direct
            || self.dma_pending
            || !self.optical_session_active
            || self.optical_storage.is_none()
        {
            return Err(invalid());
        }
        self.verify_stopped().map_err(stopped)?;
        self.optical_session_active = false;
        #[cfg(feature = "compact-native16")]
        {
            self.explicit_cadence = None;
            self.explicit_block_us = crate::explicit_frame::cadence::BLOCK_US;
            self.explicit_slot_us = self.schedule.slot_us;
        }
        self.state = crate::transport::TransferState::Ready;
        Ok(())
    }
}

impl ExplicitOpticalScan for ScanSlot<'_> {
    fn optical_configure(&mut self) -> Result<(), ScanError> {
        self.active()?.optical_configure_scan()
    }

    fn optical_route_idle(&mut self) -> Result<(), ScanError> {
        self.active()?.optical_route_idle_scan()
    }

    fn optical_begin_session(&mut self) -> Result<(), ScanError> {
        self.active()?.optical_begin_session_scan()
    }

    #[cfg(feature = "compact-native16")]
    fn optical_begin_session_cadence(
        &mut self,
        cadence: crate::explicit_frame::cadence::ImageCadence,
    ) -> Result<(), ScanError> {
        self.active()?.optical_begin_session_cadence_scan(cadence)
    }

    fn optical_begin_frame(&mut self) -> Result<(), ScanError> {
        self.active()?.optical_begin_frame_scan()
    }

    fn optical_prepare_frame(
        &mut self,
        frame: Frame<'_>,
        step: FrameStep,
    ) -> Result<(), ScanError> {
        self.active()?.optical_prepare_frame_scan(frame, step)
    }

    fn optical_direct_step(&mut self, step: Step) -> Result<(), ScanError> {
        self.active()?.optical_direct_step_scan(step)
    }

    fn optical_end_vertical(&mut self) -> Result<(), ScanError> {
        self.active()?.optical_end_vertical_scan()
    }

    fn optical_run_rows(
        &mut self,
        frame: Frame<'_>,
        step: FrameStep,
        frame_index: usize,
        cycle: &mut crate::explicit_frame::cadence::CycleReport,
        supervision: &mut dyn FnMut() -> bool,
        probe: Option<&mut dyn LogicPadProbe>,
    ) -> Result<(), ScanError> {
        self.active()?
            .optical_run_rows_scan(frame, step, frame_index, cycle, supervision, probe)
    }

    #[cfg(all(feature = "diagnostics", target_arch = "xtensa"))]
    fn optical_attach_pad_counters(
        &mut self,
        counters: &mut crate::PadCounters<'_>,
    ) -> Result<(), ScanError> {
        self.active()?.attach_pad_counters(counters)
    }

    #[cfg(feature = "diagnostics")]
    fn optical_profile_producer(
        &mut self,
        frame: Frame<'_>,
        pairs: u16,
        on_sample: &mut dyn FnMut(ProducerProfileSample),
    ) -> Result<u32, ScanError> {
        self.active()?
            .optical_profile_producer_scan(frame, pairs, on_sample)
    }

    #[cfg(any(test, feature = "diagnostics"))]
    fn optical_sample_pads(&mut self) -> Result<u8, ScanError> {
        self.active()?.optical_sample_pads_scan()
    }

    fn optical_end_session(&mut self) -> Result<(), ScanError> {
        self.active()?.optical_end_session_scan()
    }
}
