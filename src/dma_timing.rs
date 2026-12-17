// SPDX-License-Identifier: Apache-2.0

//! Experimental fixed row words for hardware-clocked control signals.
//! No hardware access. See docs/dma-panel-timing.md for the unresolved
//! electrical timing questions and the separate validation gates.

use crate::{
    scanline::{PAD_BYTES, reverse_pixels},
    waveform::DRIVE_ROW_BYTES,
};

const SPH: u16 = 1 << 8;
const LE: u16 = 1 << 9;
const CKV: u16 = 1 << 10;
const CL: u16 = 1 << 11;

// Native BCK: one 16-bit word for each source clock.
const NATIVE_WORDS: usize = DRIVE_ROW_BYTES + PAD_BYTES;
pub(crate) const NATIVE_ROW_BYTES: usize = NATIVE_WORDS * 2;

// Explicit CL: two words per 16 MHz source period. At the proposed
// 32 Mword/s cadence, each 1 us latch guard takes exactly 32 words.
const GUARD_WORDS: usize = 32;
const CLOCK_WORDS: usize = NATIVE_WORDS * 2;
const EXPLICIT_WORDS: usize = CLOCK_WORDS + 3 * GUARD_WORDS;
pub(crate) const EXPLICIT_ROW_BYTES: usize = EXPLICIT_WORDS * 2;

const _: () = assert!(NATIVE_WORDS.is_multiple_of(2));
const _: () = assert!(EXPLICIT_WORDS.is_multiple_of(2));

/// HAL documents 16-bit output order B,A,D,C,... for successive words.
/// Write little-endian bytes in swapped pairs; no pointer casts or
/// assumptions about the alignment of the caller's byte array.
fn put_word(dma: &mut [u8], wire_index: usize, word: u16) {
    let offset = (wire_index ^ 1) * 2;
    dma[offset..offset + 2].copy_from_slice(&word.to_le_bytes());
}

/// Native BCK candidate: only SPH is embedded alongside eight data bits.
/// LE and CKV remain software-controlled for this stage. No extra BCK
/// cycles are inserted to create a latch pulse. The initial SPH setup
/// time and the actual output cadence must be measured on the board.
pub(crate) fn pack_native_row(logical: &[u8; DRIVE_ROW_BYTES], dma: &mut [u8; NATIVE_ROW_BYTES]) {
    for (index, &byte) in logical.iter().rev().enumerate() {
        put_word(dma, index, u16::from(reverse_pixels(byte)));
    }
    for index in DRIVE_ROW_BYTES..NATIVE_WORDS {
        put_word(dma, index, SPH);
    }
}

/// Explicit CL candidate: each low/high pair holds the same pixel byte.
/// End with CL, CKV and LE low, SPH high. The last three intervals are
/// the existing one-microsecond latch guards, expressed as DMA words.
/// This is a nominal digital schedule, not validated electrical timing.
pub(crate) fn pack_explicit_row(
    logical: &[u8; DRIVE_ROW_BYTES],
    dma: &mut [u8; EXPLICIT_ROW_BYTES],
) {
    for (index, &byte) in logical.iter().rev().enumerate() {
        let word = CKV | u16::from(reverse_pixels(byte));
        put_word(dma, index * 2, word);
        put_word(dma, index * 2 + 1, word | CL);
    }
    for index in DRIVE_ROW_BYTES..NATIVE_WORDS {
        let word = CKV | SPH;
        put_word(dma, index * 2, word);
        put_word(dma, index * 2 + 1, word | CL);
    }
    // Guard before LE, LE high, guard after LE. CL does not toggle.
    for index in CLOCK_WORDS..EXPLICIT_WORDS {
        let le = (CLOCK_WORDS + GUARD_WORDS..CLOCK_WORDS + 2 * GUARD_WORDS).contains(&index);
        put_word(dma, index, SPH | if le { LE } else { 0 });
    }
}

// One little-endian FIFO pair per source byte. The high-CL word
// precedes the low-CL word in memory; the peripheral swaps the pair.
const fn explicit_lut() -> [[u8; 4]; 256] {
    let mut table = [[0; 4]; 256];
    let mut index = 0;
    while index < 256 {
        let low = CKV | index as u16;
        table[index] = ((low as u32) << 16 | (low | CL) as u32).to_le_bytes();
        index += 1;
    }
    table
}

