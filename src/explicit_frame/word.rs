// SPDX-License-Identifier: Apache-2.0
//! Detached word-store experiments. Only the active prefix is writable here.

use super::{ACTIVE_BYTES, CKV, FusedPhase, ROW_BYTES, ROW_STREAM_BYTES, clock_pair};
use crate::{scanline::reverse_pixels, waveform::DRIVE_ROW_BYTES};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WordKernel {
    Direct,
    Positioned,
    Direct4,
    Positioned4,
}

pub(crate) struct WordTables {
    low: [u32; 256],
    high: [u32; 256],
}

pub(crate) struct CompactTables {
    entries: [u32; 256],
}

impl CompactTables {
    pub(crate) const EMPTY: Self = Self { entries: [0; 256] };

    pub(crate) fn prepare(&mut self) {
        for (i, entry) in self.entries.iter_mut().enumerate() {
            *entry = u32::from_le_bytes(clock_pair(CKV | u16::from(reverse_pixels(i as u8))));
        }
    }
}

#[cfg_attr(target_arch = "xtensa", esp_hal::ram)]
pub(crate) fn fill_compact(
    tables: &CompactTables,
    source: &[u8; DRIVE_ROW_BYTES],
    row: &mut [u8; ROW_STREAM_BYTES],
) -> Option<()> {
    let words = active_words(row)?;
    for (input, dest) in source
        .as_chunks::<4>()
        .0
        .iter()
        .rev()
        .zip(words.as_chunks_mut::<4>().0)
    {
        dest[0] = tables.entries[usize::from(input[3])].to_le();
        dest[1] = tables.entries[usize::from(input[2])].to_le();
        dest[2] = tables.entries[usize::from(input[1])].to_le();
        dest[3] = tables.entries[usize::from(input[0])].to_le();
    }
    Some(())
}

impl WordTables {
    pub(crate) const EMPTY: Self = Self {
        low: [0; 256],
        high: [0; 256],
    };

    pub(crate) fn prepare(&mut self, phase: &FusedPhase) {
        for i in 0..256 {
            // The first contribution owns both clock levels and CKV.
            self.low[i] = u32::from_le_bytes(clock_pair(CKV | u16::from(phase.low[i])));
            let lanes = u32::from(phase.high[i]);
            self.high[i] = lanes | (lanes << 16);
        }
    }
}

impl WordKernel {
    pub(crate) fn positioned(self) -> bool {
        matches!(self, Self::Positioned | Self::Positioned4)
    }

    #[cfg_attr(target_arch = "xtensa", esp_hal::ram)]
    pub(crate) fn fill(
        self,
        phase: &FusedPhase,
        tables: &WordTables,
        source: &[u8; ROW_BYTES],
        row: &mut [u8; ROW_STREAM_BYTES],
    ) -> Option<()> {
        let words = active_words(row)?;
        let direct = |a: u8, b: u8| {
            let code = phase.low[a as usize] | phase.high[b as usize];
            u32::from_le_bytes(clock_pair(CKV | u16::from(code)))
        };
        let positioned = |a: u8, b: u8| tables.low[a as usize] | tables.high[b as usize];
        match self {
            Self::Direct => scalar(source, words, direct),
            Self::Positioned => scalar(source, words, positioned),
            Self::Direct4 => unrolled(source, words, direct),
            Self::Positioned4 => unrolled(source, words, positioned),
        }
        Some(())
    }
}

#[inline(always)]
#[allow(unsafe_code)]
fn active_words(row: &mut [u8; ROW_STREAM_BYTES]) -> Option<&mut [u32; DRIVE_ROW_BYTES]> {
    // SAFETY: u8 and u32 accept all bit patterns, have no padding or
    // destructors, and the sole mutable borrow covers initialized bytes.
    // align_to_mut provides aligned words and keeps the original lifetime.
    // Reject partial views before writing. The tail is outside this borrow.
    let (prefix, words, suffix) = unsafe { row[..ACTIVE_BYTES].align_to_mut::<u32>() };
    if !prefix.is_empty() || !suffix.is_empty() {
        return None;
    }
    words.try_into().ok()
}

