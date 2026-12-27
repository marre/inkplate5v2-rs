// SPDX-License-Identifier: Apache-2.0

//! Compact native8 (336 B) and native16/SPH (672 B) row encoders.
//! Pure logic, portable/host-tested; no hardware access.

#[cfg(any(test, feature = "compact-native16"))]
use crate::scanline::reverse_pixels;
use crate::{
    ROW_BYTES, explicit_frame::FusedPhase, scanline::PAD_BYTES, waveform::DRIVE_ROW_BYTES,
};

pub(crate) const NATIVE_SAMPLES: usize = DRIVE_ROW_BYTES + PAD_BYTES;
pub(crate) const NATIVE_ACTIVE_SAMPLES: usize = DRIVE_ROW_BYTES;
pub(crate) const NATIVE8_ROW_BYTES: usize = NATIVE_SAMPLES;
pub(crate) const NATIVE16_ROW_BYTES: usize = NATIVE_SAMPLES * 2;
pub(crate) const SPH_WORD: u16 = 1 << 8;

const _: () = assert!(NATIVE_SAMPLES == 336);
const _: () = assert!(NATIVE_ACTIVE_SAMPLES == 320);

pub(crate) fn initialize_native8_tail(row: &mut [u8; NATIVE8_ROW_BYTES]) {
    row[NATIVE_ACTIVE_SAMPLES..].fill(0);
}

pub(crate) fn initialize_native16_tail(row: &mut [u8; NATIVE16_ROW_BYTES]) {
    let tail = &mut row[NATIVE_ACTIVE_SAMPLES * 2..];
    for word in tail.as_chunks_mut::<2>().0 {
        word.copy_from_slice(&SPH_WORD.to_le_bytes());
    }
}

#[inline(always)]
fn code(low: &[u8; 256], high: &[u8; 256], first: u8, second: u8) -> u8 {
    low[usize::from(first)] | high[usize::from(second)]
}

#[inline(always)]
#[allow(unsafe_code)]
fn active_words(row: &mut [u8]) -> Option<&mut [u32]> {
    // SAFETY: u8 and u32 accept all bit patterns and have no padding or
    // destructors. The mutable borrow covers the initialized active prefix,
    // and align_to_mut preserves the borrow lifetime. Reject partial views
    // before any store so offsets remain word aligned and in bounds.
    let (prefix, words, suffix) = unsafe { row.align_to_mut::<u32>() };
    if !prefix.is_empty() || !suffix.is_empty() {
        return None;
    }
    Some(words)
}

#[cfg_attr(target_arch = "xtensa", esp_hal::ram)]
#[allow(unsafe_code)]
pub(crate) fn fill_native8_active(
    phase: &FusedPhase,
    source: &[u8; ROW_BYTES],
    row: &mut [u8; NATIVE8_ROW_BYTES],
) -> Option<()> {
    let (low, high) = phase.wire_tables();
    let words = active_words(&mut row[..NATIVE_ACTIVE_SAMPLES])?;
    if words.len() != DRIVE_ROW_BYTES / 4 || source.as_chunks::<8>().0.len() != DRIVE_ROW_BYTES / 4
    {
        return None;
    }
    if (source.as_ptr() as usize) & 3 == 0 {
        for (input, dest) in source.as_chunks::<8>().0.iter().zip(words.iter_mut().rev()) {
            // SAFETY: the caller checked the source base is 4-byte aligned and
            // ROW_BYTES is divisible by 8, so each 8-byte chunk begins at a
            // 4-byte aligned address. Both u32 reads are initialized and within
            // the immutable row; from_le preserves little-endian byte order.
            let (lo, hi) = unsafe {
                (
                    u32::from_le(core::ptr::read(input.as_ptr().cast::<u32>())),
                    u32::from_le(core::ptr::read(input.as_ptr().add(4).cast::<u32>())),
                )
            };
            let d0 = code(low, high, ((hi >> 16) & 0xff) as u8, (hi >> 24) as u8);
            let d1 = code(low, high, (hi & 0xff) as u8, ((hi >> 8) & 0xff) as u8);
            let d2 = code(low, high, ((lo >> 16) & 0xff) as u8, (lo >> 24) as u8);
            let d3 = code(low, high, (lo & 0xff) as u8, ((lo >> 8) & 0xff) as u8);
            *dest = (u32::from(d2)
                | (u32::from(d3) << 8)
                | (u32::from(d0) << 16)
                | (u32::from(d1) << 24))
                .to_le();
        }
    } else {
        for (input, dest) in source.as_chunks::<8>().0.iter().zip(words.iter_mut().rev()) {
            let d0 = code(low, high, input[6], input[7]);
            let d1 = code(low, high, input[4], input[5]);
            let d2 = code(low, high, input[2], input[3]);
            let d3 = code(low, high, input[0], input[1]);
            *dest = (u32::from(d2)
                | (u32::from(d3) << 8)
                | (u32::from(d0) << 16)
                | (u32::from(d1) << 24))
                .to_le();
        }
    }
    Some(())
}