pub(crate) const EXPLICIT_LUT: [[u8; 4]; 256] = explicit_lut();

/// Compact input is already in physical pixel order, but not FIFO order.
pub(crate) fn expand_native(wire: &[u8; DRIVE_ROW_BYTES], dma: &mut [u8; NATIVE_ROW_BYTES]) {
    let (active, tail) = dma.split_at_mut(DRIVE_ROW_BYTES * 2);
    for (pair, dest) in wire
        .as_chunks::<2>()
        .0
        .iter()
        .zip(active.as_chunks_mut::<4>().0)
    {
        *dest = [pair[1], 0, pair[0], 0];
    }
    for word in tail.as_chunks_mut::<2>().0 {
        *word = SPH.to_le_bytes();
    }
}

/// Expand a compact row, with the table supplied by the CPU owner so
/// benchmarks can compare memory placement without changing the format.
pub(crate) fn expand_explicit(
    wire: &[u8; DRIVE_ROW_BYTES],
    dma: &mut [u8; EXPLICIT_ROW_BYTES],
    lut: &[[u8; 4]; 256],
) {
    let (active, tail) = dma.split_at_mut(DRIVE_ROW_BYTES * 4);
    for (&byte, dest) in wire.iter().zip(active.as_chunks_mut::<4>().0) {
        *dest = lut[usize::from(byte)];
    }
    let (padding, guards) = tail.split_at_mut(PAD_BYTES * 4);
    let low = CKV | SPH;
    let pair = ((u32::from(low) << 16) | u32::from(low | CL)).to_le_bytes();
    for dest in padding.as_chunks_mut::<4>().0 {
        *dest = pair;
    }
    for (index, word) in guards.as_chunks_mut::<2>().0.iter_mut().enumerate() {
        let le = (GUARD_WORDS..2 * GUARD_WORDS).contains(&index);
        *word = (SPH | if le { LE } else { 0 }).to_le_bytes();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{WIDTH, scanline::pack_gray_row};

    // Decode the documented HAL output order independently of put_word.
    fn wire_words(dma: &[u8]) -> impl Iterator<Item = u16> + '_ {
        dma.as_chunks::<4>().0.iter().flat_map(|group| {
            [
                u16::from_le_bytes([group[2], group[3]]),
                u16::from_le_bytes([group[0], group[1]]),
            ]
        })
    }

    #[test]
    fn native_words_match_existing_wire_data_and_control_boundaries() {
        let mut logical = [0; DRIVE_ROW_BYTES];
        for (index, byte) in logical.iter_mut().enumerate() {
            *byte = (index as u8).wrapping_mul(71);
        }
        let mut old = [0xff; crate::scanline::DMA_ROW_BYTES];
        pack_gray_row(&logical, &mut old);
        let mut dma = [0xff; NATIVE_ROW_BYTES];
        pack_native_row(&logical, &mut dma);

        assert_eq!(dma.len(), 672);
        let mut count = 0;
        for (index, word) in wire_words(&dma).enumerate() {
            let expected = if index < 320 {
                u16::from(old[index ^ 2])
            } else {
                0x0100
            };
            assert_eq!(word, expected);
            count += 1;
        }
        assert_eq!(count, 336);
    }

    #[test]
    fn asymmetric_native_fifo_order_and_little_endian_bytes() {
        let mut logical = [0; DRIVE_ROW_BYTES];
        logical[316..].copy_from_slice(&[0x00, 0x55, 0xaa, 0x1b]);
        let mut dma = [0xff; NATIVE_ROW_BYTES];
        pack_native_row(&logical, &mut dma);
        // Wire order E4, AA, 55, 00; the FIFO swaps pairs of words.
        assert_eq!(&dma[..8], &[0xaa, 0, 0xe4, 0, 0, 0, 0x55, 0]);
        assert_eq!(&dma[640..644], &[0, 1, 0, 1]);
    }

    #[test]
    fn native_encoder_preserves_every_pixel_position_and_code() {
        for x in 0..WIDTH {
            for code in 1u8..=3 {
                let mut logical = [0; DRIVE_ROW_BYTES];
                logical[x / 4] = code << (6 - 2 * (x % 4));
                let mut dma = [0xff; NATIVE_ROW_BYTES];
                pack_native_row(&logical, &mut dma);
                let mut nonzero = 0;
                for (index, word) in wire_words(&dma).take(320).enumerate() {
                    for p in 0..4 {
                        let actual = ((word as u8) >> (6 - 2 * p)) & 3;
                        if actual != 0 {
                            assert_eq!(actual, code);
                            assert_eq!(index * 4 + p, WIDTH - 1 - x);
                            nonzero += 1;
                        }
                    }
                }
                assert_eq!(nonzero, 1);
            }
        }
    }

    #[test]
    fn explicit_clock_schedule_matches_native_data_and_latch_guards() {
        let mut logical = [0; DRIVE_ROW_BYTES];
        for (index, byte) in logical.iter_mut().enumerate() {
            *byte = (index as u8).wrapping_mul(29).wrapping_add(17);
        }
        let mut native = [0xff; NATIVE_ROW_BYTES];
        let mut explicit = [0xff; EXPLICIT_ROW_BYTES];
        pack_native_row(&logical, &mut native);
        pack_explicit_row(&logical, &mut explicit);

        assert_eq!(explicit.len(), 1536);
        let mut words = wire_words(&explicit);
        for expected in wire_words(&native) {
            assert_eq!(words.next(), Some(expected | 0x0400));
            assert_eq!(words.next(), Some(expected | 0x0c00));
        }
        for expected in [0x0100, 0x0300, 0x0100] {
            for _ in 0..32 {
                assert_eq!(words.next(), Some(expected));
            }
        }
        assert_eq!(words.next(), None);
    }

    #[test]
    fn compact_expansion_matches_reference_for_every_byte() {
        let mut logical = [0; DRIVE_ROW_BYTES];
        for (index, byte) in logical.iter_mut().enumerate() {
            *byte = index as u8;
        }
        let mut wire = [0; DRIVE_ROW_BYTES];
        for (dest, &byte) in wire.iter_mut().zip(logical.iter().rev()) {
            *dest = reverse_pixels(byte);
        }
        let mut native = [0xff; NATIVE_ROW_BYTES];
        let mut expected_native = [0; NATIVE_ROW_BYTES];
        let mut explicit = [0xff; EXPLICIT_ROW_BYTES];
        let mut expected_explicit = [0; EXPLICIT_ROW_BYTES];
        pack_native_row(&logical, &mut expected_native);
        pack_explicit_row(&logical, &mut expected_explicit);
        expand_native(&wire, &mut native);
        expand_explicit(&wire, &mut explicit, &EXPLICIT_LUT);
        assert_eq!(native, expected_native);
        assert_eq!(explicit, expected_explicit);
    }

    #[test]
    fn two_explicit_rows_have_exact_edges_and_safe_boundary() {
        let mut first = [0xff; EXPLICIT_ROW_BYTES];
        let mut second = [0xff; EXPLICIT_ROW_BYTES];
        pack_explicit_row(&[0xaa; DRIVE_ROW_BYTES], &mut first);
        pack_explicit_row(&[0x55; DRIVE_ROW_BYTES], &mut second);

        // Independently count rising edges with continuous previous state
        // across the buffer boundary. SPH is high at the previous row end.
        let mut previous = 0x0100;
        for (row, data) in [(&first, 0xaa), (&second, 0x55)] {
            let (mut cl, mut sph_low, mut le, mut ckv) = (0, 0, 0, 0);
            for word in wire_words(row) {
                assert_eq!(word & 0xf000, 0);
                if word & 0x0800 != 0 && previous & 0x0800 == 0 {
                    cl += 1;
                    assert_eq!(word & 0x0400, 0x0400);
                    assert_eq!(word & 0x0200, 0);
                    assert_eq!(word & !0x0800, previous);
                    if word & 0x0100 == 0 {
                        sph_low += 1;
                        assert_eq!(word as u8, data);
                    } else {
                        assert_eq!(word as u8, 0);
                    }
                }
                if word & 0x0200 != 0 && previous & 0x0200 == 0 {
                    le += 1;
                    assert_eq!(word, 0x0300);
                }
                if word & 0x0400 != 0 && previous & 0x0400 == 0 {
                    ckv += 1;
                }
                previous = word;
            }
            assert_eq!((cl, sph_low, le, ckv), (336, 320, 1, 1));
            assert_eq!(previous, 0x0100);
        }
    }
}