#[inline(always)]
fn scalar(
    source: &[u8; ROW_BYTES],
    words: &mut [u32; DRIVE_ROW_BYTES],
    pair: impl Fn(u8, u8) -> u32,
) {
    for (input, dest) in source.as_chunks::<2>().0.iter().rev().zip(words) {
        *dest = pair(input[0], input[1]).to_le();
    }
}

#[inline(always)]
fn unrolled(
    source: &[u8; ROW_BYTES],
    words: &mut [u32; DRIVE_ROW_BYTES],
    pair: impl Fn(u8, u8) -> u32,
) {
    for (input, dest) in source
        .as_chunks::<8>()
        .0
        .iter()
        .rev()
        .zip(words.as_chunks_mut::<4>().0)
    {
        dest[0] = pair(input[6], input[7]).to_le();
        dest[1] = pair(input[4], input[5]).to_le();
        dest[2] = pair(input[2], input[3]).to_le();
        dest[3] = pair(input[0], input[1]).to_le();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        explicit_frame::{SourceRows, encode_drive, initialize_tail},
        waveform::{GrayPhase, PHASES},
    };

    const KERNELS: [WordKernel; 4] = [
        WordKernel::Direct,
        WordKernel::Positioned,
        WordKernel::Direct4,
        WordKernel::Positioned4,
    ];

    #[repr(align(4))]
    struct Aligned<const N: usize>([u8; N]);

    #[test]
    fn every_quad_in_all_four_positions_and_all_phases() {
        let mut input = [0; ROW_BYTES];
        let mut logical = [0; DRIVE_ROW_BYTES];
        let mut expected = [0; ROW_STREAM_BYTES];
        let mut actual = Aligned([0; ROW_STREAM_BYTES]);
        let mut tables = WordTables::EMPTY;
        for index in 0..PHASES {
            let phase = FusedPhase::new(index).unwrap();
            let reference = GrayPhase::new(index).unwrap();
            tables.prepare(&phase);
            for start in (0..=u16::MAX as usize).step_by(DRIVE_ROW_BYTES / 4) {
                for (i, pair) in input.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                    let quad = (start + i / 4 + (i % 4) * 15713) as u16;
                    *pair = quad.to_be_bytes();
                }
                reference.encode(&input, &mut logical);
                encode_drive(&logical, &mut expected);
                for kernel in KERNELS {
                    actual.0.fill(0xff);
                    initialize_tail(&mut actual.0);
                    kernel.fill(&phase, &tables, &input, &mut actual.0).unwrap();
                    assert_eq!(actual.0, expected);
                }
            }
        }
    }

    #[test]
    fn compact_matches_scalar_for_every_quad_and_phase() {
        let mut tables = CompactTables::EMPTY;
        tables.prepare();
        let mut input = [0; ROW_BYTES];
        let mut logical = [0; DRIVE_ROW_BYTES];
        let mut expected = [0; ROW_STREAM_BYTES];
        let mut actual = Aligned([0; ROW_STREAM_BYTES]);
        for index in 0..PHASES {
            let reference = GrayPhase::new(index).unwrap();
            for start in (0..=u16::MAX as usize).step_by(DRIVE_ROW_BYTES / 4) {
                for (i, pair) in input.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                    let quad = (start + i / 4 + (i % 4) * 15713) as u16;
                    *pair = quad.to_be_bytes();
                }
                reference.encode(&input, &mut logical);
                encode_drive(&logical, &mut expected);
                actual.0.fill(0xff);
                initialize_tail(&mut actual.0);
                for byte in &mut actual.0[..ACTIVE_BYTES] {
                    *byte = !*byte;
                }
                fill_compact(&tables, &logical, &mut actual.0).unwrap();
                assert_eq!(actual.0, expected);
            }
        }
    }

    #[test]
    fn compact_all_bytes_in_every_unrolled_lane() {
        let mut tables = CompactTables::EMPTY;
        tables.prepare();
        let mut logical = [0; DRIVE_ROW_BYTES];
        let mut expected = [0; ROW_STREAM_BYTES];
        let mut actual = Aligned([0; ROW_STREAM_BYTES]);
        for phase in 0..PHASES {
            for value in 0..=255_u8 {
                for lane in 0..4 {
                    for (i, byte) in logical.iter_mut().enumerate() {
                        *byte = if i % 4 == lane {
                            value
                        } else {
                            (i as u8)
                                .wrapping_mul(73)
                                .wrapping_add((phase as u8).wrapping_mul(29))
                        };
                    }
                    encode_drive(&logical, &mut expected);
                    actual.0.fill(0xff);
                    initialize_tail(&mut actual.0);
                    for byte in &mut actual.0[..ACTIVE_BYTES] {
                        *byte = !*byte;
                    }
                    fill_compact(&tables, &logical, &mut actual.0).unwrap();
                    assert_eq!(actual.0, expected);
                }
            }
        }
    }

    #[test]
    fn compact_adjacent_rows_keep_boundaries_and_misaligned_rows_are_untouched() {
        let mut tables = CompactTables::EMPTY;
        tables.prepare();
        let phase = FusedPhase::new(0).unwrap();
        let inputs = [[0x23; ROW_BYTES], [0xfe; ROW_BYTES]];
        let mut logicals = [[0; DRIVE_ROW_BYTES]; 2];
        let mut expected = [[0; ROW_STREAM_BYTES]; 2];
        for (index, src) in inputs.iter().enumerate() {
            GrayPhase::new(0).unwrap().encode(src, &mut logicals[index]);
            encode_drive(&logicals[index], &mut expected[index]);
        }
        assert_ne!(expected[0], expected[1]);
        let mut output = Aligned([0; 2 * ROW_STREAM_BYTES]);
        output.0.fill(0xff);
        for row in output.0.as_chunks_mut::<ROW_STREAM_BYTES>().0 {
            initialize_tail(row);
        }
        let source = SourceRows::CompactWords(&logicals, &tables);
        source.encode_half(&phase, &mut output.0).unwrap();
        assert_eq!(output.0.as_slice(), expected.as_flattened());
        for offset in 1..4 {
            output.0.fill(0x73);
            let dest = &mut output.0[offset..offset + ROW_STREAM_BYTES];
            assert!(source.slice(0..1).encode_half(&phase, dest).is_none());
            assert!(output.0.iter().all(|b| *b == 0x73));
        }
    }

    #[test]
    fn adjacent_rows_keep_boundaries_and_misaligned_rows_are_untouched() {
        let phase = FusedPhase::new(0).unwrap();
        let mut tables = WordTables::EMPTY;
        tables.prepare(&phase);
        let inputs = [[0x23; ROW_BYTES], [0xfe; ROW_BYTES]];
        let mut output = Aligned([0; 2 * ROW_STREAM_BYTES]);
        let mut expected = [[0; ROW_STREAM_BYTES]; 2];
        for (src, dest) in inputs.iter().zip(&mut expected) {
            let mut logical = [0; DRIVE_ROW_BYTES];
            GrayPhase::new(0).unwrap().encode(src, &mut logical);
            encode_drive(&logical, dest);
        }
        assert_ne!(expected[0], expected[1]);
        for kernel in KERNELS {
            output.0.fill(0xff);
            for row in output.0.as_chunks_mut::<ROW_STREAM_BYTES>().0 {
                initialize_tail(row);
            }
            let source = SourceRows::Words(&inputs, kernel, &tables);
            source.encode_half(&phase, &mut output.0).unwrap();
            assert_eq!(output.0.as_slice(), expected.as_flattened());
            for offset in 1..4 {
                output.0.fill(0x73);
                let dest = &mut output.0[offset..offset + ROW_STREAM_BYTES];
                assert!(source.slice(0..1).encode_half(&phase, dest).is_none());
                assert!(output.0.iter().all(|b| *b == 0x73));
            }
        }
    }
}
