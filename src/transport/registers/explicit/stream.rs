// SPDX-License-Identifier: Apache-2.0

//! Detached finite-block benchmark. Two logical DMA slots, each split into
//! two disjoint static halves. Only the PRO core owns registers/descriptors.

use super::{TransferError, in_dram, now_us, reset_stopped};
#[cfg(feature = "explicit-input-controls")]
use crate::explicit_frame::word::{CompactTables, WordTables};
#[cfg(feature = "explicit-input-controls")]
use crate::explicit_frame::{
    ImagePhaseTrial, ImageStreamReport,
    cadence::{
        ImageCadence, MAX_TIMING_BYTES, PROVISIONAL_IMAGE_EXTRA_PAIRS, fill_timing, paced_count,
        paced_entry,
    },
};
use crate::{
    Frame, HEIGHT, ROW_BYTES, StreamKind, StreamReport, StreamRequest, StreamTrial,
    dma_poll::PollError,
    explicit_frame::{
        COPY_STORAGE_BYTES, FusedPhase, HALF_BYTES, ROW_STREAM_BYTES, STREAM_ROWS, STREAM_SIZES,
        encode_drive, encode_drive_active, initialize_tail,
    },
    transport::DetachedScan,
    waveform::{DRIVE_ROW_BYTES, GrayPhase, PHASES},
};
use core::{
    cell::UnsafeCell,
    hint::{black_box, spin_loop},
    sync::atomic::{AtomicU32, Ordering},
};
use esp_hal::{dma::DmaDescriptor, peripherals::I2S1, system::Stack};

const IDLE: u32 = 0;
const READY: u32 = 1;
const DONE: u32 = 2;
const EXIT: u32 = 3;
const EXITED: u32 = 4;
const WORKER_TIMEOUT_US: u64 = 25_000;
const WORKER_POLL_LIMIT: usize = 1_000_000;
static STARTED: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
static mut WORKER_STACK: Stack<8192> = Stack::new();

#[cfg(feature = "explicit-input-controls")]
#[repr(align(4))]
struct TimingBuffer([u8; MAX_TIMING_BYTES]);
#[cfg(feature = "explicit-input-controls")]
static mut TIMING_BUFFER: TimingBuffer = TimingBuffer([0; MAX_TIMING_BYTES]);

#[cfg(feature = "explicit-optical-demo")]
pub(super) fn prepare_optical_timing() -> Option<(*mut u8, usize)> {
    let cadence = ImageCadence::new(PROVISIONAL_IMAGE_EXTRA_PAIRS)?;
    // SAFETY: explicit_optical_session has acquired the singleton CLAIMED
    // guard; only PRO writes this static before any descriptor uses it.
    let timing = unsafe { &mut *core::ptr::addr_of_mut!(TIMING_BUFFER.0) };
    fill_timing(timing, cadence)?;
    Some((timing.as_mut_ptr(), cadence.extra_bytes()))
}

#[cfg(feature = "explicit-optical-demo")]
pub(super) fn optical_timing() -> (*mut u8, usize) {
    // SAFETY: static storage; only its address is exposed, never an aliasing
    // Rust reference while DMA owns the immutable timing buffer.
    let base = unsafe { core::ptr::addr_of_mut!(TIMING_BUFFER.0) as *mut u8 };
    (base, PROVISIONAL_IMAGE_EXTRA_PAIRS as usize * 4)
}

type Half = &'static mut [u8];
type SourceRows = crate::explicit_frame::SourceRows<'static>;

static mut STREAM_REPORT: StreamReport = StreamReport::EMPTY;
#[cfg(feature = "explicit-input-controls")]
static mut IMAGE_STREAM_REPORT: ImageStreamReport = ImageStreamReport::EMPTY;

struct Job {
    input: SourceRows,
    output: Half,
}

struct Mailbox {
    state: AtomicU32,
    job: UnsafeCell<Option<Job>>,
    result: UnsafeCell<Option<Half>>,
}

// SAFETY: single PRO producer/consumer and one APP worker. Only PRO
// accesses job while IDLE, only APP after acquiring READY; only APP writes
// result before publishing DONE, only PRO reads after acquiring DONE.
// No dynamic addresses or borrowed stack data cross cores. Both input and
// output have real static storage, output ownership moves with the job.
// No access or reuse after a timeout; the arena is permanently claimed.
unsafe impl Sync for Mailbox {}

