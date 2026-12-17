// SPDX-License-Identifier: Apache-2.0

//! Experimental phase-major, FIFO-independent wire-order drive bytes.
//! This is private CPU-side storage, never a DMA buffer or powered API.

use crate::{
    Frame, HEIGHT, ROW_BYTES,
    scanline::reverse_pixels,
    waveform::{DRIVE_ROW_BYTES, GrayPhase, PHASES},
};

pub(crate) const COMPACT_BYTES: usize = (PHASES - 1) * HEIGHT * DRIVE_ROW_BYTES;
pub(crate) const BLOCK_ROWS: usize = 8;
const _: () = assert!(HEIGHT.is_multiple_of(BLOCK_ROWS));

/// The constant ninth phase and uniform cleaning frames are not stored.
/// Caller provides the exact length; invalid size leaves output untouched.
pub(crate) fn encode(frame: Frame<'_>, output: &mut [u8]) -> bool {
    if output.len() != COMPACT_BYTES {
        return false;
    }
    let mut logical = [0; DRIVE_ROW_BYTES];
    for (index, phase_bytes) in output
        .as_chunks_mut::<{ HEIGHT * DRIVE_ROW_BYTES }>()
        .0
        .iter_mut()
        .enumerate()
    {
        let phase = GrayPhase::new(index).expect("fixed image phase");
        for (source, dest) in frame
            .as_bytes()
            .as_chunks::<ROW_BYTES>()
            .0
            .iter()
            .zip(phase_bytes.as_chunks_mut::<DRIVE_ROW_BYTES>().0)
        {
            phase.encode(source, &mut logical);
            for (byte, &code) in dest.iter_mut().zip(logical.iter().rev()) {
                *byte = reverse_pixels(code);
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    extern crate std;

    use super::*;
    use crate::{FRAME_BYTES, Framebuffer, scanline::pack_gray_row};
    use std::vec;

    #[test]
    fn all_phases_and_rows_match_existing_wire_order() {
        let mut pixels = vec![0; FRAME_BYTES];
        let mut fb = Framebuffer::new(&mut pixels).unwrap();
        for (y, row) in fb
            .as_bytes_mut()
            .as_chunks_mut::<ROW_BYTES>()
            .0
            .iter_mut()
            .enumerate()
        {
            for (x, byte) in row.iter_mut().enumerate() {
                *byte = (x as u8).wrapping_mul(13).wrapping_add(y as u8);
            }
        }
        let mut compact = vec![0xff; COMPACT_BYTES];
        assert!(encode(fb.as_frame(), &mut compact));
        assert_eq!(COMPACT_BYTES, 1_843_200);
        let mut logical = [0; DRIVE_ROW_BYTES];
        let mut old = [0; crate::scanline::DMA_ROW_BYTES];
        for (index, phase) in compact
            .as_chunks::<{ HEIGHT * DRIVE_ROW_BYTES }>()
            .0
            .iter()
            .enumerate()
        {
            let encoder = GrayPhase::new(index).unwrap();
            for (source, wire) in fb
                .as_bytes()
                .as_chunks::<ROW_BYTES>()
                .0
                .iter()
                .zip(phase.as_chunks::<DRIVE_ROW_BYTES>().0)
            {
                encoder.encode(source, &mut logical);
                pack_gray_row(&logical, &mut old);
                for (i, &byte) in wire.iter().enumerate() {
                    assert_eq!(byte, old[i ^ 2]);
                }
            }
        }
    }

    #[test]
    fn invalid_length_does_not_modify_storage() {
        let mut pixels = vec![0; FRAME_BYTES];
        let fb = Framebuffer::new(&mut pixels).unwrap();
        let mut short = [0xa5; 16];
        assert!(!encode(fb.as_frame(), &mut short));
        assert_eq!(short, [0xa5; 16]);
    }
}
