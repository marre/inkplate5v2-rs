// SPDX-License-Identifier: Apache-2.0
//! Experimental phase-major encoded image, for CPU-only diagnostics.
use crate::{Frame, HEIGHT, ROW_BYTES, scanline::{DMA_ROW_BYTES, pack_gray_row}, waveform::{DRIVE_ROW_BYTES, GrayPhase, PHASES}};

pub const ENCODED_BYTES: usize = (PHASES - 1) * HEIGHT * DMA_ROW_BYTES;

/// Encode the eight image-dependent phases. The constant final phase is omitted.
pub fn encode(frame: Frame<'_>, output: &mut [u8]) -> bool {
    if output.len() != ENCODED_BYTES {
        return false;
    }
    let mut logical = [0; DRIVE_ROW_BYTES];
    for (index, phase_bytes) in output.chunks_exact_mut(HEIGHT * DMA_ROW_BYTES).enumerate() {
        let phase = GrayPhase::new(index).expect("fixed phase");
        for (row, dest) in frame.as_bytes().as_chunks::<ROW_BYTES>().0.iter().zip(phase_bytes.as_chunks_mut::<DMA_ROW_BYTES>().0) {
            phase.encode(row, &mut logical);
            pack_gray_row(&logical, dest);
        }
    }
    true
}
