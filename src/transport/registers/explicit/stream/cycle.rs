// SPDX-License-Identifier: Apache-2.0
//! Terminal detached qualification. No pad routing, SPV writes or power.
use super::super::CycleStatus;
use super::super::{delay_one_microsecond, reset_stopped_cycles};
use super::{Half, Slot, TransferError, WordTables, elapsed, now_us};
use crate::{
    Frame, HEIGHT, ROW_BYTES,
    explicit_frame::{
        FusedPhase, Plan, ROW_STREAM_BYTES, STAGED_BYTES, cadence::*, encode_drive,
        word::WordKernel,
    },
    refresh_plan::{FULL_FRAMES, FrameStep, full_step},
    timing::{self, Step},
    transport::DetachedScan,
    waveform::DRIVE_ROW_BYTES,
};
use TransferError::{ExplicitEncoding as Encoding, ExplicitStorage as Storage};
use esp_hal::{delay::Delay, dma::DmaDescriptor, peripherals::I2S1};

const HALF: usize = BLOCK_ROWS / 2 * ROW_STREAM_BYTES;
const _: () = assert!(HEIGHT.is_multiple_of(BLOCK_ROWS) && BLOCK_ROWS.is_multiple_of(2));

pub(super) fn fill(
    slot: &mut Slot,
    source: &[[u8; ROW_BYTES]],
    phase: &FusedPhase,
    tables: &WordTables,
) -> Result<(), TransferError> {
    let right = slot.right.as_deref_mut().ok_or(Storage)?;
    let rows = slot
        .left
        .as_chunks_mut::<ROW_STREAM_BYTES>()
        .0
        .iter_mut()
        .chain(right.as_chunks_mut::<ROW_STREAM_BYTES>().0);
    if source.len() != BLOCK_ROWS {
        return Err(Storage);
    }
    for (input, row) in source.iter().zip(rows) {
        WordKernel::Positioned4
            .fill(phase, tables, input, row)
            .ok_or(Encoding)?;
    }
    Ok(())
}

// Preserve programmed vertical and settle guards. Edges remain virtual.
fn guards(steps: &[Step]) {
    for step in steps {
        if let Step::WaitUs(us) = step {
            Delay::new().delay_micros(*us);
        }
    }
}