static MAIL: Mailbox = Mailbox {
    state: AtomicU32::new(IDLE),
    job: UnsafeCell::new(None),
    result: UnsafeCell::new(None),
};

fn elapsed(start: u64) -> Result<u64, TransferError> {
    now_us()
        .checked_sub(start)
        .ok_or(TransferError::Poll(PollError::ClockRegressed))
}

fn wait_state(expected: u32) -> Result<(), TransferError> {
    let start = now_us();
    for i in 0..WORKER_POLL_LIMIT {
        if i % 256 == 0 && elapsed(start)? >= WORKER_TIMEOUT_US {
            return Err(TransferError::ExplicitWorker);
        }
        if MAIL.state.load(Ordering::Acquire) == expected {
            return Ok(());
        }
        spin_loop();
    }
    Err(TransferError::ExplicitWorker)
}

fn submit(job: Job) -> Result<(), TransferError> {
    if MAIL.state.load(Ordering::Acquire) != IDLE {
        return Err(TransferError::ExplicitWorker);
    }
    // SAFETY: only the PRO core submits while IDLE, worker does not
    // access job until READY is observed with Acquire.
    unsafe { *MAIL.job.get() = Some(job) };
    MAIL.state.store(READY, Ordering::Release);
    Ok(())
}

fn collect() -> Result<Half, TransferError> {
    wait_state(DONE)?;
    // SAFETY: APP relinquished the output reference before publishing DONE.
    let result = unsafe { (*MAIL.result.get()).take() };
    MAIL.state.store(IDLE, Ordering::Release);
    result.ok_or(TransferError::ExplicitWorker)
}

impl StreamRequest<'_, '_> {
    /// Start once before Evenodd mapping. The demo's startup probe must
    /// return before this worker accepts any encoding jobs.
    pub fn start_worker(
        cpu: &mut esp_hal::system::CpuControl<'_>,
        startup: fn(),
    ) -> Option<esp_hal::system::AppCoreGuard<'static>> {
        if STARTED.swap(true, Ordering::AcqRel) {
            return None;
        }
        // SAFETY: permanent one-shot claim independent of the later DMA
        // arena claim. Neither startup failure nor guard drop releases it.
        let stack = unsafe { &mut *core::ptr::addr_of_mut!(WORKER_STACK) };
        cpu.start_app_core(stack, move || {
            startup();
            worker();
        })
        .ok()
    }
}

// Try to keep the APP hot loop out of flash. This is not a verified
// cache-livelock workaround; the entire reachable call graph is not audited.
#[esp_hal::ram]
fn worker() {
    let Some(phase) = FusedPhase::new(0) else {
        return;
    };
    loop {
        match MAIL.state.load(Ordering::Acquire) {
            READY => {
                // SAFETY: only APP takes the published job. No PRO access
                // until DONE; the two producers own disjoint static halves.
                let Some(job) = (unsafe { (*MAIL.job.get()).take() }) else {
                    return;
                };
                let encoded = job.input.encode_half(&phase, &mut *job.output);
                // SAFETY: result slot is empty from the preceding collect.
                unsafe { *MAIL.result.get() = encoded.map(|()| job.output) };
                MAIL.state.store(DONE, Ordering::Release);
            }
            EXIT => {
                MAIL.state.store(EXITED, Ordering::Release);
                return;
            }
            _ => spin_loop(),
        }
    }
}

/// Both halves are uniquely owned by PRO except when right is moved to
/// the worker. DMA only sees the immutable active slot, never the job slot.
struct Slot {
    left: Half,
    right: Option<Half>,
}

impl Slot {
    fn new(left: Half, right: Half) -> Self {
        Self {
            left,
            right: Some(right),
        }
    }

    fn initialize(&mut self) -> Result<(), TransferError> {
        for row in self.left.as_chunks_mut::<ROW_STREAM_BYTES>().0 {
            initialize_tail(row);
        }
        let right = self
            .right
            .as_deref_mut()
            .ok_or(TransferError::ExplicitWorker)?;
        for row in right.as_chunks_mut::<ROW_STREAM_BYTES>().0 {
            initialize_tail(row);
        }
        Ok(())
    }

