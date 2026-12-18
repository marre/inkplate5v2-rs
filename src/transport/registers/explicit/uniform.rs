// SPDX-License-Identifier: Apache-2.0

//! Logic-only explicit uniform chain adapter. Runs one finite chain on
//! already-routed, powered-idle pads; never touches bias or OE.

use super::super::TransferError;
use super::{claim_storage, configure, prepare, reset_stopped};
use crate::{
    explicit_frame::{
        ROW_STREAM_BYTES, STAGED_BYTES, encode_drive,
        uniform::{
            I2sProgress, Progress, ProgressSample, TAP_LANE_MASK, UniformCounts, UniformPlan,
        },
    },
    power::lifecycle::{diagnostic::DiagnosticScan, uniform::UniformLogicScan},
    row_attempt::{Failure, TransferState},
    transport::{ScanError, ScanSlot},
    waveform::DRIVE_ROW_BYTES,
};
use core::sync::atomic::Ordering;

/// CPU-observed levels of the five input-enabled routed lanes.
/// Board map: CL GPIO0, SPH GPIO33, LE GPIO2, D0 GPIO4, D1 GPIO5.
/// Bit order matches the word bits: 0 = CL, 1 = SPH, 2 = LE, 3 = D0, 4 = D1.
fn sample_lanes() -> u8 {
    use esp_hal::peripherals::GPIO;
    let in0 = GPIO::regs().in_().read().bits();
    let in1 = GPIO::regs().in1().read().bits();
    let lanes = ((in0 & 1) as u8)
        | ((((in1 >> 1) & 1) as u8) << 1)
        | ((((in0 >> 2) & 1) as u8) << 2)
        | ((((in0 >> 4) & 1) as u8) << 3)
        | ((((in0 >> 5) & 1) as u8) << 4);
    lanes & TAP_LANE_MASK
}

/// Read-only DMA/transmitter state for diagnostics. No register writes.
fn i2s_progress() -> I2sProgress {
    use esp_hal::peripherals::I2S1;
    let regs = I2S1::regs();
    I2sProgress {
        out_link: regs.out_link().read().bits(),
        outlink_dscr: regs.outlink_dscr().read().bits(),
        outlink_dscr_bf0: regs.outlink_dscr_bf0().read().bits(),
        outlink_dscr_bf1: regs.outlink_dscr_bf1().read().bits(),
        out_eof_des: regs.out_eof_des_addr().read().bits(),
        out_eof_bfr_des: regs.out_eof_bfr_des_addr().read().bits(),
        int_raw: regs.int_raw().read().bits(),
        state: regs.state().read().bits(),
        conf: regs.conf().read().bits(),
        lc_conf: regs.lc_conf().read().bits(),
    }
}

fn run_chain(
    scan: &mut crate::transport::DetachedScan<'_>,
    plan: UniformPlan,
    probe: &mut crate::transport::probe::PadCounters<'_>,
) -> Result<(UniformCounts, u64), TransferError> {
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
    // Check the materialized list independently of Plan::entry, while
    // stopped and before handing anything to DMA. Never follow a stored
    // pointer. Only the distinct-address pairs use the second buffer.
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
        let offset =
            if matches!(plan, UniformPlan::TwoAsymmetric | UniformPlan::TwoUniform) && i == 1 {
                ROW_STREAM_BYTES
            } else {
                0
            };
        if desc.next.cast_const() != next
            || desc.buffer.cast_const() != rows.as_ptr().wrapping_add(offset)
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
    let started = match scan.start_chain(descriptor) {
        Ok(started) => started,
        Err(error) => {
            probe.set_uniform_progress(progress);
            return Err(error);
        }
    };
    let start_us = started.start;
    progress.fifo_ready_us = started.fifo_ready_us;
    progress.tx_started_us = started.tx_started_us;
    let outcome = scan.finish_chain_observed(start_us, |check| match check {
        None => progress.record_pad(sample_lanes()),
        Some(us) => {
            if progress.wants_sample() {
                let counts = probe.uniform_counts();
                progress.push_sample(ProgressSample {
                    us: us.min(u64::from(u32::MAX)) as u32,
                    counts,
                    lanes: sample_lanes(),
                });
            }
        }
    });
    if let Ok((complete_us, chain_us)) = outcome {
        progress.complete_us = complete_us.min(u64::from(u32::MAX)) as u32;
        progress.chain_us = chain_us.min(u64::from(u32::MAX)) as u32;
    }
    let counts = probe.uniform_counts();
    progress.end_i2s = i2s_progress();
    progress.end = Some(ProgressSample {
        us: progress.chain_us,
        counts,
        lanes: sample_lanes(),
    });
    probe.set_uniform_progress(progress);
    let (_, chain_us) = outcome?;
    Ok((counts, chain_us))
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
    ) -> Result<(UniformCounts, u64), ScanError> {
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