impl DetachedScan<'_> {
    pub(in crate::transport::registers::explicit) fn detached_cycle(
        &mut self,
        frame: Frame<'_>,
        arena: Half,
        descriptors: &mut [DmaDescriptor],
        mut boundary: impl FnMut() -> bool,
        prefill: bool,
    ) -> Result<CycleReport, TransferError> {
        let cadence = ImageCadence::new(PROVISIONAL_IMAGE_EXTRA_PAIRS).ok_or(Storage)?;
        let source = frame.as_bytes().as_chunks::<ROW_BYTES>().0;
        if source.len() != HEIGHT || arena.len() < 4 * HALF + cadence.extra_bytes() {
            return Err(Storage);
        }
        let (a, rest) = arena.split_at_mut(2 * HALF);
        let (b, timing) = rest.split_at_mut(2 * HALF);
        let (al, ar) = a.split_at_mut(HALF);
        let (bl, br) = b.split_at_mut(HALF);
        let mut slots = [Slot::new(al, ar), Slot::new(bl, br)];
        fill_timing(timing, cadence).ok_or(Storage)?;
        let base = timing.as_mut_ptr();
        static mut TABLES: WordTables = WordTables::EMPTY;
        // SAFETY: explicit_inner has permanently acquired CLAIMED before
        // entry. Only this PRO invocation accesses this static, never DMA.
        let tables = unsafe { &mut *core::ptr::addr_of_mut!(TABLES) };
        let mut report = CycleReport {
            min_margin_us: u64::MAX,
            uniform_range_us: [u64::MAX, 0],
            image_range_us: [u64::MAX, 0],
            ..Default::default()
        };
        let session = now_us();
        for index in 0..FULL_FRAMES {
            self.verify_stopped().map_err(TransferError::Stop)?;
            if !boundary() {
                return Err(TransferError::CycleControl(index));
            }
            let frame_start = now_us();
            let phase = match full_step(index).ok_or(Encoding)? {
                FrameStep::Uniform(byte) => {
                    let row = slots[0]
                        .left
                        .first_chunk_mut::<ROW_STREAM_BYTES>()
                        .ok_or(Storage)?;
                    encode_drive(&[byte; DRIVE_ROW_BYTES], row);
                    None
                }
                FrameStep::Image(n) => {
                    let phase = FusedPhase::new(n).ok_or(Encoding)?;
                    tables.prepare(&phase);
                    for slot in &mut slots {
                        slot.initialize()?;
                    }
                    fill(&mut slots[0], &source[..BLOCK_ROWS], &phase, tables)?;
                    Some(phase)
                }
            };
            guards(timing::FRAME_START);
            let image = phase.is_some();
            let blocks = if image { HEIGHT / BLOCK_ROWS } else { 1 };
            let mut last_stop = None;
            let mut origin = None;
            for block in 0..blocks {
                let fault = |reason, us| TransferError::CycleTiming {
                    frame: index,
                    block,
                    reason,
                    us,
                };
                self.verify_stopped().map_err(TransferError::Stop)?;
                reset_stopped_cycles();
                let (active, inactive) = if block % 2 == 0 {
                    let [a, b] = &mut slots;
                    (a, b)
                } else {
                    let [a, b] = &mut slots;
                    (b, a)
                };
                let (descriptor, count) = if image {
                    (
                        active.prepare_paced(
                            BLOCK_ROWS,
                            descriptors,
                            base,
                            cadence.extra_bytes(),
                        )?,
                        BLOCK_ROWS * 2,
                    )
                } else {
                    (
                        super::super::prepare(
                            Plan::Uniform720,
                            &mut active.left[..STAGED_BYTES],
                            descriptors,
                        )?,
                        HEIGHT,
                    )
                };
                let expected = descriptors.as_ptr().wrapping_add(count - 1) as u32;
                // Schedule link submissions from the first block, never from
                // the previous completion. No catch-up after a missed slot.
                let target = block as u64 * SLOT_US;
                let launch = self.start_checked_with(
                    descriptor,
                    || {
                        let Some(first) = origin else {
                            return Ok(now_us());
                        };
                        let now = now_us();
                        let since = now.checked_sub(first).ok_or(fault(TimingFault::Clock, 0))?;
                        if launch_wait(since, target).map_err(|why| fault(why, since))?
                            == LaunchWait::Ready
                        {
                            return Ok(now);
                        }
                        // Short finite spin, even if the clock freezes.
                        for _ in 0..100_000 {
                            let now = now_us();
                            let since =
                                now.checked_sub(first).ok_or(fault(TimingFault::Clock, 0))?;
                            if since >= target {
                                spin_result(since, target).map_err(|why| fault(why, since))?;
                                return Ok(now);
                            }
                            core::hint::spin_loop();
                        }
                        let actual = elapsed(first)?;
                        Err(fault(TimingFault::Handoff, actual))
                    },
                    |start| {
                        if let (Some(first), Some(stop)) = (origin, last_stop) {
                            let (late, gap) = launch_offsets(first, stop, target, start)
                                .map_err(|why| fault(why, start.saturating_sub(first)))?;
                            report.max_late_us = report.max_late_us.max(late);
                            report.max_handoff_us = report.max_handoff_us.max(gap);
                        }
                        Ok(())
                    },
                    delay_one_microsecond,
                )?;
                let start = launch.start;
                origin.get_or_insert(start);
                if observe_launch(prefill, index, block, blocks) {
                    // Capture before touching PSRAM. A later stop request
                    // clears TX_START and can itself change TX_IDLE.
                    let regs = I2S1::regs();
                    let launched = CycleStatus::capture(
                        regs.int_raw().read().bits(),
                        regs.state().read().bits(),
                    );
                    let mut progress = ProgressWatch::new(launched.current);
                    let mut sample = |refill_us| {
                        let raw = regs.int_raw().read();
                        if raw.out_dscr_err().bit_is_set() {
                            return Err(TransferError::Poll(
                                crate::dma_poll::PollError::Descriptor,
                            ));
                        }
                        let used = elapsed(start)?;
                        let current = regs.outlink_dscr().read().bits();
                        let remaining = progress
                            .observe(used, raw.out_total_eof().bit_is_set(), current)
                            .map_err(|reason| TransferError::CycleRefill {
                                frame: index,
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
                            })?;
                        Ok((used, remaining))
                    };
                    if prefill {
                        observe_prefill(
                            || sample(0).map(|(used, _)| used),
                            fault(TimingFault::Clock, 0),
                        )?;
                    } else {
                        let phase = phase.as_ref().ok_or(Encoding)?;
                        let begin = now_us();
                        fill(
                            inactive,
                            &source[(block + 1) * BLOCK_ROWS..(block + 2) * BLOCK_ROWS],
                            phase,
                            tables,
                        )?;
                        let refill_us = elapsed(begin)?;
                        report.max_refill_us = report.max_refill_us.max(refill_us);
                        let (_, remaining) = sample(refill_us)?;
                        report.min_margin_us = report.min_margin_us.min(remaining);
                    }
                }
                let (complete, _) = self.finish_chain_observed(start, |_| {})?;
                last_stop = Some(now_us());
                let observed = I2S1::regs().out_eof_des_addr().read().bits();
                if observed != expected {
                    return Err(TransferError::EofDescriptor { expected, observed });
                }
                completion(complete, image).map_err(|why| fault(why, complete))?;
                report.blocks += 1;
                if prefill && image {
                    // Terminal control only. Never submit the unfilled slot
                    // or count this one block as a completed image frame.
                    guards(timing::FRAME_SETTLE);
                    if !boundary() {
                        return Err(TransferError::CycleControl(index));
                    }
                    report.elapsed_us = elapsed(session)?;
                    if report.elapsed_us >= 15_000_000 {
                        return Err(fault(TimingFault::Session, report.elapsed_us));
                    }
                    report.prefill_complete_us = Some(complete);
                    report.min_margin_us = 0;
                    report.image_range_us = [0, 0];
                    return Ok(report);
                }
            }
            guards(timing::FRAME_SETTLE);
            let duration = elapsed(frame_start)?;
            let range = if image {
                &mut report.image_range_us
            } else {
                &mut report.uniform_range_us
            };
            range[0] = range[0].min(duration);
            range[1] = range[1].max(duration);
            if !boundary() {
                return Err(TransferError::CycleControl(index));
            }
            report.elapsed_us = elapsed(session)?;
            if report.elapsed_us >= 15_000_000 {
                return Err(TransferError::CycleTiming {
                    frame: index,
                    block: blocks,
                    reason: TimingFault::Session,
                    us: report.elapsed_us,
                });
            }
            report.frames += 1;
        }
        Ok(report)
    }
}
