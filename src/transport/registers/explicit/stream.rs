// SPDX-License-Identifier: Apache-2.0

//! Shared two-slot DMA storage for paced image frames and row streams.

use super::{TransferError, in_dram, now_us};
#[cfg(feature = "diagnostics")]
use crate::waveform::DRIVE_ROW_BYTES;
use crate::{
    ROW_BYTES,
    dma_poll::PollError,
    explicit_frame::{
        FusedPhase, ROW_STREAM_BYTES,
        cadence::{
            BLOCK_ROWS, ImageCadence, MAX_TIMING_BYTES, PROVISIONAL_IMAGE_EXTRA_PAIRS, fill_timing,
            paced_count, paced_entry,
        },
        initialize_tail,
        word::WordKernel,
    },
};
use esp_hal::dma::DmaDescriptor;

#[repr(align(4))]
struct TimingBuffer([u8; MAX_TIMING_BYTES]);
static mut TIMING_BUFFER: TimingBuffer = TimingBuffer([0; MAX_TIMING_BYTES]);

pub(super) fn prepare_optical_timing() -> Option<(*mut u8, usize)> {
    let cadence = ImageCadence::new(PROVISIONAL_IMAGE_EXTRA_PAIRS)?;
    // SAFETY: the powered explicit session owns CLAIMED; only PRO writes this
    // static before any descriptor uses it.
    let timing = unsafe { &mut *core::ptr::addr_of_mut!(TIMING_BUFFER.0) };
    fill_timing(timing, cadence)?;
    Some((timing.as_mut_ptr(), cadence.extra_bytes()))
}

pub(super) fn optical_timing() -> (*mut u8, usize) {
    // SAFETY: static storage; only its address is exposed, never an aliasing
    // Rust reference while DMA owns the immutable timing buffer.
    let base = unsafe { core::ptr::addr_of_mut!(TIMING_BUFFER.0) as *mut u8 };
    (base, PROVISIONAL_IMAGE_EXTRA_PAIRS as usize * 4)
}

type Half = &'static mut [u8];

pub(super) fn elapsed(start: u64) -> Result<u64, TransferError> {
    now_us()
        .checked_sub(start)
        .ok_or(TransferError::Poll(PollError::ClockRegressed))
}

pub(super) struct Slot {
    pub(super) left: Half,
    pub(super) right: Half,
}

impl Slot {
    pub(super) fn new(left: Half, right: Half) -> Self {
        Self { left, right }
    }

    pub(super) fn initialize(&mut self) -> Result<(), TransferError> {
        for row in self.left.as_chunks_mut::<ROW_STREAM_BYTES>().0 {
            initialize_tail(row);
        }
        for row in self.right.as_chunks_mut::<ROW_STREAM_BYTES>().0 {
            initialize_tail(row);
        }
        Ok(())
    }

    pub(super) fn prepare_paced(
        &mut self,
        rows: usize,
        descriptors: &mut [DmaDescriptor],
        timing_base: *mut u8,
        timing_bytes: usize,
    ) -> Result<usize, TransferError> {
        let left_base = self.left.as_mut_ptr();
        let right_base = self.right.as_mut_ptr();
        let base = descriptors.as_mut_ptr();
        let count = paced_count(rows).ok_or(TransferError::ExplicitStorage)?;
        let half_rows = rows / 2;
        let bytes = half_rows * ROW_STREAM_BYTES;
        if descriptors.len() < count
            || bytes > self.left.len()
            || bytes > self.right.len()
            || timing_bytes == 0
            || timing_bytes > MAX_TIMING_BYTES
            || timing_base as usize & 3 != 0
            || !in_dram(left_base as usize, bytes)
            || !in_dram(right_base as usize, bytes)
            || !in_dram(base as usize, core::mem::size_of_val(descriptors))
            || !in_dram(timing_base as usize, timing_bytes)
        {
            return Err(TransferError::ExplicitStorage);
        }
        for (index, desc) in descriptors.iter_mut().take(count).enumerate() {
            let entry = paced_entry(rows, index).ok_or(TransferError::ExplicitStorage)?;
            let data = if entry.right {
                right_base.wrapping_add((entry.row - half_rows) * ROW_STREAM_BYTES)
            } else {
                left_base.wrapping_add(entry.row * ROW_STREAM_BYTES)
            };
            *desc = DmaDescriptor::EMPTY;
            let length = if entry.timing {
                timing_bytes
            } else {
                ROW_STREAM_BYTES
            };
            desc.set_size(length);
            desc.set_length(length);
            desc.buffer = if entry.timing { timing_base } else { data };
            desc.next = entry
                .next
                .map_or(core::ptr::null_mut(), |next| base.wrapping_add(next));
            desc.reset_for_tx(entry.eof);
        }
        Ok(base as usize)
    }
}