    fn fill(
        &mut self,
        phase: &FusedPhase,
        source: SourceRows,
        expanded: &[u8],
        kind: StreamKind,
    ) -> Result<u64, TransferError> {
        let count = source.len() / 2;
        let bytes = count * ROW_STREAM_BYTES;
        let left_source = source.slice(0..count);
        let right_source = source.slice(count..2 * count);
        if kind.dual() {
            let right = self.right.take().ok_or(TransferError::ExplicitWorker)?;
            submit(Job {
                input: right_source,
                output: right,
            })?;
            left_source
                .encode_half(phase, self.left)
                .ok_or(TransferError::ExplicitStorage)?;
            let start = now_us();
            self.right = Some(collect()?);
            return elapsed(start);
        }
        let right = self
            .right
            .as_deref_mut()
            .ok_or(TransferError::ExplicitWorker)?;
        match kind {
            StreamKind::PsramCopy => {
                self.left[..bytes].copy_from_slice(black_box(&expanded[..bytes]));
                right[..bytes].copy_from_slice(black_box(&expanded[bytes..2 * bytes]));
                black_box(&self.left[..bytes]);
                black_box(&right[..bytes]);
            }
            StreamKind::SramWrite => {
                self.left[..bytes].fill(black_box(0x55));
                right[..bytes].fill(black_box(0xaa));
                black_box(&self.left[..bytes]);
                black_box(&right[..bytes]);
            }
            _ => {
                left_source
                    .encode_half(phase, self.left)
                    .ok_or(TransferError::ExplicitStorage)?;
                right_source
                    .encode_half(phase, right)
                    .ok_or(TransferError::ExplicitStorage)?;
            }
        }
        Ok(0)
    }

    fn verify(&self, expanded: &[u8], kind: StreamKind) -> Result<(), TransferError> {
        let bytes = expanded.len() / 2;
        let right = self.right.as_deref().ok_or(TransferError::ExplicitWorker)?;
        let valid = if kind == StreamKind::SramWrite {
            self.left[..bytes].iter().all(|&b| b == 0x55)
                && right[..bytes].iter().all(|&b| b == 0xaa)
        } else {
            self.left[..bytes] == expanded[..bytes] && right[..bytes] == expanded[bytes..]
        };
        if !valid {
            return Err(TransferError::ExplicitEncoding);
        }
        Ok(())
    }

    fn prepare(
        &mut self,
        rows: usize,
        descriptors: &mut [DmaDescriptor],
    ) -> Result<usize, TransferError> {
        let right = self
            .right
            .as_deref_mut()
            .ok_or(TransferError::ExplicitWorker)?;
        let left_base = self.left.as_mut_ptr();
        let right_base = right.as_mut_ptr();
        let base = descriptors.as_mut_ptr();
        let half_rows = rows / 2;
        let bytes = half_rows * ROW_STREAM_BYTES;
        if rows > descriptors.len()
            || bytes > self.left.len()
            || bytes > right.len()
            || !in_dram(left_base as usize, bytes)
            || !in_dram(right_base as usize, bytes)
            || !in_dram(base as usize, core::mem::size_of_val(descriptors))
        {
            return Err(TransferError::ExplicitStorage);
        }
        for (i, desc) in descriptors.iter_mut().take(rows).enumerate() {
            let data = if i < half_rows {
                left_base.wrapping_add(i * ROW_STREAM_BYTES)
            } else {
                right_base.wrapping_add((i - half_rows) * ROW_STREAM_BYTES)
            };
            *desc = DmaDescriptor::EMPTY;
            desc.set_size(ROW_STREAM_BYTES);
            desc.set_length(ROW_STREAM_BYTES);
            desc.buffer = data;
            let last = i + 1 == rows;
            desc.next = if last {
                core::ptr::null_mut()
            } else {
                base.wrapping_add(i + 1)
            };
            desc.reset_for_tx(last);
        }
        Ok(base as usize)
    }

