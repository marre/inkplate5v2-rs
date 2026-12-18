// SPDX-License-Identifier: Apache-2.0

//! Logic-only explicit uniform chain adapter. Runs one finite chain on
//! already-routed, powered-idle pads; never touches bias or OE.

use super::super::TransferError;
use super::{claim_storage, configure, prepare, reset_stopped};
use crate::{
    explicit_frame::{
        ROW_STREAM_BYTES, STAGED_BYTES, encode_drive,
        uniform::{UniformCounts, UniformPlan},
    },
    power::lifecycle::{
        diagnostic::DiagnosticScan,
        uniform::{Progress, UniformLogicScan},
    },
    row_attempt::{Failure, TransferState},
    transport::{ScanError, ScanSlot},
    waveform::DRIVE_ROW_BYTES,
};
use core::sync::atomic::Ordering;

fn run_chain(
    scan: &mut crate::transport::DetachedScan<'_>,
    plan: UniformPlan,
    probe: &mut crate::transport::probe::PadCounters<'_>,
) -> Result<(UniformCounts, u64, Progress), TransferError> {
    if scan.state != TransferState::Ready || scan.routed || !scan.explicit_routed {
        return Err(TransferError::InvalidState);
    }
    scan.state = TransferState::Faulted;
    scan.verify_stopped().map_err(TransferError::Stop)?;
    reset_stopped();
    let (arena, descriptors) = claim_storage();
    let (rows, spare) = arena.split_at_mut(STAGED_BYTES);
    let row_slots = rows.as_chunks_mut::<ROW_STREAM_BYTES>().0;
    let (first, second) = plan.patterns();
    let mut logical = [first; DRIVE_ROW_BYTES];
    encode_drive(&logical, &mut row_slots[0]);
    logical.fill(second);
    encode_drive(&logical, &mut row_slots[1]);
    let descriptor = prepare(plan.plan(), rows, descriptors)?;
    // Keep slot one as a wrong-address trap. Use a disjoint immutable
    // copy for odd rows, in the existing internal DMA allocation.
    let alternate = if plan.alternating() {
        let copy = spare
            .get_mut(..ROW_STREAM_BYTES)
            .ok_or(TransferError::ExplicitStorage)?;
        if !super::in_dram(copy.as_ptr() as usize, copy.len()) {
            return Err(TransferError::ExplicitStorage);
        }
        copy.copy_from_slice(&rows[..ROW_STREAM_BYTES]);
        let address = copy.as_mut_ptr();
        for index in plan.alternate_indices() {
            descriptors
                .get_mut(index)
                .ok_or(TransferError::ExplicitStorage)?
                .buffer = address;
        }
        Some(address.cast_const())
    } else {
        None
    };
    // Check the materialized list independently of Plan::entry, while
    // stopped and before handing anything to DMA. Never follow a stored
    // pointer. The second buffer is used only by the asymmetric pair.
    let count = plan.rows();
    let list = descriptors
        .get(..count)
        .ok_or(TransferError::ExplicitStorage)?;
    let base = list.as_ptr();
    for (i, desc) in core::hint::black_box(list).iter().enumerate() {
        let last = i + 1 == count;
        let next = if last {
            core::ptr::null()
        } else {
            base.wrapping_add(i + 1)
        };
        let expected = match (count, i % 2) {
            (2, 1) => rows.as_ptr().wrapping_add(ROW_STREAM_BYTES),
            (32 | 720, 1) => alternate.ok_or(TransferError::ExplicitStorage)?,
            _ => rows.as_ptr(),
        };
        if desc.next.cast_const() != next
            || desc.buffer.cast_const() != expected
            || desc.size() != ROW_STREAM_BYTES
            || desc.len() != ROW_STREAM_BYTES
            || desc.owner() != esp_hal::dma::Owner::Dma
            || desc.flags.suc_eof() != last
        {
            return Err(TransferError::UniformDescriptor(i));
        }
    }
    // Reset and descriptor preparation happen on routed pads. An edge
    // here could otherwise mask a missing edge in the finite chain.
    let before_start = probe.uniform_counts();
    if before_start != UniformCounts::ZERO {
        return Err(TransferError::PreStartEdges(before_start));
    }
    let mut progress = Progress::default();
    let started = scan.start_chain(descriptor);
    let outcome = match started {
        Ok(start) if plan == UniformPlan::Uniform32 => scan.finish_chain_observed(start, || {
            if let Some(us) = super::now_us().checked_sub(start) {
                progress.observe(us, || {
                    let counts = probe.uniform_counts();
                    (counts.cl, counts.le)
                });
            }
        }),
        Ok(start) => scan.finish_chain(start),
        Err(error) => Err(error),
    };
    let chain_us = outcome?;
    Ok((probe.uniform_counts(), chain_us, progress))
}

impl<'d> UniformLogicScan for ScanSlot<'d> {
    type Probe = crate::transport::probe::PadCounters<'d>;

    fn configure_explicit(&mut self) -> Result<(), ScanError> {
        let scan = self.active()?;
        if scan.state != TransferState::Ready
            || scan.routed
            || scan.explicit_routed
            || scan.dma_pending
        {
            return Err(ScanError::Explicit(TransferError::InvalidState));
        }
        configure().map_err(ScanError::Explicit)
    }

    fn route_explicit_idle(&mut self) -> Result<(), ScanError> {
        self.active()?
            .route_explicit_idle()
            .map_err(ScanError::Route)
    }

    fn attach_uniform_probe(
        &mut self,
        probe: &mut crate::transport::probe::PadCounters<'d>,
    ) -> Result<(), ScanError> {
        <Self as DiagnosticScan>::attach_probe(self, probe)?;
        probe.begin_uniform_capture();
        Ok(())
    }

    fn uniform_counts(&self, probe: &Self::Probe) -> UniformCounts {
        probe.uniform_counts()
    }

    fn quiesce_uniform(&mut self, probe: &Self::Probe) -> Result<(), ScanError> {
        self.active()?
            .quiesce_uniform(probe)
            .map_err(ScanError::Route)
    }

    fn measure_uniform_chain(
        &mut self,
        plan: UniformPlan,
        probe: &mut crate::transport::probe::PadCounters<'d>,
    ) -> Result<(UniformCounts, u64, Progress), ScanError> {
        let scan = self.active()?;
        if super::CLAIMED.swap(1, Ordering::AcqRel) != 0 {
            return Err(ScanError::Explicit(TransferError::ExplicitStorage));
        }
        let result = run_chain(scan, plan, probe);
        result.map_err(|primary| {
            ScanError::Transfer(Failure {
                primary,
                stop: scan.stop(),
            })
        })
    }
}
