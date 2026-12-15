// SPDX-License-Identifier: Apache-2.0

//! Demo-only CPU comparison against the historical scalar encoder.

use super::{DRIVE_ROW_BYTES, GrayPhase, pair_codes};
use crate::{
    ROW_BYTES,
    scanline::{DMA_ROW_BYTES, pack_gray_row},
};

// Keep the pre-optimization baseline rather than silently changing
// column zero when the production encoder changes.
struct Legacy {
    pairs: [u8; 256],
}

impl Legacy {
    fn new(phase: usize) -> Option<Self> {
        Some(Self {
            pairs: pair_codes(phase)?,
        })
    }

    fn encode(&self, source: &[u8; ROW_BYTES], destination: &mut [u8; DRIVE_ROW_BYTES]) {
        for (pair, output) in source.as_chunks::<2>().0.iter().zip(destination.iter_mut()) {
            *output = (self.pairs[usize::from(pair[0])] << 4) | self.pairs[usize::from(pair[1])];
        }
    }
}

impl GrayPhase {
    fn scalar(&self, source: &[u8; ROW_BYTES], dest: &mut [u8; DRIVE_ROW_BYTES]) {
        for (pair, output) in source.as_chunks::<2>().0.iter().zip(dest) {
            *output = self.high[usize::from(pair[0])] | self.low[usize::from(pair[1])];
        }
    }

    // Reproduce the rejected #47 loop, using our own Apache-2.0 code.
    fn grouped(&self, source: &[u8; ROW_BYTES], dest: &mut [u8; DRIVE_ROW_BYTES]) {
        for (input, output) in source
            .as_chunks::<8>()
            .0
            .iter()
            .zip(dest.as_chunks_mut::<4>().0)
        {
            let [a, b, c, d, e, f, g, h] = input.map(usize::from);
            *output = [
                self.high[a] | self.low[b],
                self.high[c] | self.low[d],
                self.high[e] | self.low[f],
                self.high[g] | self.low[h],
            ];
        }
    }
}

const fn reversal_table() -> [u8; 256] {
    let mut table = [0; 256];
    let mut i = 0;
    while i < table.len() {
        let mut p = 0;
        while p < 4 {
            table[i] |= (((i >> (2 * p)) & 3) << (6 - 2 * p)) as u8;
            p += 1;
        }
        i += 1;
    }
    table
}

static REVERSE: [u8; 256] = reversal_table();

fn lookup_pack(logical: &[u8; DRIVE_ROW_BYTES], dma: &mut [u8; DMA_ROW_BYTES]) {
    for (wire_index, &byte) in logical.iter().rev().enumerate() {
        dma[wire_index ^ 2] = REVERSE[usize::from(byte)];
    }
    dma[DRIVE_ROW_BYTES..].fill(0);
}

fn equivalent(legacy: &Legacy, phase: &GrayPhase, row: &[u8; ROW_BYTES]) -> bool {
    let mut expected = [0; DRIVE_ROW_BYTES];
    legacy.encode(row, &mut expected);
    let mut actual = [0xff; DRIVE_ROW_BYTES];
    phase.scalar(row, &mut actual);
    if actual != expected {
        return false;
    }
    actual.fill(0xff);
    phase.grouped(row, &mut actual);
    if actual != expected {
        return false;
    }
    actual.fill(0xff);
    phase.encode(row, &mut actual);
    if actual != expected {
        return false;
    }
    let mut packed = [0; DMA_ROW_BYTES];
    let mut lookup = [0xff; DMA_ROW_BYTES];
    pack_gray_row(&expected, &mut packed);
    lookup_pack(&expected, &mut lookup);
    lookup == packed
}

#[cfg(all(feature = "demo", target_arch = "xtensa"))]
mod device {
    use super::*;
    use crate::{Frame, waveform::PHASES};
    use core::hint::black_box;
    use esp_hal::time::Instant;

