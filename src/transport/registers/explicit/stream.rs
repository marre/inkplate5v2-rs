// SPDX-License-Identifier: Apache-2.0

//! Shared two-slot DMA storage for paced image frames and row streams.

use super::{TransferError, in_dram, now_us};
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

mod optical;