#[cfg_attr(target_arch = "xtensa", esp_hal::ram)]
#[allow(unsafe_code)]
pub(crate) fn fill_native16_active(
    phase: &FusedPhase,
    source: &[u8; ROW_BYTES],
    row: &mut [u8; NATIVE16_ROW_BYTES],
) -> Option<()> {
    let (low, high) = phase.wire_tables();
    let words = active_words(&mut row[..NATIVE_ACTIVE_SAMPLES * 2])?;
    if words.len() != NATIVE_ACTIVE_SAMPLES / 2
        || source.as_chunks::<8>().0.len() != DRIVE_ROW_BYTES / 4
    {
        return None;
    }
    if (source.as_ptr() as usize) & 3 == 0 {
        for (input, dest) in source
            .as_chunks::<8>()
            .0
            .iter()
            .zip(words.as_chunks_mut::<2>().0.iter_mut().rev())
        {
            // SAFETY: the caller checked the source base is 4-byte aligned and
            // ROW_BYTES is divisible by 8, so each 8-byte chunk begins at a
            // 4-byte aligned address. Both u32 reads are initialized and within
            // the immutable row; from_le preserves little-endian byte order.
            let (lo, hi) = unsafe {
                (
                    u32::from_le(core::ptr::read(input.as_ptr().cast::<u32>())),
                    u32::from_le(core::ptr::read(input.as_ptr().add(4).cast::<u32>())),
                )
            };
            let d0 = code(low, high, ((hi >> 16) & 0xff) as u8, (hi >> 24) as u8);
            let d1 = code(low, high, (hi & 0xff) as u8, ((hi >> 8) & 0xff) as u8);
            let d2 = code(low, high, ((lo >> 16) & 0xff) as u8, (lo >> 24) as u8);
            let d3 = code(low, high, (lo & 0xff) as u8, ((lo >> 8) & 0xff) as u8);
            dest[0] = (u32::from(d1) | (u32::from(d0) << 16)).to_le();
            dest[1] = (u32::from(d3) | (u32::from(d2) << 16)).to_le();
        }
    } else {
        for (input, dest) in source
            .as_chunks::<8>()
            .0
            .iter()
            .zip(words.as_chunks_mut::<2>().0.iter_mut().rev())
        {
            let d0 = code(low, high, input[6], input[7]);
            let d1 = code(low, high, input[4], input[5]);
            let d2 = code(low, high, input[2], input[3]);
            let d3 = code(low, high, input[0], input[1]);
            dest[0] = (u32::from(d1) | (u32::from(d0) << 16)).to_le();
            dest[1] = (u32::from(d3) | (u32::from(d2) << 16)).to_le();
        }
    }
    Some(())
}

#[cfg(any(test, feature = "compact-native16"))]
pub(crate) fn reference_native16(
    phase_index: usize,
    source: &[u8; ROW_BYTES],
    out: &mut [u8; NATIVE16_ROW_BYTES],
) -> Option<()> {
    let reference = crate::waveform::GrayPhase::new(phase_index)?;
    let mut logical = [0u8; DRIVE_ROW_BYTES];
    reference.encode(source, &mut logical);
    initialize_native16_tail(out);
    for (logical_chunk, memory) in logical
        .as_chunks::<4>()
        .0
        .iter()
        .rev()
        .zip(out[..DRIVE_ROW_BYTES * 2].as_chunks_mut::<8>().0)
    {
        memory[0] = reverse_pixels(logical_chunk[2]);
        memory[1] = 0;
        memory[2] = reverse_pixels(logical_chunk[3]);
        memory[3] = 0;
        memory[4] = reverse_pixels(logical_chunk[0]);
        memory[5] = 0;
        memory[6] = reverse_pixels(logical_chunk[1]);
        memory[7] = 0;
    }
    Some(())
}

