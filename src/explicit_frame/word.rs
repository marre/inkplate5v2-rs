// SPDX-License-Identifier: Apache-2.0
//! Positioned LUT4 row fill. Only the active prefix is writable here.

use super::{ACTIVE_BYTES, CKV, FusedPhase, ROW_BYTES, ROW_STREAM_BYTES, clock_pair};
use crate::waveform::DRIVE_ROW_BYTES;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WordKernel {
    Positioned4,
}

pub(crate) struct WordTables {
    low: [u32; 256],
    high: [u32; 256],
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
    pub(crate) const fn positioned(self) -> bool {
        true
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
        self.fill_words(phase, tables, source, words)
    }

    #[cfg_attr(target_arch = "xtensa", esp_hal::ram)]
    pub(crate) fn fill_words(
        self,
        _phase: &FusedPhase,
        tables: &WordTables,
        source: &[u8; ROW_BYTES],
        words: &mut [u32; DRIVE_ROW_BYTES],
    ) -> Option<()> {
        for (input, dest) in source
            .as_chunks::<8>()
            .0
            .iter()
            .rev()
            .zip(words.as_chunks_mut::<4>().0)
        {
            dest[0] =
                (tables.low[usize::from(input[6])] | tables.high[usize::from(input[7])]).to_le();
            dest[1] =
                (tables.low[usize::from(input[4])] | tables.high[usize::from(input[5])]).to_le();
            dest[2] =
                (tables.low[usize::from(input[2])] | tables.high[usize::from(input[3])]).to_le();
            dest[3] =
                (tables.low[usize::from(input[0])] | tables.high[usize::from(input[1])]).to_le();
        }
        Some(())
    }

    #[cfg(any(test, feature = "diagnostics"))]
    #[cfg_attr(target_arch = "xtensa", esp_hal::ram)]
    pub(crate) fn fill_words_forward(
        self,
        _phase: &FusedPhase,
        tables: &WordTables,
        source: &[u8; ROW_BYTES],
        words: &mut [u32; DRIVE_ROW_BYTES],
    ) -> Option<()> {
        for (input, dest) in source
            .as_chunks::<8>()
            .0
            .iter()
            .zip(words.as_chunks_mut::<4>().0.iter_mut().rev())
        {
            dest[0] =
                (tables.low[usize::from(input[6])] | tables.high[usize::from(input[7])]).to_le();
            dest[1] =
                (tables.low[usize::from(input[4])] | tables.high[usize::from(input[5])]).to_le();
            dest[2] =
                (tables.low[usize::from(input[2])] | tables.high[usize::from(input[3])]).to_le();
            dest[3] =
                (tables.low[usize::from(input[0])] | tables.high[usize::from(input[1])]).to_le();
        }
        Some(())
    }

    #[cfg(any(test, feature = "diagnostics"))]
    #[cfg_attr(target_arch = "xtensa", esp_hal::ram)]
    #[allow(unsafe_code)]
    pub(crate) fn fill_words_word_forward(
        self,
        _phase: &FusedPhase,
        tables: &WordTables,
        source: &[u8; ROW_BYTES],
        words: &mut [u32; DRIVE_ROW_BYTES],
    ) -> Option<()> {
        if (source.as_ptr() as usize) & 3 != 0 {
            return None;
        }
        for (input, dest) in source
            .as_chunks::<8>()
            .0
            .iter()
            .zip(words.as_chunks_mut::<4>().0.iter_mut().rev())
        {
            // SAFETY: the row base is checked 4-byte aligned at function
            // entry and ROW_BYTES is divisible by 4, so both 8-byte chunks are
            // 4-byte aligned. Aligned 32-bit loads preserve LE byte order.
            let lo = unsafe { core::ptr::read(input.as_ptr().cast::<u32>()) };
            let hi = unsafe { core::ptr::read(input.as_ptr().add(4).cast::<u32>()) };
            dest[0] = (tables.low[((hi >> 16) & 0xff) as usize] | tables.high[(hi >> 24) as usize])
                .to_le();
            dest[1] = (tables.low[(hi & 0xff) as usize] | tables.high[((hi >> 8) & 0xff) as usize])
                .to_le();
            dest[2] = (tables.low[((lo >> 16) & 0xff) as usize] | tables.high[(lo >> 24) as usize])
                .to_le();
            dest[3] = (tables.low[(lo & 0xff) as usize] | tables.high[((lo >> 8) & 0xff) as usize])
                .to_le();
        }
        Some(())
    }