/// Single-row native BCK probe patterns. Each pattern is defined in
/// physical wire order and expanded into FIFO order by the same packer
/// used by the full frames.
#[cfg(any(test, feature = "native16-probe"))]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum NativeRowPattern {
    /// Active clocks 16..112 carry 0x55; all other active data is zero.
    ProbeD0,
    /// Active clocks 128..288 carry 0xaa; all other active data is zero.
    ProbeD1,
    /// Both regions of the original single-row probe.
    ProbeMixed,
    /// Every active clock carries 0xaa, for uniform 720-row sequences.
    UniformAA,
}

#[cfg(any(test, feature = "native16-probe"))]
impl NativeRowPattern {
    /// Independent expected D0/D1-gated CL counts for one row.
    pub(crate) const fn expected_high(self) -> (i16, i16) {
        match self {
            Self::ProbeD0 => (96, 0),
            Self::ProbeD1 => (0, 160),
            Self::ProbeMixed => (96, 160),
            Self::UniformAA => (0, 320),
        }
    }

    pub(crate) fn write(self, dest: &mut [u8; NATIVE_ROW_BYTES]) {
        let mut wire = [0; DRIVE_ROW_BYTES];
        match self {
            Self::ProbeD0 => wire[16..112].fill(0x55),
            Self::ProbeD1 => wire[128..288].fill(0xaa),
            Self::ProbeMixed => {
                wire[16..112].fill(0x55);
                wire[128..288].fill(0xaa);
            }
            Self::UniformAA => wire.fill(0xaa),
        }
        expand_native(&wire, dest);
    }
}