#[cfg(feature = "diagnostics")]
#[inline(always)]
pub(super) fn cycle_count() -> u32 {
    esp_hal::xtensa_lx::timer::get_cycle_count()
}

#[cfg(feature = "diagnostics")]
#[derive(Clone, Copy, Default)]
pub(super) struct FillProfile {
    pub(super) psram_read_cycles: u32,
    pub(super) psram_warm_cycles: u32,
    pub(super) encode_cycles: u32,
    pub(super) sram_write_cycles: u32,
    pub(super) fill_total_cycles: u32,
}

#[cfg(feature = "diagnostics")]
#[repr(align(4))]
struct ProfileScratch {
    source: [u8; ROW_BYTES],
    warm: [u8; ROW_BYTES],
    words: [u32; DRIVE_ROW_BYTES],
}

#[cfg(feature = "diagnostics")]
static mut PROFILE_SCRATCH: ProfileScratch = ProfileScratch {
    source: [0; ROW_BYTES],
    warm: [0; ROW_BYTES],
    words: [0; DRIVE_ROW_BYTES],
};

#[cfg(feature = "diagnostics")]
#[repr(align(4))]
struct BlockScratch([u8; BLOCK_ROWS * ROW_BYTES]);

#[cfg(feature = "diagnostics")]
static mut BLOCK_SCRATCH: BlockScratch = BlockScratch([0; BLOCK_ROWS * ROW_BYTES]);

#[cfg(feature = "diagnostics")]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum FillStrategy {
    Direct = 0,
    StagedRowForward = 1,
    StagedRowReverse = 2,
    StagedBlockForward = 3,
    DirectWordForward = 4,
    DirectWordReverse = 5,
}

#[cfg(feature = "diagnostics")]
#[cfg_attr(target_arch = "xtensa", esp_hal::ram)]
pub(super) fn fill_strategy(
    slot: &mut Slot,
    source: &[[u8; ROW_BYTES]],
    phase: &FusedPhase,
    tables: &crate::explicit_frame::word::WordTables,
    strategy: FillStrategy,
) -> Result<(), TransferError> {
    let left = slot.left.as_chunks_mut::<ROW_STREAM_BYTES>().0.iter_mut();
    let right = slot.right.as_chunks_mut::<ROW_STREAM_BYTES>().0.iter_mut();
    if source.len() != BLOCK_ROWS {
        return Err(TransferError::ExplicitStorage);
    }
    match strategy {
        FillStrategy::Direct => {
            for (input, row) in source.iter().zip(left.chain(right)) {
                WordKernel::Positioned4
                    .fill(phase, tables, input, row)
                    .ok_or(TransferError::ExplicitEncoding)?;
            }
        }
        FillStrategy::StagedRowForward | FillStrategy::StagedRowReverse => {
            // SAFETY: CLAIMED gives the single PRO producer exclusive access
            // to the diagnostic row scratch in internal SRAM.
            let scratch = unsafe { &mut *core::ptr::addr_of_mut!(PROFILE_SCRATCH) };
            for (input, row) in source.iter().zip(left.chain(right)) {
                if strategy == FillStrategy::StagedRowForward {
                    for (src, dst) in input
                        .as_chunks::<8>()
                        .0
                        .iter()
                        .zip(scratch.source.as_chunks_mut::<8>().0.iter_mut())
                    {
                        *dst = *src;
                    }
                } else {
                    for (src, dst) in input
                        .as_chunks::<8>()
                        .0
                        .iter()
                        .rev()
                        .zip(scratch.source.as_chunks_mut::<8>().0.iter_mut().rev())
                    {
                        *dst = *src;
                    }
                }
                WordKernel::Positioned4
                    .fill(phase, tables, &scratch.source, row)
                    .ok_or(TransferError::ExplicitEncoding)?;
            }
        }
        FillStrategy::StagedBlockForward => {
            // SAFETY: CLAIMED gives the single PRO producer exclusive access
            // to the diagnostic block scratch in internal SRAM.
            let block = unsafe { &mut *core::ptr::addr_of_mut!(BLOCK_SCRATCH.0) };
            for (input, staged) in source
                .iter()
                .zip(block.as_chunks_mut::<ROW_BYTES>().0.iter_mut())
            {
                for (src, dst) in input
                    .as_chunks::<8>()
                    .0
                    .iter()
                    .zip(staged.as_chunks_mut::<8>().0.iter_mut())
                {
                    *dst = *src;
                }
            }
            for (input, row) in block
                .as_chunks::<ROW_BYTES>()
                .0
                .iter()
                .zip(left.chain(right))
            {
                WordKernel::Positioned4
                    .fill(phase, tables, input, row)
                    .ok_or(TransferError::ExplicitEncoding)?;
            }
        }
        FillStrategy::DirectWordForward | FillStrategy::DirectWordReverse => {
            for (input, row) in source.iter().zip(left.chain(right)) {
                if strategy == FillStrategy::DirectWordForward {
                    WordKernel::Positioned4.fill_word_forward(phase, tables, input, row)
                } else {
                    WordKernel::Positioned4.fill_word_reverse(phase, tables, input, row)
                }
                .ok_or(TransferError::ExplicitEncoding)?;
            }
        }
    }
    Ok(())
}