    #[cfg(any(test, feature = "diagnostics"))]
    #[cfg_attr(target_arch = "xtensa", esp_hal::ram)]
    #[allow(unsafe_code)]
    pub(crate) fn fill_words_word_reverse(
        self,
        _phase: &FusedPhase,
        tables: &WordTables,
        source: &[u8; ROW_BYTES],
        words: &mut [u32; DRIVE_ROW_BYTES],
    ) -> Option<()> {
        if (source.as_ptr() as usize) & 3 != 0 {
            return None;
        }
        for (input, dest) in source
            .as_chunks::<8>()
            .0
            .iter()
            .rev()
            .zip(words.as_chunks_mut::<4>().0)
        {
            // SAFETY: the row base is checked 4-byte aligned at function
            // entry and ROW_BYTES is divisible by 4, so both 8-byte chunks are
            // 4-byte aligned. Aligned 32-bit loads preserve LE byte order.
            let lo = unsafe { core::ptr::read(input.as_ptr().cast::<u32>()) };
            let hi = unsafe { core::ptr::read(input.as_ptr().add(4).cast::<u32>()) };
            dest[0] = (tables.low[((hi >> 16) & 0xff) as usize] | tables.high[(hi >> 24) as usize])
                .to_le();
            dest[1] = (tables.low[(hi & 0xff) as usize] | tables.high[((hi >> 8) & 0xff) as usize])
                .to_le();
            dest[2] = (tables.low[((lo >> 16) & 0xff) as usize] | tables.high[(lo >> 24) as usize])
                .to_le();
            dest[3] = (tables.low[(lo & 0xff) as usize] | tables.high[((lo >> 8) & 0xff) as usize])
                .to_le();
        }
        Some(())
    }

    #[cfg(any(test, feature = "diagnostics"))]
    #[cfg_attr(target_arch = "xtensa", esp_hal::ram)]
    pub(crate) fn fill_forward(
        self,
        phase: &FusedPhase,
        tables: &WordTables,
        source: &[u8; ROW_BYTES],
        row: &mut [u8; ROW_STREAM_BYTES],
    ) -> Option<()> {
        let words = active_words(row)?;
        self.fill_words_forward(phase, tables, source, words)
    }

    #[cfg(any(test, feature = "diagnostics"))]
    #[cfg_attr(target_arch = "xtensa", esp_hal::ram)]
    pub(crate) fn fill_word_forward(
        self,
        phase: &FusedPhase,
        tables: &WordTables,
        source: &[u8; ROW_BYTES],
        row: &mut [u8; ROW_STREAM_BYTES],
    ) -> Option<()> {
        let words = active_words(row)?;
        self.fill_words_word_forward(phase, tables, source, words)
    }

    #[cfg(any(test, feature = "diagnostics"))]
    #[cfg_attr(target_arch = "xtensa", esp_hal::ram)]
    pub(crate) fn fill_word_reverse(
        self,
        phase: &FusedPhase,
        tables: &WordTables,
        source: &[u8; ROW_BYTES],
        row: &mut [u8; ROW_STREAM_BYTES],
    ) -> Option<()> {
        let words = active_words(row)?;
        self.fill_words_word_reverse(phase, tables, source, words)
    }

    #[cfg(any(test, feature = "diagnostics"))]
    #[cfg_attr(target_arch = "xtensa", esp_hal::ram)]
    pub(crate) fn write_words(
        words: &[u32; DRIVE_ROW_BYTES],
        row: &mut [u8; ROW_STREAM_BYTES],
    ) -> Option<()> {
        let dest = active_words(row)?;
        for (dst, source) in dest
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(words.as_chunks::<4>().0)
        {
            dst[0] = source[0];
            dst[1] = source[1];
            dst[2] = source[2];
            dst[3] = source[3];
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        explicit_frame::{encode_drive, initialize_tail},
        waveform::{GrayPhase, PHASES},
    };

    #[repr(align(4))]
    struct Aligned<const N: usize>([u8; N]);

    #[test]
    fn every_quad_in_all_four_positions_and_all_phases() {
        #[repr(align(4))]
        struct AlignedRow([u8; ROW_BYTES]);
        let mut aligned_input = AlignedRow([0; ROW_BYTES]);
        let input = &mut aligned_input.0;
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
                reference.encode(input, &mut logical);
                encode_drive(&logical, &mut expected);
                actual.0.fill(0xff);
                initialize_tail(&mut actual.0);
                WordKernel::Positioned4
                    .fill(&phase, &tables, input, &mut actual.0)
                    .unwrap();
                assert_eq!(actual.0, expected);
                let mut words = [0; DRIVE_ROW_BYTES];
                WordKernel::Positioned4
                    .fill_words(&phase, &tables, input, &mut words)
                    .unwrap();
                actual.0.fill(0xff);
                initialize_tail(&mut actual.0);
                WordKernel::write_words(&words, &mut actual.0).unwrap();
                assert_eq!(actual.0, expected);
                for fill in [
                    WordKernel::fill_forward,
                    WordKernel::fill_word_forward,
                    WordKernel::fill_word_reverse,
                ] {
                    actual.0.fill(0xff);
                    initialize_tail(&mut actual.0);
                    fill(
                        WordKernel::Positioned4,
                        &phase,
                        &tables,
                        input,
                        &mut actual.0,
                    )
                    .unwrap();
                    assert_eq!(actual.0, expected);
                }
            }
        }
    }
}