#[allow(unsafe_code)]
pub(crate) fn attribution_store_active(
    words: &[u32; DRIVE_ROW_BYTES],
    row: &mut [u8; crate::explicit_frame::ROW_STREAM_BYTES],
) -> Option<()> {
    // SAFETY: align_to_mut exposes only initialized u32-aligned views of the
    // active 1280-byte prefix; u32 and u8 accept all bit patterns, the mutable
    // borrow is local, and the tail is outside this borrow. Reject partial views.
    let (prefix, dest, suffix) = unsafe { row[..DRIVE_ROW_BYTES * 4].align_to_mut::<u32>() };
    if !prefix.is_empty() || !suffix.is_empty() || dest.len() != DRIVE_ROW_BYTES {
        return None;
    }
    for (dst, source) in dest.iter_mut().zip(words) {
        *dst = source.to_le();
    }
    Some(())
}

pub(crate) fn attribution_checksum(row: &[u8; ROW_BYTES]) -> u32 {
    let mut acc = 0u32;
    for chunk in row.as_chunks::<4>().0 {
        acc = acc.wrapping_add(u32::from_le_bytes(*chunk)).rotate_left(7);
    }
    acc
}

#[cfg_attr(target_arch = "xtensa", esp_hal::ram)]
#[allow(unsafe_code)]
pub(crate) unsafe fn attribution_checksum_aligned(row: *const u8) -> u32 {
    // SAFETY: caller supplies a valid, initialized pointer to ROW_BYTES bytes,
    // aligned to four bytes; each u32 read stays inside that immutable row and
    // no reference or pointer escapes.
    let mut acc = 0u32;
    for index in 0..ROW_BYTES / 4 {
        let word = u32::from_le(unsafe { core::ptr::read(row.add(index * 4).cast::<u32>()) });
        acc = acc.wrapping_add(word).rotate_left(7);
    }
    acc
}

#[cfg_attr(target_arch = "xtensa", esp_hal::ram)]
#[allow(unsafe_code)]
pub(crate) unsafe fn attribution_copy_aligned(src: *const u8, dst: *mut u8) -> u32 {
    // SAFETY: caller supplies valid initialized src and dst regions of
    // ROW_BYTES bytes, both four-byte aligned and non-overlapping; each u32
    // read/write stays inside those regions and neither pointer escapes.
    let mut acc = 0u32;
    for index in 0..ROW_BYTES / 4 {
        let word = u32::from_le(unsafe { core::ptr::read(src.add(index * 4).cast::<u32>()) });
        unsafe {
            core::ptr::write(dst.add(index * 4).cast::<u32>(), word.to_le());
        }
        acc = acc.wrapping_add(word).rotate_left(7);
    }
    acc
}

#[cfg(test)]
mod tests {
    extern crate std;

    use super::*;
    use crate::{
        FRAME_BYTES, Framebuffer, WIDTH,
        explicit_frame::{FusedPhase, encode_drive},
        scanline::reverse_pixels,
        waveform::{GrayPhase, PHASES},
    };
    use std::vec;

    #[repr(align(4))]
    struct Aligned<const N: usize>([u8; N]);

    fn expected_native8(logical: &[u8; DRIVE_ROW_BYTES]) -> [u8; NATIVE8_ROW_BYTES] {
        let mut out = [0xa5; NATIVE8_ROW_BYTES];
        initialize_native8_tail(&mut out);
        for (wire_index, &byte) in logical.iter().rev().enumerate() {
            out[wire_index ^ 2] = reverse_pixels(byte);
        }
        out
    }

    fn expected_native16(logical: &[u8; DRIVE_ROW_BYTES]) -> [u8; NATIVE16_ROW_BYTES] {
        let mut out = [0xa5; NATIVE16_ROW_BYTES];
        initialize_native16_tail(&mut out);
        for (wire_index, &byte) in logical.iter().rev().enumerate() {
            let word = u16::from(reverse_pixels(byte));
            let offset = (wire_index ^ 1) * 2;
            out[offset..offset + 2].copy_from_slice(&word.to_le_bytes());
        }
        out
    }