    fn encode_time<T>(
        frame: Frame<'_>,
        setup: impl Fn(usize) -> Option<T>,
        encode: impl Fn(&T, &[u8; ROW_BYTES], &mut [u8; DRIVE_ROW_BYTES]),
    ) -> u64 {
        let start = Instant::now();
        let mut logical = [0; DRIVE_ROW_BYTES];
        for index in 0..PHASES {
            let tables = setup(index).expect("fixed phase");
            for row in frame.as_bytes().as_chunks::<ROW_BYTES>().0 {
                encode(&tables, black_box(row), &mut logical);
                black_box(&logical);
            }
        }
        start.elapsed().as_micros()
    }

    fn pack_time(
        frame: Frame<'_>,
        pack: impl Fn(&[u8; DRIVE_ROW_BYTES], &mut [u8; DMA_ROW_BYTES]),
    ) -> u64 {
        // Every input byte is a valid logical four-drive-code byte. Use
        // the first 320 source bytes per row as a deterministic workload.
        let mut packed = [0; DMA_ROW_BYTES];
        let start = Instant::now();
        for _ in 0..PHASES {
            for row in frame.as_bytes().as_chunks::<ROW_BYTES>().0 {
                let logical = row.first_chunk::<DRIVE_ROW_BYTES>().expect("fixed row");
                pack(black_box(logical), &mut packed);
                black_box(&packed);
            }
        }
        start.elapsed().as_micros()
    }

    /// Three rotated trials: baseline, split scalar, rejected grouped,
    /// direct unrolled, bitwise pack, lookup pack. No board access.
    /// None means output equivalence failed before timing.
    pub fn run(frame: Frame<'_>) -> Option<[[u64; 6]; 3]> {
        for index in 0..PHASES {
            let phase = GrayPhase::new(index)?;
            let legacy = Legacy::new(index)?;
            for row in frame.as_bytes().as_chunks::<ROW_BYTES>().0 {
                if !equivalent(&legacy, &phase, row) {
                    return None;
                }
            }
        }
        let mut trials = [[0; 6]; 3];
        for (trial, result) in trials.iter_mut().enumerate() {
            for offset in 0..6 {
                let variant = (offset + trial * 2) % 6;
                result[variant] = match variant {
                    0 => encode_time(frame, Legacy::new, Legacy::encode),
                    1 => encode_time(frame, GrayPhase::new, GrayPhase::scalar),
                    2 => encode_time(frame, GrayPhase::new, GrayPhase::grouped),
                    3 => encode_time(frame, GrayPhase::new, GrayPhase::encode),
                    4 => pack_time(frame, pack_gray_row),
                    _ => pack_time(frame, lookup_pack),
                };
            }
        }
        Some(trials)
    }
}

#[cfg(all(feature = "demo", target_arch = "xtensa"))]
pub use device::run;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::waveform::GRAYSCALE_WAVEFORM;

    #[test]
    fn candidate_equivalence_over_every_quad_and_phase() {
        let mut row = [0; ROW_BYTES];
        for (index, codes) in GRAYSCALE_WAVEFORM.iter().enumerate() {
            let phase = GrayPhase::new(index).unwrap();
            let legacy = Legacy::new(index).unwrap();
            for start in (0..65536).step_by(DRIVE_ROW_BYTES) {
                for (offset, pair) in row.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                    pair.copy_from_slice(&((start + offset) as u16).to_be_bytes());
                }
                assert!(equivalent(&legacy, &phase, &row));
                let mut actual = [0xff; DRIVE_ROW_BYTES];
                phase.encode(&row, &mut actual);
                for (i, &output) in actual.iter().enumerate() {
                    let mut expected = 0;
                    let value = (start + i) as u16;
                    for shift in [12, 8, 4, 0] {
                        expected = (expected << 2) | codes[usize::from((value >> shift) & 15) / 2];
                    }
                    assert_eq!(output, expected);
                }
            }
        }
    }

    #[test]
    fn lookup_matches_current_packer_for_every_byte() {
        for value in 0..=u8::MAX {
            let row = core::array::from_fn(|i| value.wrapping_add(i as u8));
            let mut reference = [0; DMA_ROW_BYTES];
            let mut actual = [0xff; DMA_ROW_BYTES];
            pack_gray_row(&row, &mut reference);
            lookup_pack(&row, &mut actual);
            assert_eq!(actual, reference);
        }
    }
}