/// Single logic-only probe in physical order. Distinct runs exercise both
/// PCNT data gates with low data at the first and last active clocks.
#[cfg(any(test, feature = "native16-probe"))]
pub(crate) fn native_probe_row(dest: &mut [u8; NATIVE_ROW_BYTES]) {
    NativeRowPattern::ProbeMixed.write(dest);
}

#[test]
fn native_probe_active_and_padding_boundaries() {
    let mut row = [0xff; NATIVE_ROW_BYTES];
    native_probe_row(&mut row);
    assert_eq!(row.len(), 672);
    for clock in 0..336 {
        let offset = (clock / 2) * 4 + if clock % 2 == 0 { 2 } else { 0 };
        let expected = match clock {
            16..=111 => 0x55,
            128..=287 => 0xaa,
            320..=335 => 0x100,
            _ => 0,
        };
        assert_eq!(u16::from_le_bytes([row[offset], row[offset + 1]]), expected);
    }
}

#[test]
fn native_pattern_rows_match_declared_data_and_padding_counts() {
    for (pattern, d0, d1) in [
        (NativeRowPattern::ProbeD0, 96, 0),
        (NativeRowPattern::ProbeD1, 0, 160),
        (NativeRowPattern::ProbeMixed, 96, 160),
        (NativeRowPattern::UniformAA, 0, 320),
    ] {
        let mut row = [0xff; NATIVE_ROW_BYTES];
        pattern.write(&mut row);
        let (mut sph_low, mut d0_high, mut d1_high) = (0, 0, 0);
        for clock in 0..336 {
            let offset = (clock / 2) * 4 + if clock % 2 == 0 { 2 } else { 0 };
            let word = u16::from_le_bytes([row[offset], row[offset + 1]]);
            // Only D0..D7 and SPH are present in the native format.
            assert_eq!(word & !0x01ff, 0);
            assert_eq!(word & SPH != 0, clock >= 320);
            if clock >= 320 {
                assert_eq!(word as u8, 0);
                continue;
            }
            assert_eq!(word & SPH, 0);
            sph_low += 1;
            if word & 1 != 0 {
                d0_high += 1;
            }
            if word & 2 != 0 {
                d1_high += 1;
            }
        }
        assert_eq!((sph_low, d0_high, d1_high), (320, d0, d1));
        assert_eq!(pattern.expected_high(), (d0, d1));
    }
}