    #[cfg(feature = "explicit-input-controls")]
    fn prepare_paced(
        &mut self,
        rows: usize,
        descriptors: &mut [DmaDescriptor],
        timing_base: *mut u8,
        timing_bytes: usize,
    ) -> Result<usize, TransferError> {
        let right = self
            .right
            .as_deref_mut()
            .ok_or(TransferError::ExplicitWorker)?;
        let left_base = self.left.as_mut_ptr();
        let right_base = right.as_mut_ptr();
        let base = descriptors.as_mut_ptr();
        let count = paced_count(rows).ok_or(TransferError::ExplicitStorage)?;
        let half_rows = rows / 2;
        let bytes = half_rows * ROW_STREAM_BYTES;
        if descriptors.len() < count
            || bytes > self.left.len()
            || bytes > right.len()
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

#[cfg(feature = "explicit-input-controls")]
fn verify_image_slot(
    slot: &Slot,
    rows_source: &[[u8; ROW_BYTES]],
    phase_index: usize,
) -> Result<(), TransferError> {
    let count = rows_source.len() / 2;
    let right = slot.right.as_deref().ok_or(TransferError::ExplicitWorker)?;
    let phase = GrayPhase::new(phase_index).ok_or(TransferError::ExplicitEncoding)?;
    let mut logical = [0; DRIVE_ROW_BYTES];
    let mut expected = [0; ROW_STREAM_BYTES];
    for (index, source) in rows_source.iter().enumerate() {
        phase.encode(source, &mut logical);
        initialize_tail(&mut expected);
        encode_drive_active(&logical, &mut expected);
        let actual = if index < count {
            &slot.left[index * ROW_STREAM_BYTES..(index + 1) * ROW_STREAM_BYTES]
        } else {
            let offset = (index - count) * ROW_STREAM_BYTES;
            &right[offset..offset + ROW_STREAM_BYTES]
        };
        if actual != expected {
            return Err(TransferError::ExplicitEncoding);
        }
    }
    Ok(())
}

struct Inputs<'a> {
    #[cfg(feature = "explicit-input-controls")]
    input: crate::StreamInput,
    source: SourceRows,
    expanded: &'a [u8],
    phase: FusedPhase,
}

impl Inputs<'_> {
    fn block(&self, index: usize, rows: usize) -> (SourceRows, &[u8]) {
        #[cfg(not(feature = "explicit-input-controls"))]
        let first = index * rows;
        #[cfg(feature = "explicit-input-controls")]
        let first = self.input.first(index, rows);
        let end = first + rows;
        (
            self.source.slice(first..end),
            &self.expanded[first * ROW_STREAM_BYTES..end * ROW_STREAM_BYTES],
        )
    }

    fn fill(
        &self,
        slot: &mut Slot,
        index: usize,
        rows: usize,
        kind: StreamKind,
    ) -> Result<(u64, u64), TransferError> {
        let (source, expanded) = self.block(index, rows);
        let start = now_us();
        let wait = slot.fill(&self.phase, source, expanded, kind)?;
        Ok((elapsed(start)?, wait))
    }
}