    fn decode_native8(row: &[u8; NATIVE8_ROW_BYTES]) -> [u8; DRIVE_ROW_BYTES] {
        let mut logical = [0; DRIVE_ROW_BYTES];
        for (wire_index, byte) in logical.iter_mut().rev().enumerate() {
            let memory = row[wire_index ^ 2];
            *byte = reverse_pixels(memory);
        }
        for wire_index in NATIVE_ACTIVE_SAMPLES..NATIVE_SAMPLES {
            assert_eq!(row[wire_index ^ 2], 0);
        }
        logical
    }

    fn decode_native16(row: &[u8; NATIVE16_ROW_BYTES]) -> [u8; DRIVE_ROW_BYTES] {
        let mut logical = [0; DRIVE_ROW_BYTES];
        for (wire_index, byte) in logical.iter_mut().rev().enumerate() {
            let offset = (wire_index ^ 1) * 2;
            let word = u16::from_le_bytes([row[offset], row[offset + 1]]);
            assert_eq!(word & !0xff, 0);
            *byte = reverse_pixels(word as u8);
        }
        for wire_index in NATIVE_ACTIVE_SAMPLES..NATIVE_SAMPLES {
            let offset = (wire_index ^ 1) * 2;
            assert_eq!(u16::from_le_bytes([row[offset], row[offset + 1]]), SPH_WORD);
        }
        logical
    }

    fn check_row(
        phase: &FusedPhase,
        reference: &GrayPhase,
        source: &[u8; ROW_BYTES],
        native8: &mut [u8; NATIVE8_ROW_BYTES],
        native16: &mut [u8; NATIVE16_ROW_BYTES],
    ) {
        let mut logical = [0; DRIVE_ROW_BYTES];
        reference.encode(source, &mut logical);
        initialize_native8_tail(native8);
        initialize_native16_tail(native16);
        fill_native8_active(phase, source, native8).unwrap();
        fill_native16_active(phase, source, native16).unwrap();
        assert_eq!(decode_native8(native8), logical);
        assert_eq!(decode_native16(native16), logical);
        assert_eq!(*native8, expected_native8(&logical));
        assert_eq!(*native16, expected_native16(&logical));
    }

