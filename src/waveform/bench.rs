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


// Each table reverses the two pixel fields within its source byte.
struct Fused {
    high: [u8; 256],
    low: [u8; 256],
}

impl Fused {
    fn new(index: usize) -> Option<Self> {
        let pairs = pair_codes(index)?;
        let low = pairs.map(|p| ((p & 3) << 2) | (p >> 2));
        Some(Self {
            high: low.map(|p| p << 4),
            low,
        })
    }

    fn scalar(&self, source: &[u8; ROW_BYTES], dma: &mut [u8; DMA_ROW_BYTES]) {
        for (i, pair) in source.as_chunks::<2>().0.iter().rev().enumerate() {
            dma[i ^ 2] = self.high[usize::from(pair[1])] | self.low[usize::from(pair[0])];
        }
        dma[DRIVE_ROW_BYTES..].fill(0);
    }

    fn unrolled(&self, source: &[u8; ROW_BYTES], dma: &mut [u8; DMA_ROW_BYTES]) {
        for (input, output) in source
            .as_chunks::<8>()
            .0
            .iter()
            .rev()
            .zip(dma[..DRIVE_ROW_BYTES].as_chunks_mut::<4>().0)
        {
            output[2] = self.high[usize::from(input[7])] | self.low[usize::from(input[6])];
            output[3] = self.high[usize::from(input[5])] | self.low[usize::from(input[4])];
            output[0] = self.high[usize::from(input[3])] | self.low[usize::from(input[2])];
            output[1] = self.high[usize::from(input[1])] | self.low[usize::from(input[0])];
        }
        dma[DRIVE_ROW_BYTES..].fill(0);
    }

    fn sequential(&self, source: &[u8; ROW_BYTES], dma: &mut [u8; DMA_ROW_BYTES]) {
        for (input, output) in source
            .as_chunks::<8>()
            .0
            .iter()
            .rev()
            .zip(dma[..DRIVE_ROW_BYTES].as_chunks_mut::<4>().0)
        {
            output[0] = self.high[usize::from(input[3])] | self.low[usize::from(input[2])];
            output[1] = self.high[usize::from(input[1])] | self.low[usize::from(input[0])];
            output[2] = self.high[usize::from(input[7])] | self.low[usize::from(input[6])];
            output[3] = self.high[usize::from(input[5])] | self.low[usize::from(input[4])];
        }
        dma[DRIVE_ROW_BYTES..].fill(0);
    }
}

fn fused_equivalent(index: usize, row: &[u8; ROW_BYTES], expected: &[u8; DMA_ROW_BYTES]) -> bool {
    let Some(fused) = Fused::new(index) else {
        return false;
    };
    let mut actual = [0xff; DMA_ROW_BYTES];
    for encode in [Fused::scalar, Fused::unrolled, Fused::sequential] {
        actual.fill(0xff);
        encode(&fused, row, &mut actual);
        if &actual != expected {
            return false;
        }
    }
    index != super::PHASES - 1 || *expected == [0; DMA_ROW_BYTES]
}

fn equivalent(index: usize, legacy: &Legacy, phase: &GrayPhase, row: &[u8; ROW_BYTES]) -> bool {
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
    lookup == packed && fused_equivalent(index, row, &packed)
}

#[cfg(all(feature = "demo", target_arch = "xtensa"))]
mod device {
    use super::*;
    use crate::{Frame, waveform::PHASES};
    use core::hint::black_box;
    use esp_hal::time::Instant;

    fn pipeline_time<T>(
        frame: Frame<'_>,
        setup: impl Fn(usize) -> Option<T>,
        encode: impl Fn(&T, &[u8; ROW_BYTES], &mut [u8; DMA_ROW_BYTES]),
        reuse_final: bool,
        stage: bool,
    ) -> u64 {
        let mut packed = [0; DMA_ROW_BYTES];
        let mut staged = [0; DMA_ROW_BYTES];
        let start = Instant::now();
        for index in 0..PHASES {
            if reuse_final && index == PHASES - 1 {
                packed.fill(0);
                if stage {
                    staged.copy_from_slice(black_box(&packed));
                }
                for _ in 0..crate::HEIGHT {
                    black_box(if stage { &staged } else { &packed });
                }
                continue;
            }
            let tables = setup(index).expect("fixed phase");
            for row in frame.as_bytes().as_chunks::<ROW_BYTES>().0 {
                encode(&tables, black_box(row), &mut packed);
                if stage {
                    staged.copy_from_slice(black_box(&packed));
                    black_box(&staged);
                } else {
                    black_box(&packed);
                }
            }
        }
        start.elapsed().as_micros()
    }

    fn current(phase: &GrayPhase, row: &[u8; ROW_BYTES], packed: &mut [u8; DMA_ROW_BYTES]) {
        let mut logical = [0; DRIVE_ROW_BYTES];
        phase.encode(row, &mut logical);
        pack_gray_row(&logical, packed);
    }

    fn lookup(phase: &GrayPhase, row: &[u8; ROW_BYTES], packed: &mut [u8; DMA_ROW_BYTES]) {
        let mut logical = [0; DRIVE_ROW_BYTES];
        phase.encode(row, &mut logical);
        lookup_pack(&logical, packed);
    }

    /// Three rotated trials of complete CPU-only row pipelines.
    /// Columns are documented in docs/demo.md.
    pub fn run(frame: Frame<'_>) -> Option<[[u64; 8]; 3]> {
        for index in 0..PHASES {
            let phase = GrayPhase::new(index)?;
            let legacy = Legacy::new(index)?;
            for row in frame.as_bytes().as_chunks::<ROW_BYTES>().0 {
                if !equivalent(index, &legacy, &phase, row) {
                    return None;
                }
            }
        }
        let mut trials = [[0; 8]; 3];
        for (trial, result) in trials.iter_mut().enumerate() {
            for offset in 0..8 {
                let variant = (offset + trial * 3) % 8;
                result[variant] = match variant {
                    0 => pipeline_time(frame, GrayPhase::new, current, false, false),
                    1 => pipeline_time(frame, GrayPhase::new, lookup, false, false),
                    2 => pipeline_time(frame, Fused::new, Fused::scalar, false, false),
                    3 => pipeline_time(frame, Fused::new, Fused::unrolled, false, false),
                    4 => pipeline_time(frame, Fused::new, Fused::sequential, false, false),
                    5 => pipeline_time(frame, Fused::new, Fused::sequential, true, false),
                    6 => pipeline_time(frame, GrayPhase::new, current, false, true),
                    _ => pipeline_time(frame, Fused::new, Fused::sequential, true, true),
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
                assert!(equivalent(index, &legacy, &phase, &row));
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