impl DetachedScan<'_> {
    #[cfg(feature = "explicit-input-controls")]
    pub(super) fn stream_image_matrix(
        &mut self,
        frame: Frame<'static>,
        kernel: crate::explicit_frame::word::WordKernel,
        arena: Half,
        descriptors: &mut [DmaDescriptor],
        paced: Option<ImageCadence>,
    ) -> Result<&'static ImageStreamReport, TransferError> {
        if arena.len() != 4 * HALF_BYTES || !kernel.positioned() {
            return Err(TransferError::ExplicitStorage);
        }
        self.verify_stopped().map_err(TransferError::Stop)?;
        let source: &'static [[u8; ROW_BYTES]] = frame.as_bytes().as_chunks::<ROW_BYTES>().0;
        if source.len() != HEIGHT {
            return Err(TransferError::ExplicitStorage);
        }
        let (timing_base, timing_bytes) = if let Some(cadence) = paced {
            // SAFETY: explicit_inner permanently claims this one-shot path;
            // PRO fills the shared buffer once before any descriptor uses it.
            let timing = unsafe { &mut *core::ptr::addr_of_mut!(TIMING_BUFFER.0) };
            fill_timing(timing, cadence).ok_or(TransferError::ExplicitStorage)?;
            (timing.as_mut_ptr(), cadence.extra_bytes())
        } else {
            (core::ptr::null_mut(), 0)
        };
        let rows = if paced.is_some() { 24 } else { 16 };
        let blocks = HEIGHT / rows;
        if HEIGHT % rows != 0 || !rows.is_multiple_of(2) || rows / 2 * ROW_STREAM_BYTES > HALF_BYTES
        {
            return Err(TransferError::ExplicitStorage);
        }
        static mut TABLES: WordTables = WordTables::EMPTY;
        // SAFETY: explicit_inner permanently claims this one-shot path before
        // entry and only PRO writes this report. No reference escapes on error.
        let out: &'static mut ImageStreamReport =
            unsafe { &mut *core::ptr::addr_of_mut!(IMAGE_STREAM_REPORT) };
        out.extra_pairs = paced.map_or(0, ImageCadence::extra_pairs);
        out.phases = [ImagePhaseTrial::EMPTY; PHASES - 1];
        // SAFETY: explicit_inner permanently claims this one-shot experiment
        // before any access. Only PRO initializes the tables per phase; no
        // worker is started for this path and no references cross cores.
        let tables_ptr = core::ptr::addr_of_mut!(TABLES);
        let (a, b) = arena.split_at_mut(2 * HALF_BYTES);
        let (al, ar) = a.split_at_mut(HALF_BYTES);
        let (bl, br) = b.split_at_mut(HALF_BYTES);
        let mut slots = [Slot::new(al, ar), Slot::new(bl, br)];
        for (phase_index, trial) in out.phases.iter_mut().enumerate() {
            let phase = FusedPhase::new(phase_index).ok_or(TransferError::ExplicitEncoding)?;
            // SAFETY: exclusive one-shot table initialization for this phase.
            unsafe { (*tables_ptr).prepare(&phase) };
            // SAFETY: table stays immutable until the next per-phase
            // preparation, after all references for this phase are dropped.
            let tables_ref: &'static WordTables = unsafe { &*tables_ptr.cast_const() };
            for slot in slots.iter_mut() {
                slot.initialize()?;
            }
            let validation_start = now_us();
            for index in 0..blocks {
                let block = crate::explicit_frame::SourceRows::Words(
                    &source[index * rows..(index + 1) * rows],
                    kernel,
                    tables_ref,
                );
                let slot = &mut slots[index % 2];
                slot.fill(&phase, block, &[], StreamKind::SingleOverlap)?;
                verify_image_slot(slot, &source[index * rows..(index + 1) * rows], phase_index)?;
            }
            let validation_us = elapsed(validation_start)?;
            let start = now_us();
            let fill_start = now_us();
            let first =
                crate::explicit_frame::SourceRows::Words(&source[..rows], kernel, tables_ref);
            slots[0].fill(&phase, first, &[], StreamKind::SingleOverlap)?;
            let initial_fill_us = elapsed(fill_start)?;
            let mut last_stop = None;
            let mut phase_report = ImagePhaseTrial {
                phase: phase_index,
                rows_total: HEIGHT,
                rows_per_block: rows,
                blocks,
                initial_fill_us,
                validation_us,
                ..Default::default()
            };
            for index in 0..blocks {
                let slot = index % 2;
                let start_guard = now_us();
                self.verify_stopped().map_err(TransferError::Stop)?;
                reset_stopped();
                let descriptor = if paced.is_some() {
                    slots[slot].prepare_paced(rows, descriptors, timing_base, timing_bytes)?
                } else {
                    slots[slot].prepare(rows, descriptors)?
                };
                let dma_start = self.start_chain(descriptor)?.start;
                let start_us = elapsed(start_guard)?;
                phase_report.start_us += start_us;
                phase_report.max_start_us = phase_report.max_start_us.max(start_us);
                if let Some(stop) = last_stop {
                    let handoff = dma_start
                        .checked_sub(stop)
                        .ok_or(TransferError::Poll(PollError::ClockRegressed))?;
                    phase_report.max_handoff_us = phase_report.max_handoff_us.max(handoff);
                }
                if index + 1 < blocks {
                    let next = crate::explicit_frame::SourceRows::Words(
                        &source[(index + 1) * rows..(index + 2) * rows],
                        kernel,
                        tables_ref,
                    );
                    let fill_start = now_us();
                    slots[1 - slot].fill(&phase, next, &[], StreamKind::SingleOverlap)?;
                    let refill = elapsed(fill_start)?;
                    phase_report.refill_count += 1;
                    phase_report.refill_us += refill;
                    phase_report.max_refill_us = phase_report.max_refill_us.max(refill);
                    let regs = I2S1::regs();
                    if regs.int_raw().read().out_total_eof().bit_is_set()
                        && regs.state().read().tx_idle().bit_is_set()
                    {
                        phase_report.already_idle_after_refill += 1;
                    }
                }
                let wait_start = now_us();
                let observed = self.finish_chain(dma_start)?;
                phase_report.dma_observed_us += observed;
                phase_report.max_dma_observed_us = phase_report.max_dma_observed_us.max(observed);
                let wait = elapsed(wait_start)?;
                phase_report.wait_us += wait;
                phase_report.max_wait_us = phase_report.max_wait_us.max(wait);
                last_stop = Some(now_us());
            }
            phase_report.elapsed_us = elapsed(start)?;
            let validation_start = now_us();
            for index in blocks - 2..blocks {
                verify_image_slot(
                    &slots[index % 2],
                    &source[index * rows..(index + 1) * rows],
                    phase_index,
                )?;
            }
            phase_report.validation_us = phase_report
                .validation_us
                .checked_add(elapsed(validation_start)?)
                .ok_or(TransferError::Poll(PollError::ClockRegressed))?;
            *trial = phase_report;
        }
        Ok(&*out)
    }

    pub(super) fn stream_matrix(
        &mut self,
        frame: Frame<'static>,
        request: StreamRequest<'_, '_>,
        arena: Half,
        descriptors: &mut [DmaDescriptor],
    ) -> Result<&'static StreamReport, TransferError> {
        let StreamRequest {
            #[cfg(feature = "explicit-input-controls")]
            input,
            #[cfg(feature = "explicit-input-controls")]
            compact_storage,
            copy_storage,
            worker,
        } = request;
        if copy_storage.len() != COPY_STORAGE_BYTES || arena.len() != 4 * HALF_BYTES {
            return Err(TransferError::ExplicitStorage);
        }
        self.verify_stopped().map_err(TransferError::Stop)?;
        let source = &frame.as_bytes().as_chunks::<ROW_BYTES>().0[..STREAM_ROWS];
        let phase = FusedPhase::new(0).ok_or(TransferError::ExplicitEncoding)?;
        let reference = GrayPhase::new(0).ok_or(TransferError::ExplicitEncoding)?;
        #[cfg(feature = "explicit-input-controls")]
        static mut COMPACT_TABLES: CompactTables = CompactTables::EMPTY;
        #[cfg(feature = "explicit-input-controls")]
        let (compact, compact_prepare_us) = if input.compact() {
            if compact_storage.len() != crate::COMPACT_STORAGE_BYTES {
                return Err(TransferError::ExplicitStorage);
            }
            let rows = compact_storage.as_chunks_mut::<DRIVE_ROW_BYTES>().0;
            let start = now_us();
            if input.compact_lut4() {
                // SAFETY: explicit_inner permanently claims this one-shot
                // experiment before any access. Only PRO initializes the
                // table; after preparation both cores only read it.
                unsafe { (*core::ptr::addr_of_mut!(COMPACT_TABLES)).prepare() };
            }
            for (row, dest) in source.iter().zip(rows.iter_mut()) {
                reference.encode(black_box(row), dest);
            }
            (Some(&*rows), elapsed(start)?)
        } else {
            (None, 0)
        };

        let start = now_us();
        let mut logical = [0; DRIVE_ROW_BYTES];
        for (row, dest) in source
            .iter()
            .zip(copy_storage.as_chunks_mut::<ROW_STREAM_BYTES>().0)
        {
            // Validate compact expansion against the independent fused path
            // from original Gray4, including every tail and timing guard.
            #[cfg(feature = "explicit-input-controls")]
            if compact.is_some() {
                initialize_tail(dest);
                phase.fill_active(row, dest);
                continue;
            }
            reference.encode(row, &mut logical);
            encode_drive(&logical, dest);
        }
        let copy_prepare_us = elapsed(start)?;
        let expanded = &*copy_storage;
        #[cfg(not(feature = "explicit-input-controls"))]
        let source = SourceRows::Gray(source);
        #[cfg(feature = "explicit-input-controls")]
        let (source, expanded, stage_us) = {
            let range = input.range();
            let expanded = &expanded[range.start * ROW_STREAM_BYTES..range.end * ROW_STREAM_BYTES];
            let base = match compact {
                Some(rows) => SourceRows::Compact(&rows[range]),
                None => SourceRows::Gray(&source[range]),
            };
            let (base, stage_us) = if input.sram_staged() {
                #[repr(align(32))]
                struct Window([u8; ROW_BYTES * 32]);
                static mut STAGED: Window = Window([0; ROW_BYTES * 32]);
                // SAFETY: explicit_inner permanently claims this path once
                // before calling stream_matrix. After this copy only shared
                // static references escape, including on worker timeout.
                let staged = unsafe { &mut *core::ptr::addr_of_mut!(STAGED.0) };
                let original = match base {
                    SourceRows::Gray(rows) => rows.as_flattened(),
                    SourceRows::Compact(rows) => rows.as_flattened(),
                    _ => return Err(TransferError::ExplicitStorage),
                };
                let staged = staged
                    .get_mut(..original.len())
                    .ok_or(TransferError::ExplicitStorage)?;
                let start = now_us();
                staged.copy_from_slice(black_box(original));
                let stage_us = elapsed(start)?;
                if black_box(&staged[..]) != original {
                    return Err(TransferError::ExplicitEncoding);
                }
                let frozen = match base {
                    SourceRows::Gray(_) => SourceRows::Gray(staged.as_chunks().0),
                    SourceRows::Compact(_) => SourceRows::Compact(staged.as_chunks().0),
                    _ => return Err(TransferError::ExplicitStorage),
                };
                (frozen, stage_us)
            } else {
                (base, 0)
            };
            let selected = match input.kernel() {
                Some(kernel) => {
                    use crate::explicit_frame::word::WordTables;
                    static mut TABLES: WordTables = WordTables::EMPTY;
                    // SAFETY: explicit_inner permanently claims this one-shot
                    // experiment before any access. Only PRO initializes the
                    // tables. After publication both cores only read them,
                    // including if the worker outlives a failed trial.
                    let tables = unsafe { &mut *core::ptr::addr_of_mut!(TABLES) };
                    if kernel.positioned() {
                        tables.prepare(&phase);
                    }
                    let rows = match base {
                        SourceRows::Gray(rows) => rows,
                        _ => return Err(TransferError::ExplicitStorage),
                    };
                    SourceRows::Words(rows, kernel, tables)
                }
                None => match (base, compact) {
                    (SourceRows::Compact(rows), Some(_)) if input.compact_lut4() => {
                        // SAFETY: prepared above within the same one-shot
                        // claim; no further writes occur after publication.
                        let tables = unsafe { &*core::ptr::addr_of!(COMPACT_TABLES) };
                        SourceRows::CompactWords(rows, tables)
                    }
                    (base, _) => base,
                },
            };
            (selected, expanded, stage_us)
        };
        let inputs = Inputs {
            #[cfg(feature = "explicit-input-controls")]
            input,
            source,
            expanded,
            phase,
        };
        // SAFETY: explicit_inner permanently claims this one-shot path before
        // entry and only PRO writes this report. No reference escapes on error.
        let report: &'static mut StreamReport =
            unsafe { &mut *core::ptr::addr_of_mut!(STREAM_REPORT) };
        report.copy_prepare_us = copy_prepare_us;
        #[cfg(feature = "explicit-input-controls")]
        {
            report.input = input;
            report.stage_us = stage_us;
            report.compact_prepare_us = compact_prepare_us;
        }
        report.dual_requested = worker.is_some();
        report.trials = [None; 21];
        let (a, b) = arena.split_at_mut(2 * HALF_BYTES);
        let (al, ar) = a.split_at_mut(HALF_BYTES);
        let (bl, br) = b.split_at_mut(HALF_BYTES);
        let mut slots = [Slot::new(al, ar), Slot::new(bl, br)];
        let mut index = 0;
        // Run all single-core cases while APP waits for jobs.
        for kind in StreamKind::ALL.into_iter().filter(|kind| !kind.dual()) {
            for rows in STREAM_SIZES {
                report.trials[index] =
                    Some(self.stream_trial(kind, rows, &inputs, &mut slots, descriptors)?);
                index += 1;
            }
        }
        if worker.is_some() {
            let result = (|| {
                for kind in StreamKind::ALL.into_iter().filter(|kind| kind.dual()) {
                    for rows in STREAM_SIZES {
                        report.trials[index] = Some(self.stream_trial(
                            kind,
                            rows,
                            &inputs,
                            &mut slots,
                            descriptors,
                        )?);
                        index += 1;
                    }
                }
                MAIL.state.store(EXIT, Ordering::Release);
                wait_state(EXITED)
            })();
            // The demo retains the guard. On failure abandon all static
            // storage, even if APP is still completing an outstanding job.
            result?;
        }
        Ok(&*report)
    }

    fn stream_trial(
        &mut self,
        kind: StreamKind,
        rows: usize,
        inputs: &Inputs<'_>,
        slots: &mut [Slot; 2],
        descriptors: &mut [DmaDescriptor],
    ) -> Result<StreamTrial, TransferError> {
        self.verify_stopped().map_err(TransferError::Stop)?;
        let blocks = STREAM_ROWS / rows;
        for slot in slots.iter_mut() {
            slot.initialize()?;
        }
        let mut report = StreamTrial::new(kind, rows);
        // Verify every block in a separate pass, without DMA. Also
        // verify the last actual timed buffer(s) after verified stop.
        let validation_start = now_us();
        for index in 0..blocks {
            let slot = &mut slots[index % 2];
            inputs.fill(slot, index, rows, kind)?;
            slot.verify(inputs.block(index, rows).1, kind)?;
        }
        report.validation_us = elapsed(validation_start)?;

        let start = now_us();
        let (fill, wait) = inputs.fill(&mut slots[0], 0, rows, kind)?;
        report.initial_fill_us = fill;
        report.core_wait_us = wait;
        report.max_core_wait_us = wait;
        let mut last_stop = None;
        for index in 0..blocks {
            let slot = if kind == StreamKind::Prefilled {
                0
            } else {
                index % 2
            };
            let dma_start = if kind.dma() {
                let start = now_us();
                self.verify_stopped().map_err(TransferError::Stop)?;
                reset_stopped();
                let descriptor = slots[slot].prepare(rows, descriptors)?;
                let dma_start = self.start_chain(descriptor)?.start;
                let start_us = elapsed(start)?;
                report.start_us += start_us;
                report.max_start_us = report.max_start_us.max(start_us);
                if let Some(stop) = last_stop {
                    let handoff = dma_start
                        .checked_sub(stop)
                        .ok_or(TransferError::Poll(PollError::ClockRegressed))?;
                    report.max_handoff_us = report.max_handoff_us.max(handoff);
                }
                Some(dma_start)
            } else {
                None
            };
            if kind != StreamKind::Prefilled && index + 1 < blocks {
                // Only the inactive slot is mutated, with a unique
                // reference transferred to the worker in dual modes.
                let (refill, wait) = inputs.fill(&mut slots[1 - slot], index + 1, rows, kind)?;
                report.refill_count += 1;
                report.refill_us += refill;
                report.max_refill_us = report.max_refill_us.max(refill);
                report.core_wait_us += wait;
                report.max_core_wait_us = report.max_core_wait_us.max(wait);
                if dma_start.is_some() {
                    let regs = I2S1::regs();
                    if regs.int_raw().read().out_total_eof().bit_is_set()
                        && regs.state().read().tx_idle().bit_is_set()
                    {
                        report.already_idle_after_refill += 1;
                    }
                }
            }
            if let Some(dma_start) = dma_start {
                let start = now_us();
                let observed = self.finish_chain(dma_start)?;
                report.dma_observed_us += observed;
                report.max_dma_observed_us = report.max_dma_observed_us.max(observed);
                let wait = elapsed(start)?;
                report.wait_us += wait;
                report.max_wait_us = report.max_wait_us.max(wait);
                report.dma_blocks += 1;
                last_stop = Some(now_us());
            }
        }
        report.elapsed_us = elapsed(start)?;
        let validation_start = now_us();
        if kind == StreamKind::Prefilled {
            slots[0].verify(inputs.block(0, rows).1, kind)?;
        } else {
            for index in blocks - 2..blocks {
                slots[index % 2].verify(inputs.block(index, rows).1, kind)?;
            }
        }
        report.validation_us += elapsed(validation_start)?;
        Ok(report)
    }
}

#[cfg(feature = "explicit-input-controls")]
mod cycle;
#[cfg(feature = "explicit-optical-demo")]
mod optical;
