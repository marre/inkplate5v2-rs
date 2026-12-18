// SPDX-License-Identifier: Apache-2.0

//! Logical grayscale encoding, independent of ESP32 FIFO ordering.

mod inkplate5v2;

#[cfg(any(test, all(feature = "demo", target_arch = "xtensa")))]
pub(crate) mod bench;

#[cfg(any(test, all(feature = "demo", target_arch = "xtensa")))]
pub(crate) mod lut_bench;

use crate::{ROW_BYTES, WIDTH};
use inkplate5v2::GRAYSCALE_WAVEFORM;

pub(crate) const PHASES: usize = GRAYSCALE_WAVEFORM.len();
pub(crate) const DRIVE_ROW_BYTES: usize = WIDTH / 4;

// Fixed native geometry: eight source bytes become four drive bytes.
const _: () = assert!(ROW_BYTES == DRIVE_ROW_BYTES * 2 && DRIVE_ROW_BYTES.is_multiple_of(4));

#[cfg(feature = "encoded-demo")]
pub(crate) fn pixel_code(phase: usize, shade: usize) -> u8 {
    GRAYSCALE_WAVEFORM[phase][shade / 2]
}

pub(crate) fn pair_codes(phase: usize) -> Option<[u8; 256]> {
    let codes = GRAYSCALE_WAVEFORM.get(phase)?;
    Some(core::array::from_fn(|byte| {
        let left = codes[byte >> 5];
        let right = codes[(byte >> 1) & 7];
        (left << 2) | right
    }))
}

/// Precomputed positioned drive codes for two Gray4 pixels.
/// The physical shade is the upper three bits of each logical Gray4 level.
pub(crate) struct GrayPhase {
    high: [u8; 256],
    low: [u8; 256],
}

impl GrayPhase {
    pub(crate) fn new(phase: usize) -> Option<Self> {
        let low = pair_codes(phase)?;
        Some(Self {
            high: low.map(|pair| pair << 4),
            low,
        })
    }

    /// Convert one native image row into logical, left-to-right drive bytes.
    ///
    /// Within each output byte, the leftmost pixel occupies bits 7:6.
    /// This is deliberately not the I2S DMA buffer layout. Physical scan
    /// direction, FIFO ordering and 16 padding bytes are transport concerns.
    pub(crate) fn encode(&self, source: &[u8; ROW_BYTES], destination: &mut [u8; DRIVE_ROW_BYTES]) {
        // Use the direct stores measured in #48, not the slower array-wide
        // index conversion and output construction from #47.
        for (input, output) in source
            .as_chunks::<8>()
            .0
            .iter()
            .zip(destination.as_chunks_mut::<4>().0)
        {
            output[0] = self.high[usize::from(input[0])] | self.low[usize::from(input[1])];
            output[1] = self.high[usize::from(input[2])] | self.low[usize::from(input[3])];
            output[2] = self.high[usize::from(input[4])] | self.low[usize::from(input[5])];
            output[3] = self.high[usize::from(input[6])] | self.low[usize::from(input[7])];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_invalid_phases() {
        assert!(GrayPhase::new(PHASES).is_none());
        assert!(GrayPhase::new(usize::MAX).is_none());
    }

    #[test]
    fn exhaustive_logical_quad_mapping() {
        let mut row = [0; ROW_BYTES];
        let mut encoded = [0; DRIVE_ROW_BYTES];
        for (phase, codes) in GRAYSCALE_WAVEFORM.iter().enumerate() {
            let encoder = GrayPhase::new(phase).unwrap();
            // Exercise every possible four-pixel combination, batching into rows.
            for start in (0..65536_usize).step_by(DRIVE_ROW_BYTES) {
                let count = (65536 - start).min(DRIVE_ROW_BYTES);
                for (i, pair) in row
                    .as_chunks_mut::<2>()
                    .0
                    .iter_mut()
                    .take(count)
                    .enumerate()
                {
                    let value = (start + i) as u16;
                    pair.copy_from_slice(&value.to_be_bytes());
                }
                encoder.encode(&row, &mut encoded);
                for (i, &actual) in encoded.iter().take(count).enumerate() {
                    let value = start + i;
                    let mut expected = 0;
                    for shift in [12, 8, 4, 0] {
                        let logical = (value >> shift) & 15;
                        expected = (expected << 2) | codes[logical / 2];
                    }
                    assert_eq!(actual, expected, "phase {phase}, pixels {value:04x}");
                }
            }
        }
    }

    #[test]
    fn white_and_final_phase_are_skip() {
        let mut encoded = [0xff; DRIVE_ROW_BYTES];
        for phase in 0..PHASES {
            GrayPhase::new(phase)
                .unwrap()
                .encode(&[0xff; ROW_BYTES], &mut encoded);
            assert_eq!(encoded, [0; DRIVE_ROW_BYTES]);
        }
        GrayPhase::new(PHASES - 1)
            .unwrap()
            .encode(&[0x01; ROW_BYTES], &mut encoded);
        assert_eq!(encoded, [0; DRIVE_ROW_BYTES]);
    }
}
