// SPDX-License-Identifier: Apache-2.0

//! Physical row layout for the classic ESP32 I2S1 parallel transport.
//!
//! The ED052TC4 scans from right to left. The configured FIFO exchanges
//! 16-bit halves within each 32-bit word. Keep that transformation separate
//! from logical shade encoding. A grayscale row ends with 16 skip bytes.

use crate::waveform::DRIVE_ROW_BYTES;

pub(crate) const PAD_BYTES: usize = 16;
pub(crate) const DMA_ROW_BYTES: usize = DRIVE_ROW_BYTES + PAD_BYTES;

pub(crate) const fn reverse_pixels(byte: u8) -> u8 {
    // Exchange adjacent two-bit fields, then exchange the two nibbles.
    let pairs = ((byte & 0x33) << 2) | ((byte & 0xcc) >> 2);
    pairs.rotate_left(4)
}

/// Packs a logical left-to-right drive row into DMA memory.
/// The caller must set the DMA transfer length to exactly DMA_ROW_BYTES.
pub(crate) fn pack_gray_row(logical: &[u8; DRIVE_ROW_BYTES], dma: &mut [u8; DMA_ROW_BYTES]) {
    for (wire_index, &byte) in logical.iter().rev().enumerate() {
        dma[wire_index ^ 2] = reverse_pixels(byte);
    }
    dma[DRIVE_ROW_BYTES..].fill(0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        ROW_BYTES, WIDTH,
        waveform::{GrayPhase, PHASES},
    };

    #[test]
    fn asymmetric_word_and_row_boundary() {
        let mut logical = [0; DRIVE_ROW_BYTES];
        logical[0..4].copy_from_slice(&[0x1b, 0x55, 0xaa, 0x00]);
        logical[DRIVE_ROW_BYTES - 4..].copy_from_slice(&[0x00, 0xaa, 0x55, 0x1b]);
        let mut dma = [0xff; DMA_ROW_BYTES];
        pack_gray_row(&logical, &mut dma);
        assert_eq!(&dma[..4], &[0xaa, 0, 0xe4, 0x55]);
        assert_eq!(
            &dma[DRIVE_ROW_BYTES - 4..DRIVE_ROW_BYTES],
            &[0x55, 0xe4, 0, 0xaa]
        );
        assert_eq!(&dma[DRIVE_ROW_BYTES..], &[0; PAD_BYTES]);
    }

    #[test]
    fn every_pixel_position_and_drive_code() {
        // Decode the simulated hardware output one pixel at a time rather
        // than using the packing algorithm to build the expected bytes.
        for x in 0..WIDTH {
            for code in 1..=3 {
                let mut logical = [0; DRIVE_ROW_BYTES];
                logical[x / 4] = code << (6 - 2 * (x % 4));
                let mut dma = [0xff; DMA_ROW_BYTES];
                pack_gray_row(&logical, &mut dma);
                let mut count = 0;
                for (word_index, word) in dma.as_chunks::<4>().0.iter().enumerate() {
                    for (lane, &memory_index) in [2, 3, 0, 1].iter().enumerate() {
                        let byte = word[memory_index];
                        for p in 0..4 {
                            let actual = (byte >> (6 - 2 * p)) & 3;
                            if actual != 0 {
                                assert_eq!(actual, code);
                                assert_eq!(word_index * 16 + lane * 4 + p, WIDTH - 1 - x);
                                count += 1;
                            }
                        }
                    }
                }
                assert_eq!(count, 1);
            }
        }
    }

    #[test]
    fn encoder_and_packer_keep_skip_padding() {
        let row = [0x17; ROW_BYTES];
        for phase in 0..PHASES {
            let mut logical = [0; DRIVE_ROW_BYTES];
            let mut dma = [0xff; DMA_ROW_BYTES];
            GrayPhase::new(phase).unwrap().encode(&row, &mut logical);
            pack_gray_row(&logical, &mut dma);
            assert_eq!(&dma[DRIVE_ROW_BYTES..], &[0; PAD_BYTES]);
            if phase == PHASES - 1 {
                assert_eq!(dma, [0; DMA_ROW_BYTES]);
            }
        }
    }
}