    #[test]
    fn every_quad_value_and_position_matches_reference_and_independent_decoders() {
        let mut aligned = Aligned([0u8; ROW_BYTES]);
        let mut raw = Aligned([0u8; ROW_BYTES + 16]);
        let unaligned: &mut [u8; ROW_BYTES] = (&mut raw.0[1..1 + ROW_BYTES]).try_into().unwrap();
        assert_ne!(unaligned.as_ptr() as usize & 3, 0);
        let mut native8 = Aligned([0; NATIVE8_ROW_BYTES]);
        let mut native16 = Aligned([0; NATIVE16_ROW_BYTES]);
        for phase_index in 0..PHASES {
            let phase = FusedPhase::new(phase_index).unwrap();
            let reference = GrayPhase::new(phase_index).unwrap();
            for start in (0..=u16::MAX as usize).step_by(DRIVE_ROW_BYTES / 4) {
                for (i, pair) in aligned.0.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                    let quad = (start + i / 4 + (i % 4) * 15713) as u16;
                    pair.copy_from_slice(&quad.to_be_bytes());
                }
                check_row(
                    &phase,
                    &reference,
                    &aligned.0,
                    &mut native8.0,
                    &mut native16.0,
                );
            }
            unaligned.copy_from_slice(&aligned.0);
            check_row(
                &phase,
                &reference,
                unaligned,
                &mut native8.0,
                &mut native16.0,
            );
        }
    }

    #[test]
    fn real_chart_normal_and_inverted_all_phases_rows() {
        let mut native8 = Aligned([0; NATIVE8_ROW_BYTES]);
        let mut native16 = Aligned([0; NATIVE16_ROW_BYTES]);
        for inverted in [false, true] {
            let mut pixels = vec![0; FRAME_BYTES];
            let mut fb = Framebuffer::new(&mut pixels).unwrap();
            crate::cycle_pattern::draw(&mut fb, inverted);
            let rows = fb.as_bytes().as_chunks::<ROW_BYTES>().0;
            assert_eq!(rows.len(), crate::HEIGHT);
            for phase_index in 0..PHASES {
                let phase = FusedPhase::new(phase_index).unwrap();
                let reference = GrayPhase::new(phase_index).unwrap();
                for source in rows {
                    check_row(&phase, &reference, source, &mut native8.0, &mut native16.0);
                }
            }
        }
    }

    #[test]
    fn zero_one_alternating_and_asymmetric_patterns_all_phases() {
        let mut patterns = std::vec::Vec::new();
        for fill in [0x00, 0xff, 0xaa, 0x55, 0x0f, 0xf0] {
            patterns.push([fill; ROW_BYTES]);
        }
        patterns.push(std::array::from_fn(
            |i| if i % 2 == 0 { 0x00 } else { 0xff },
        ));
        patterns.push(std::array::from_fn(|i| {
            if (i / 8) % 2 == 0 { 0xaa } else { 0x55 }
        }));
        let mut asymmetric = [0; ROW_BYTES];
        let logical = [0x1b, 0x55, 0xaa, 0x00];
        for (i, &byte) in logical.iter().enumerate() {
            asymmetric[ROW_BYTES - 4 + i] = byte;
            asymmetric[i] = logical[3 - i];
        }
        patterns.push(asymmetric);
        let mut edge = [0x00; ROW_BYTES];
        edge[0] = 0x1b;
        edge[ROW_BYTES - 1] = 0xe4;
        patterns.push(edge);
        let mut native8 = Aligned([0; NATIVE8_ROW_BYTES]);
        let mut native16 = Aligned([0; NATIVE16_ROW_BYTES]);
        for pattern in &patterns {
            for phase_index in 0..PHASES {
                let phase = FusedPhase::new(phase_index).unwrap();
                let reference = GrayPhase::new(phase_index).unwrap();
                check_row(&phase, &reference, pattern, &mut native8.0, &mut native16.0);
            }
        }
    }

    #[test]
    fn fixed_tails_preserved_and_alignment_rejected() {
        let source = [0x5a; ROW_BYTES];
        let phase = FusedPhase::new(0).unwrap();
        let mut native8 = [0xcc; NATIVE8_ROW_BYTES];
        initialize_native8_tail(&mut native8);
        assert_eq!(&native8[NATIVE_ACTIVE_SAMPLES..], &[0; PAD_BYTES]);
        fill_native8_active(&phase, &source, &mut native8).unwrap();
        assert_eq!(&native8[NATIVE_ACTIVE_SAMPLES..], &[0; PAD_BYTES]);
        let mut native16 = [0xcc; NATIVE16_ROW_BYTES];
        initialize_native16_tail(&mut native16);
        for offset in (NATIVE_ACTIVE_SAMPLES * 2..NATIVE16_ROW_BYTES).step_by(2) {
            assert_eq!(
                u16::from_le_bytes([native16[offset], native16[offset + 1]]),
                SPH_WORD
            );
        }
        fill_native16_active(&phase, &source, &mut native16).unwrap();
        for offset in (NATIVE_ACTIVE_SAMPLES * 2..NATIVE16_ROW_BYTES).step_by(2) {
            assert_eq!(
                u16::from_le_bytes([native16[offset], native16[offset + 1]]),
                SPH_WORD
            );
        }
        let mut raw8 = Aligned([0u8; NATIVE8_ROW_BYTES + 8]);
        let bad8: &mut [u8; NATIVE8_ROW_BYTES] =
            (&mut raw8.0[1..1 + NATIVE8_ROW_BYTES]).try_into().unwrap();
        assert_ne!(bad8.as_ptr() as usize & 3, 0);
        assert!(fill_native8_active(&phase, &source, bad8).is_none());
        let mut raw16 = Aligned([0u8; NATIVE16_ROW_BYTES + 8]);
        let bad16: &mut [u8; NATIVE16_ROW_BYTES] = (&mut raw16.0[1..1 + NATIVE16_ROW_BYTES])
            .try_into()
            .unwrap();
        assert_ne!(bad16.as_ptr() as usize & 3, 0);
        assert!(fill_native16_active(&phase, &source, bad16).is_none());
    }

    #[test]
    fn native_rows_preserve_existing_explicit_active_wire_bytes() {
        let mut source = Aligned([0u8; ROW_BYTES]);
        for (i, pair) in source.0.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            pair.copy_from_slice(&((i as u16).wrapping_mul(997)).to_be_bytes());
        }
        let mut explicit = Aligned([0u8; crate::explicit_frame::ROW_STREAM_BYTES]);
        let mut native16 = Aligned([0u8; NATIVE16_ROW_BYTES]);
        let mut logical = [0; DRIVE_ROW_BYTES];
        for phase_index in 0..PHASES {
            let phase = FusedPhase::new(phase_index).unwrap();
            let reference = GrayPhase::new(phase_index).unwrap();
            reference.encode(&source.0, &mut logical);
            encode_drive(&logical, &mut explicit.0);
            initialize_native16_tail(&mut native16.0);
            fill_native16_active(&phase, &source.0, &mut native16.0).unwrap();
            for i in 0..NATIVE_ACTIVE_SAMPLES {
                let offset = (i ^ 1) * 2;
                let word = u16::from_le_bytes([native16.0[offset], native16.0[offset + 1]]);
                assert_eq!(word & !0xff, 0);
                let expected = u32::from_le_bytes(explicit.0[i * 4..i * 4 + 4].try_into().unwrap());
                let expected_low = (expected & 0xffff) as u16;
                assert_eq!(word, expected_low & 0x00ff);
            }
            assert_eq!(WIDTH, 1280);
            assert_eq!(DRIVE_ROW_BYTES, 320);
        }
    }

    #[test]
    #[allow(unsafe_code)]
    fn attribution_aligned_checksum_and_copy_match_safe_reference() {
        #[repr(align(4))]
        struct AlignedRow([u8; ROW_BYTES]);
        let mut source = AlignedRow([0; ROW_BYTES]);
        let mut dest = AlignedRow([0; ROW_BYTES]);
        for pattern in [0x00u8, 0xff, 0xaa, 0x55] {
            source.0.fill(pattern);
            for (index, byte) in source.0.iter_mut().enumerate() {
                *byte = byte.wrapping_add((index as u8).wrapping_mul(37));
            }
            let expected = attribution_checksum(&source.0);
            let checksum = unsafe { attribution_checksum_aligned(source.0.as_ptr()) };
            assert_eq!(checksum, expected);
            dest.0.fill(0xcc);
            let copied =
                unsafe { attribution_copy_aligned(source.0.as_ptr(), dest.0.as_mut_ptr()) };
            assert_eq!(copied, expected);
            assert_eq!(dest.0, source.0);
        }
        let mut bytes = vec![0; FRAME_BYTES];
        let mut fb = Framebuffer::new(&mut bytes).unwrap();
        crate::cycle_pattern::draw(&mut fb, true);
        for row in fb.as_frame().as_bytes().as_chunks::<ROW_BYTES>().0 {
            source.0.copy_from_slice(row);
            let expected = attribution_checksum(&source.0);
            assert_eq!(
                unsafe { attribution_checksum_aligned(source.0.as_ptr()) },
                expected
            );
            dest.0.fill(0);
            assert_eq!(
                unsafe { attribution_copy_aligned(source.0.as_ptr(), dest.0.as_mut_ptr()) },
                expected
            );
            assert_eq!(dest.0, source.0);
        }
        let mut row = Aligned([0xffu8; crate::explicit_frame::ROW_STREAM_BYTES]);
        let mut words = [0u32; DRIVE_ROW_BYTES];
        for (index, word) in words.iter_mut().enumerate() {
            *word = 0x1234_0000u32 ^ (index as u32).wrapping_mul(0x9e37_79b9);
        }
        assert!(attribution_store_active(&words, &mut row.0).is_some());
        for (word, bytes) in words
            .iter()
            .zip(row.0[..DRIVE_ROW_BYTES * 4].as_chunks::<4>().0)
        {
            assert_eq!(word.to_le_bytes(), bytes[..]);
        }
        assert!(
            row.0[DRIVE_ROW_BYTES * 4..]
                .iter()
                .all(|&byte| byte == 0xff)
        );
    }
}
