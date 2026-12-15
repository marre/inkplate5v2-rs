// SPDX-License-Identifier: Apache-2.0

//! Demo-only CPU comparison. These candidates are not used by refresh.

use super::{DRIVE_ROW_BYTES, GrayPhase};
use crate::{
    ROW_BYTES,
    scanline::{DMA_ROW_BYTES, pack_gray_row},
};

const _: () = assert!(ROW_BYTES == DRIVE_ROW_BYTES * 2 && DRIVE_ROW_BYTES.is_multiple_of(4));

struct Split {
    high: [u8; 256],
    low: [u8; 256],
}

impl Split {
    fn new(phase: &GrayPhase) -> Self {
        Self {
            high: phase.pairs.map(|pair| pair << 4),
            low: phase.pairs,
        }
    }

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

    // Alternative spelling: convert only the two indices for each output.
    fn direct(&self, source: &[u8; ROW_BYTES], dest: &mut [u8; DRIVE_ROW_BYTES]) {
        for (input, output) in source
            .as_chunks::<8>()
            .0
            .iter()
            .zip(dest.as_chunks_mut::<4>().0)
        {
            output[0] = self.high[usize::from(input[0])] | self.low[usize::from(input[1])];
            output[1] = self.high[usize::from(input[2])] | self.low[usize::from(input[3])];
            output[2] = self.high[usize::from(input[4])] | self.low[usize::from(input[5])];
            output[3] = self.high[usize::from(input[6])] | self.low[usize::from(input[7])];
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

fn equivalent(phase: &GrayPhase, split: &Split, row: &[u8; ROW_BYTES]) -> bool {
    let mut expected = [0; DRIVE_ROW_BYTES];
    phase.encode(row, &mut expected);
    let mut actual = [0xff; DRIVE_ROW_BYTES];
    split.scalar(row, &mut actual);
    if actual != expected {
        return false;
    }
    actual.fill(0xff);
    split.grouped(row, &mut actual);
    if actual != expected {
        return false;
    }
    actual.fill(0xff);
    split.direct(row, &mut actual);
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
        setup: impl Fn(&GrayPhase) -> T,
        encode: impl Fn(&T, &[u8; ROW_BYTES], &mut [u8; DRIVE_ROW_BYTES]),
    ) -> u64 {
        let start = Instant::now();
        let mut logical = [0; DRIVE_ROW_BYTES];
        for index in 0..PHASES {
            let phase = GrayPhase::new(index).expect("fixed phase");
            let tables = setup(&phase);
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
            let split = Split::new(&phase);
            for row in frame.as_bytes().as_chunks::<ROW_BYTES>().0 {
                if !equivalent(&phase, &split, row) {
                    return None;
                }
            }
        }
        let mut trials = [[0; 6]; 3];
        for (trial, result) in trials.iter_mut().enumerate() {
            for offset in 0..6 {
                let variant = (offset + trial * 2) % 6;
                result[variant] = match variant {
                    0 => encode_time(
                        frame,
                        |phase| GrayPhase { pairs: phase.pairs },
                        GrayPhase::encode,
                    ),
                    1 => encode_time(frame, Split::new, Split::scalar),
                    2 => encode_time(frame, Split::new, Split::grouped),
                    3 => encode_time(frame, Split::new, Split::direct),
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
            let split = Split::new(&phase);
            for start in (0..65536).step_by(DRIVE_ROW_BYTES) {
                for (offset, pair) in row.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                    pair.copy_from_slice(&((start + offset) as u16).to_be_bytes());
                }
                assert!(equivalent(&phase, &split, &row));
                let mut actual = [0xff; DRIVE_ROW_BYTES];
                split.direct(&row, &mut actual);
                for (i, &output) in actual.iter().enumerate() {
                    let mut expected = 0;
                    let value = (start + i) as u16;
                    for shift in [12, 8, 4, 0] {
                        expected = (expected << 2)
                            | codes[usize::from((value >> shift) & 15) / 2];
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
