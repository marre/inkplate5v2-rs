// SPDX-License-Identifier: Apache-2.0

//! Deterministic image row cadence and finite paced-descriptor planning.
//! Pure logic: no peripheral access or hardware timing claim.

use super::ROW_STREAM_BYTES;
#[cfg(test)]
use super::SPH;

pub(crate) const I2S_SAMPLE_HZ: u64 = 32_000_000;
pub(crate) const BASE_ROW_PAIRS: u32 = (ROW_STREAM_BYTES / 4) as u32;
pub(crate) const TIMING_PAIR_BYTES: [u8; 4] = [0x00, 0x01, 0x00, 0x01];
pub(crate) const MAX_TIMING_BYTES: usize = 8192;
pub(crate) const MAX_EXTRA_PAIRS: u32 = (MAX_TIMING_BYTES / 4) as u32;
/// Provisional per-row filler target; exposure still needs waveform/panel review.
pub(crate) const PROVISIONAL_IMAGE_EXTRA_PAIRS: u32 = 890;

/// Shared timing-filler length for a deterministic image cadence.
/// Each extra pair contributes two 16-bit SPH-high, clock-low samples.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct ImageCadence {
    extra_pairs: u32,
}

impl ImageCadence {
    pub(crate) const fn new(extra_pairs: u32) -> Option<Self> {
        if extra_pairs == 0 || extra_pairs > MAX_EXTRA_PAIRS {
            None
        } else {
            Some(Self { extra_pairs })
        }
    }

    pub(crate) const fn extra_pairs(self) -> u32 {
        self.extra_pairs
    }

    pub(crate) const fn extra_bytes(self) -> usize {
        self.extra_pairs as usize * 4
    }

    pub(crate) const fn row_pairs(self) -> u32 {
        BASE_ROW_PAIRS + self.extra_pairs
    }

    pub(crate) const fn row_samples(self) -> u64 {
        self.row_pairs() as u64 * 2
    }

    /// Exact nanoseconds at the 32 Mword/s explicit profile, or None when
    /// the sample count is not an exact number of nanoseconds.
    pub(crate) const fn row_nanos(self) -> Option<u64> {
        let scaled = self.row_samples() * 125;
        if !scaled.is_multiple_of(4) {
            None
        } else {
            Some(scaled / 4)
        }
    }

    pub(crate) const fn frame_nanos(self, rows: usize) -> Option<u64> {
        let Some(row) = self.row_nanos() else {
            return None;
        };
        row.checked_mul(rows as u64)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct PacedEntry {
    pub(crate) timing: bool,
    pub(crate) row: usize,
    pub(crate) right: bool,
    pub(crate) next: Option<usize>,
    pub(crate) eof: bool,
}

pub(crate) fn paced_count(rows: usize) -> Option<usize> {
    if rows == 0 || !rows.is_multiple_of(2) {
        return None;
    }
    rows.checked_mul(2)
}

pub(crate) fn paced_entry(rows: usize, index: usize) -> Option<PacedEntry> {
    let total = paced_count(rows)?;
    if index >= total {
        return None;
    }
    let row = index / 2;
    Some(PacedEntry {
        timing: !index.is_multiple_of(2),
        row,
        right: row >= rows / 2,
        next: (index + 1 < total).then_some(index + 1),
        eof: index + 1 == total,
    })
}

pub(crate) fn fill_timing(buffer: &mut [u8], cadence: ImageCadence) -> Option<()> {
    let bytes = cadence.extra_bytes();
    for pair in buffer.get_mut(..bytes)?.as_chunks_mut::<4>().0 {
        *pair = TIMING_PAIR_BYTES;
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_row_matches_profiled_24us() {
        let base = ImageCadence { extra_pairs: 0 };
        assert_eq!(base.row_pairs(), BASE_ROW_PAIRS);
        assert_eq!(base.row_nanos(), Some(24_000));
        assert_eq!(ROW_STREAM_BYTES, 1536);
        assert_eq!(I2S_SAMPLE_HZ, 32_000_000);
        assert_eq!(
            u16::from_le_bytes([TIMING_PAIR_BYTES[0], TIMING_PAIR_BYTES[1]]),
            SPH
        );
        assert_eq!(
            u16::from_le_bytes([TIMING_PAIR_BYTES[2], TIMING_PAIR_BYTES[3]]),
            SPH
        );
    }

    #[test]
    fn cadence_rejects_zero_and_oversized_padding() {
        assert!(ImageCadence::new(0).is_none());
        assert!(ImageCadence::new(MAX_EXTRA_PAIRS).is_some());
        assert!(ImageCadence::new(MAX_EXTRA_PAIRS + 1).is_none());
    }

    #[test]
    fn paced_chain_alternates_data_filler_and_ends_with_eof() {
        let rows = 16;
        let count = paced_count(rows).unwrap();
        assert_eq!(count, 32);
        assert_eq!(paced_entry(rows, count), None);
        assert!(!paced_entry(rows, 0).unwrap().timing);
        for index in 0..count {
            let entry = paced_entry(rows, index).unwrap();
            assert_eq!(entry.timing, index % 2 == 1);
            assert_eq!(entry.row, index / 2);
            assert_eq!(entry.right, entry.row >= rows / 2);
            assert_eq!(entry.next, (index + 1 < count).then_some(index + 1));
            assert_eq!(entry.eof, index + 1 == count);
        }
        assert_eq!(paced_count(15), None);
        assert_eq!(paced_count(0), None);
    }

    #[test]
    fn filler_is_immutable_sph_high_pairs_only() {
        let cadence = ImageCadence::new(3).unwrap();
        let mut buffer = [0xff; 16];
        fill_timing(&mut buffer, cadence).unwrap();
        assert_eq!(&buffer[..12], &TIMING_PAIR_BYTES.repeat(3));
        assert_eq!(&buffer[12..], &[0xff; 4]);
        assert!(fill_timing(&mut buffer[..8], cadence).is_none());
        let sample = ImageCadence::new(950).unwrap();
        assert_eq!(sample.extra_bytes(), 3800);
        assert_eq!(sample.row_pairs(), 1334);
        assert_eq!(sample.row_samples(), 2668);
        assert_eq!(sample.row_nanos(), Some(83_375));
        assert_eq!(sample.frame_nanos(720), Some(60_030_000));
    }
}
