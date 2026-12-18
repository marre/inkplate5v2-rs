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
    power::lifecycle::{diagnostic::DiagnosticScan, uniform::UniformLogicScan},
    row_attempt::{Failure, TransferState},
    transport::{ScanError, ScanSlot},
    waveform::DRIVE_ROW_BYTES,
};
use core::sync::atomic::Ordering;

fn run_chain(
    scan: &mut crate::transport::DetachedScan<'_>,
    plan: UniformPlan,
    probe: &mut crate::transport::probe::PadCounters<'_>,
) -> Result<UniformCounts, TransferError> {
    if scan.state != TransferState::Ready || scan.routed || !scan.explicit_routed {
        return Err(TransferError::InvalidState);
    }
    scan.state = TransferState::Faulted;
    scan.verify_stopped().map_err(TransferError::Stop)?;
    reset_stopped();
    let (arena, descriptors) = claim_storage();
    let rows = &mut arena[..STAGED_BYTES];
    let row_slots = rows.as_chunks_mut::<ROW_STREAM_BYTES>().0;
    let (first, second) = plan.patterns();
    let mut logical = [first; DRIVE_ROW_BYTES];
    encode_drive(&logical, &mut row_slots[0]);
    logical.fill(second);
    encode_drive(&logical, &mut row_slots[1]);
    let descriptor = prepare(plan.plan(), rows, descriptors)?;
    // Reset and descriptor preparation happen on routed pads. An edge
    // here could otherwise mask a missing edge in the finite chain.
    let before_start = probe.uniform_counts();
    if before_start != UniformCounts::ZERO {
        return Err(TransferError::PreStartEdges(before_start));
    }
    let started = scan.start_chain(descriptor);
    let outcome = match started {
        Ok(start) => scan.finish_chain(start),
        Err(error) => Err(error),
    };
    outcome?;
    Ok(probe.uniform_counts())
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
    ) -> Result<UniformCounts, ScanError> {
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
