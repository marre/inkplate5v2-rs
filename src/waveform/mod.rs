// SPDX-License-Identifier: Apache-2.0

//! Logical grayscale encoding, independent of ESP32 FIFO ordering.

mod inkplate5v2;

use crate::{ROW_BYTES, WIDTH};
use inkplate5v2::GRAYSCALE_WAVEFORM;

pub(crate) const PHASES: usize = GRAYSCALE_WAVEFORM.len();
pub(crate) const DRIVE_ROW_BYTES: usize = WIDTH / 4;

// The fixed native row consists entirely of eight-input/four-output groups.
const _: () = assert!(ROW_BYTES == DRIVE_ROW_BYTES * 2 && DRIVE_ROW_BYTES.is_multiple_of(4));

/// Precomputed mappings from two Gray4 pixels to their positioned drive codes.
/// The physical shade is the upper three bits of each logical Gray4 level.
pub(crate) struct GrayPhase {
    high_pairs: [u8; 256],
    low_pairs: [u8; 256],
}

impl GrayPhase {
    pub(crate) fn new(phase: usize) -> Option<Self> {
        let codes = GRAYSCALE_WAVEFORM.get(phase)?;
        let low_pairs = core::array::from_fn(|byte| {
            let left = codes[byte >> 5];
            let right = codes[(byte >> 1) & 7];
            (left << 2) | right
        });
        let high_pairs = low_pairs.map(|pair| pair << 4);
        Some(Self {
            high_pairs,
            low_pairs,
        })
    }

    /// Convert one native image row into logical, left-to-right drive bytes.
    ///
    /// Within each output byte, the leftmost pixel occupies bits 7:6.
    /// This is deliberately not the I2S DMA buffer layout. Physical scan
    /// direction, FIFO ordering and 16 padding bytes are transport concerns.
    pub(crate) fn encode(&self, source: &[u8; ROW_BYTES], destination: &mut [u8; DRIVE_ROW_BYTES]) {
        let (input_groups, _) = source.as_chunks::<8>();
        let (output_groups, _) = destination.as_chunks_mut::<4>();
        let high = &self.high_pairs;
        let low = &self.low_pairs;
        // Four independent drive bytes per iteration, with shifts done at
        // phase construction. The native row sizes guarantee no tail.
        for (input, output) in input_groups.iter().zip(output_groups) {
            let [a, b, c, d, e, f, g, h] = input.map(usize::from);
            *output = [
                high[a] | low[b],
                high[c] | low[d],
                high[e] | low[f],
                high[g] | low[h],
            ];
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
    fn full_row_overwrites_every_lane() {
        let row: [u8; ROW_BYTES] =
            core::array::from_fn(|i| (i.wrapping_mul(73).wrapping_add(i / 8)) as u8);
        for (phase, codes) in GRAYSCALE_WAVEFORM.iter().enumerate() {
            let mut encoded = [0xff; DRIVE_ROW_BYTES];
            GrayPhase::new(phase).unwrap().encode(&row, &mut encoded);
            for x in 0..WIDTH {
                let nibble = if x % 2 == 0 {
                    row[x / 2] >> 4
                } else {
                    row[x / 2] & 15
                };
                let actual = (encoded[x / 4] >> (6 - 2 * (x % 4))) & 3;
                assert_eq!(
                    actual,
                    codes[usize::from(nibble / 2)],
                    "phase {phase}, x {x}"
                );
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