#[cfg_attr(target_arch = "xtensa", esp_hal::ram)]
pub(super) fn fill(
    slot: &mut Slot,
    source: &[[u8; ROW_BYTES]],
    phase: &FusedPhase,
    tables: &crate::explicit_frame::word::WordTables,
) -> Result<(), TransferError> {
    let left = slot.left.as_chunks_mut::<ROW_STREAM_BYTES>().0.iter_mut();
    let right = slot.right.as_chunks_mut::<ROW_STREAM_BYTES>().0.iter_mut();
    if source.len() != BLOCK_ROWS {
        return Err(TransferError::ExplicitStorage);
    }
    for (input, row) in source.iter().zip(left.chain(right)) {
        WordKernel::Positioned4
            .fill(phase, tables, input, row)
            .ok_or(TransferError::ExplicitEncoding)?;
    }
    Ok(())
}

#[cfg(feature = "diagnostics")]
#[cfg_attr(target_arch = "xtensa", esp_hal::ram)]
pub(super) fn fill_profiled(
    slot: &mut Slot,
    source: &[[u8; ROW_BYTES]],
    phase: &FusedPhase,
    tables: &crate::explicit_frame::word::WordTables,
    profile: &mut FillProfile,
) -> Result<(), TransferError> {
    let left = slot.left.as_chunks_mut::<ROW_STREAM_BYTES>().0.iter_mut();
    let right = slot.right.as_chunks_mut::<ROW_STREAM_BYTES>().0.iter_mut();
    if source.len() != BLOCK_ROWS {
        return Err(TransferError::ExplicitStorage);
    }
    // SAFETY: CLAIMED gives the single PRO producer exclusive access to the
    // diagnostic scratch in internal SRAM; no reference escapes this call.
    let scratch = unsafe { &mut *core::ptr::addr_of_mut!(PROFILE_SCRATCH) };
    let start = cycle_count();
    for (input, row) in source.iter().zip(left.chain(right)) {
        let t0 = cycle_count();
        for (src, dst) in input
            .as_chunks::<8>()
            .0
            .iter()
            .rev()
            .zip(scratch.source.as_chunks_mut::<8>().0.iter_mut().rev())
        {
            *dst = *src;
        }
        let t1 = cycle_count();
        for (src, dst) in input
            .as_chunks::<8>()
            .0
            .iter()
            .rev()
            .zip(scratch.warm.as_chunks_mut::<8>().0.iter_mut().rev())
        {
            *dst = *src;
        }
        core::hint::black_box(&scratch.warm);
        let t2 = cycle_count();
        WordKernel::Positioned4
            .fill_words(phase, tables, &scratch.source, &mut scratch.words)
            .ok_or(TransferError::ExplicitEncoding)?;
        let t3 = cycle_count();
        WordKernel::write_words(&scratch.words, row).ok_or(TransferError::ExplicitEncoding)?;
        let t4 = cycle_count();
        profile.psram_read_cycles = profile.psram_read_cycles.wrapping_add(t1.wrapping_sub(t0));
        profile.psram_warm_cycles = profile.psram_warm_cycles.wrapping_add(t2.wrapping_sub(t1));
        profile.encode_cycles = profile.encode_cycles.wrapping_add(t3.wrapping_sub(t2));
        profile.sram_write_cycles = profile.sram_write_cycles.wrapping_add(t4.wrapping_sub(t3));
    }
    profile.fill_total_cycles = profile
        .fill_total_cycles
        .wrapping_add(cycle_count().wrapping_sub(start));
    Ok(())
}

mod optical;
