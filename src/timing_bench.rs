// SPDX-License-Identifier: Apache-2.0

//! CPU-only PSRAM expansion benchmark. No DMA channel or power access.

use crate::{
    Frame, HEIGHT, ROW_BYTES,
    compact_phase::{BLOCK_ROWS, COMPACT_BYTES, encode},
    dma_timing::{
        EXPLICIT_LUT, EXPLICIT_ROW_BYTES, NATIVE_ROW_BYTES, expand_explicit, expand_native,
        pack_explicit_row, pack_native_row,
    },
    waveform::{DRIVE_ROW_BYTES, GrayPhase, PHASES},
};
use core::hint::black_box;
use esp_hal::time::Instant;

pub const TIMING_BLOCK_BYTES: usize = BLOCK_ROWS * EXPLICIT_ROW_BYTES;

#[derive(Clone, Copy, Debug, Default)]
pub struct ExpansionTiming {
    pub total_us: u64,
    pub max_block_us: u64,
}

#[derive(Debug)]
pub struct TimingBenchmark {
    pub compact_bytes: usize,
    pub prepare_us: u64,
    pub rows_per_trial: usize,
    pub rows_per_block: usize,
    // Columns: native direct, native cached, explicit direct, explicit cached.
    pub trials: [[ExpansionTiming; 4]; 3],
}

// Independent comparison with the ordinary scalar timing-word packers.
// Done outside all measured intervals, using the original framebuffer.
fn verify(frame: Frame<'_>, compact: &[u8], lut: &[[u8; 4]; 256]) -> bool {
    let mut logical = [0; DRIVE_ROW_BYTES];
    let mut native = [0; NATIVE_ROW_BYTES];
    let mut expected_native = [0; NATIVE_ROW_BYTES];
    let mut explicit = [0; EXPLICIT_ROW_BYTES];
    let mut expected_explicit = [0; EXPLICIT_ROW_BYTES];
    for (index, phase) in compact.chunks_exact(HEIGHT * DRIVE_ROW_BYTES).enumerate() {
        let encoder = GrayPhase::new(index).expect("fixed image phase");
        for (source, wire) in frame
            .as_bytes()
            .as_chunks::<ROW_BYTES>()
            .0
            .iter()
            .zip(phase.as_chunks::<DRIVE_ROW_BYTES>().0)
        {
            encoder.encode(source, &mut logical);
            pack_native_row(&logical, &mut expected_native);
            pack_explicit_row(&logical, &mut expected_explicit);
            expand_native(wire, &mut native);
            expand_explicit(wire, &mut explicit, lut);
            if native != expected_native || explicit != expected_explicit {
                return false;
            }
        }
    }
    true
}

/// Prepare and check compact bytes before any DMA starts.
pub(crate) fn prepare_compact<'a>(
    frame: Frame<'_>,
    scratch: &'a mut [u8],
) -> Option<(&'a [u8], u64)> {
    let compact = scratch.get_mut(..COMPACT_BYTES)?;
    let start = Instant::now();
    if !encode(frame, compact) {
        return None;
    }
    let prepare_us = start.elapsed().as_micros();
    let lut = black_box(EXPLICIT_LUT);
    verify(frame, compact, &lut).then_some((compact, prepare_us))
}

#[derive(Clone, Copy, Debug, Default)]
pub struct DmaTimingTrial {
    pub total_us: u64,
    pub blocks: usize,
    pub initial_fill_us: u64,
    pub fill_count: usize,
    pub refill_total_us: u64,
    pub max_refill_us: u64,
    pub max_transfer_and_refill_us: u64,
    pub dma_already_idle_after_refill: usize,
    pub start_total_us: u64,
    pub wait_total_us: u64,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct DmaTimingReport {
    pub prepare_us: u64,
    pub word_rate_mhz: u32,
    pub bytes_per_trial: usize,
    pub prefilled: DmaTimingTrial,
    pub sequential: DmaTimingTrial,
    pub overlap_direct: DmaTimingTrial,
    pub overlap_cached: DmaTimingTrial,
    pub clkm_conf: u32,
    pub sample_rate_conf: u32,
    pub fifo_conf: u32,
    pub conf2: u32,
    pub conf1: u32,
}

/// Buffers are exclusively CPU-owned; the demo passes two actual internal
/// DMA-capable allocations that are never submitted to a peripheral.
/// Scratch may reuse existing encoded-demo PSRAM storage. None on invalid
/// sizes or failed equivalence; this cannot authorize a refresh.
pub fn run(
    frame: Frame<'_>,
    scratch: &mut [u8],
    a: &mut [u8],
    b: &mut [u8],
) -> Option<TimingBenchmark> {
    let compact = scratch.get_mut(..COMPACT_BYTES)?;
    if a.len() != TIMING_BLOCK_BYTES || b.len() != TIMING_BLOCK_BYTES {
        return None;
    }
    let start = Instant::now();
    if !encode(frame, compact) {
        return None;
    }
    let prepare_us = start.elapsed().as_micros();
    // Materialize a local table before measurement. Linked placement and
    // generated stores still need inspection on the actual target.
    let lut = black_box(EXPLICIT_LUT);
    if !verify(frame, compact, &lut) {
        return None;
    }

    let mut trials = [[ExpansionTiming::default(); 4]; 3];
    let mut cached = [0; DRIVE_ROW_BYTES];
    for (trial, result) in trials.iter_mut().enumerate() {
        for offset in 0..4 {
            let mode = (trial + offset) % 4;
            let row_bytes = if mode < 2 {
                NATIVE_ROW_BYTES
            } else {
                EXPLICIT_ROW_BYTES
            };
            let mut max_block_us = 0;
            let start = Instant::now();
            for (index, block) in compact
                .chunks_exact(BLOCK_ROWS * DRIVE_ROW_BYTES)
                .enumerate()
            {
                let dest = if index % 2 == 0 { &mut *a } else { &mut *b };
                let dest = &mut dest[..BLOCK_ROWS * row_bytes];
                let block_start = Instant::now();
                for (wire, row) in block
                    .as_chunks::<DRIVE_ROW_BYTES>()
                    .0
                    .iter()
                    .zip(dest.chunks_exact_mut(row_bytes))
                {
                    let wire = if mode % 2 == 1 {
                        cached.copy_from_slice(black_box(wire));
                        black_box(&cached)
                    } else {
                        black_box(wire)
                    };
                    if mode < 2 {
                        expand_native(wire, row.try_into().expect("fixed row"));
                    } else {
                        expand_explicit(wire, row.try_into().expect("fixed row"), &lut);
                    }
                }
                black_box(&*dest);
                max_block_us = max_block_us.max(block_start.elapsed().as_micros());
            }
            result[mode] = ExpansionTiming {
                total_us: start.elapsed().as_micros(),
                max_block_us,
            };
        }
    }
    Some(TimingBenchmark {
        compact_bytes: COMPACT_BYTES,
        prepare_us,
        rows_per_trial: (PHASES - 1) * HEIGHT,
        rows_per_block: BLOCK_ROWS,
        trials,
    })
}
