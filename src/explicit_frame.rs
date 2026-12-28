// SPDX-License-Identifier: Apache-2.0

//! Portable explicit 16-bit LCD profile, row layout and finite-chain plan.
//! No peripheral access.

use crate::{
    HEIGHT, ROW_BYTES,
    scanline::{PAD_BYTES, reverse_pixels},
    waveform::{DRIVE_ROW_BYTES, pair_codes},
};

pub(crate) mod cadence;
pub(crate) mod word;

/// Explicit 16-bit LCD CONF1 profile: TX_PCM_CONF=1, TX_PCM_BYPASS=1,
/// RX_PCM_BYPASS=1. TX_STOP_EN (bit 8) stays clear: finite explicit chains
/// stop with the checked link/TX_STOP sequence.
pub(crate) const EXPLICIT_CONF1: u32 = 0x89;
pub(crate) const EXPLICIT_TX_STOP_EN: u32 = 1 << 8;

const SPH: u16 = 1 << 8;
const LE: u16 = 1 << 9;
const CKV: u16 = 1 << 10;
const CL: u16 = 1 << 11;
const GUARD_WORDS: usize = 32;
const ACTIVE_BYTES: usize = DRIVE_ROW_BYTES * 4;
pub(crate) const ROW_STREAM_BYTES: usize = (DRIVE_ROW_BYTES + PAD_BYTES) * 4 + 3 * GUARD_WORDS * 2;
pub(crate) const STAGED_BYTES: usize = 2 * ROW_STREAM_BYTES;
pub(crate) const HALF_BYTES: usize = (cadence::BLOCK_ROWS / 2) * ROW_STREAM_BYTES;
pub(crate) const STREAM_BYTES: usize = 4 * HALF_BYTES;

#[cfg(any(test, feature = "diagnostics"))]
pub const PRODUCER_BLOCKS: usize = HEIGHT / cadence::BLOCK_ROWS;

#[cfg(any(test, feature = "diagnostics"))]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ProducerProfileSample {
    pub detail: bool,
    pub repeat: u16,
    pub block: u16,
    pub psram_read_cycles: u32,
    pub psram_warm_cycles: u32,
    pub encode_cycles: u32,
    pub sram_write_cycles: u32,
    pub descriptor_cycles: u32,
    pub handoff_cycles: u32,
    pub fill_total_cycles: u32,
    pub producer_total_cycles: u32,
    pub dma_wait_cycles: u32,
    pub stall_cycles: u32,
    pub cache_stall_cycles: u32,
}

#[cfg(any(test, feature = "diagnostics"))]
impl ProducerProfileSample {
    pub(crate) fn finish(&mut self) {
        self.producer_total_cycles = self
            .fill_total_cycles
            .saturating_add(self.descriptor_cycles)
            .saturating_add(self.handoff_cycles);
        if self.detail {
            self.cache_stall_cycles = self
                .psram_read_cycles
                .saturating_sub(self.psram_warm_cycles);
            let accounted = self
                .psram_read_cycles
                .saturating_add(self.psram_warm_cycles)
                .saturating_add(self.encode_cycles)
                .saturating_add(self.sram_write_cycles)
                .saturating_add(self.descriptor_cycles)
                .saturating_add(self.handoff_cycles);
            self.stall_cycles = self.producer_total_cycles.saturating_sub(accounted);
        } else {
            self.cache_stall_cycles = 0;
            self.stall_cycles = 0;
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub(crate) struct PadBlockCounts {
    pub rows: u32,
    pub cl: u32,
    pub sph_low: u32,
    pub le: u32,
    pub d0_high: u32,
    pub d1_high: u32,
}

impl PadBlockCounts {
    pub(crate) fn add(&mut self, other: Self) {
        self.rows = self.rows.saturating_add(other.rows);
        self.cl = self.cl.saturating_add(other.cl);
        self.sph_low = self.sph_low.saturating_add(other.sph_low);
        self.le = self.le.saturating_add(other.le);
        self.d0_high = self.d0_high.saturating_add(other.d0_high);
        self.d1_high = self.d1_high.saturating_add(other.d1_high);
    }
}

/// Logical row-stream pad expectations: 336 CL rises, 320 SPH-low clocks,
/// one LE rise and D0/D1 data-high clock counts. These are digital checks,
/// not physical pulse-width or setup/hold evidence.
pub(crate) fn row_pad_counts(row: &[u8; ROW_STREAM_BYTES]) -> PadBlockCounts {
    let mut counts = PadBlockCounts {
        rows: 1,
        ..PadBlockCounts::default()
    };
    let clock_bytes = ACTIVE_BYTES + PAD_BYTES * 4;
    for pair in row[..clock_bytes].as_chunks::<4>().0 {
        let low = u16::from_le_bytes([pair[0], pair[1]]);
        if low & CL != 0 {
            counts.cl = counts.cl.saturating_add(1);
            if low & SPH == 0 {
                counts.sph_low = counts.sph_low.saturating_add(1);
            }
            if pair[0] & 1 != 0 {
                counts.d0_high = counts.d0_high.saturating_add(1);
            }
            if pair[0] & 2 != 0 {
                counts.d1_high = counts.d1_high.saturating_add(1);
            }
        }
    }
    let mut previous_le = false;
    for word in row.as_chunks::<2>().0 {
        let le = u16::from_le_bytes(*word) & LE != 0;
        if le && !previous_le {
            counts.le = counts.le.saturating_add(1);
        }
        previous_le = le;
    }
    counts
}

pub(crate) const fn clock_matches(value: u32) -> bool {
    value & 0x002f_ffff == 0x0000_8102
}

/// Little-endian FIFO pair: hardware emits upper half before lower half.
/// Both halves carry the same data and control except for CL.
#[inline(always)]
const fn clock_pair(word: u16) -> [u8; 4] {
    ((word as u32) << 16 | (word | CL) as u32).to_le_bytes()
}

/// Initialize constant padding and latch intervals once per destination.
/// Subsequent encoders update only the active prefix.
pub(crate) fn initialize_tail(row: &mut [u8; ROW_STREAM_BYTES]) {
    let (_, tail) = row.split_at_mut(ACTIVE_BYTES);
    let (padding, guards) = tail.split_at_mut(PAD_BYTES * 4);
    for pair in padding.as_chunks_mut::<4>().0 {
        *pair = clock_pair(CKV | SPH);
    }
    for (index, word) in guards.as_chunks_mut::<2>().0.iter_mut().enumerate() {
        let le = (GUARD_WORDS..2 * GUARD_WORDS).contains(&index);
        *word = (SPH | if le { LE } else { 0 }).to_le_bytes();
    }
}

pub(crate) fn encode_drive(logical: &[u8; DRIVE_ROW_BYTES], row: &mut [u8; ROW_STREAM_BYTES]) {
    initialize_tail(row);
    encode_drive_active(logical, row);
}

pub(crate) fn encode_drive_active(
    logical: &[u8; DRIVE_ROW_BYTES],
    row: &mut [u8; ROW_STREAM_BYTES],
) {
    for (byte, dest) in logical
        .iter()
        .rev()
        .zip(row[..ACTIVE_BYTES].as_chunks_mut::<4>().0)
    {
        *dest = clock_pair(CKV | u16::from(reverse_pixels(*byte)));
    }
}

/// Precomputed positioned pair codes for one waveform phase.
pub(crate) struct FusedPhase {
    low: [u8; 256],
    high: [u8; 256],
}

impl FusedPhase {
    pub(crate) fn new(phase: usize) -> Option<Self> {
        let low = pair_codes(phase)?.map(|pair| ((pair & 3) << 2) | (pair >> 2));
        Some(Self {
            high: low.map(|pair| pair << 4),
            low,
        })
    }

    #[inline(always)]
    pub(crate) fn wire_tables(&self) -> (&[u8; 256], &[u8; 256]) {
        (&self.low, &self.high)
    }

    #[inline(always)]
    pub(crate) fn fill_active(&self, source: &[u8; ROW_BYTES], row: &mut [u8; ROW_STREAM_BYTES]) {
        for (pair, dest) in source
            .as_chunks::<2>()
            .0
            .iter()
            .rev()
            .zip(row[..ACTIVE_BYTES].as_chunks_mut::<4>().0)
        {
            let code = self.low[usize::from(pair[0])] | self.high[usize::from(pair[1])];
            *dest = clock_pair(CKV | u16::from(code));
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Plan {
    Uniform720,
}

impl Plan {
    pub(crate) const fn rows(self) -> usize {
        match self {
            Self::Uniform720 => HEIGHT,
        }
    }

    pub(crate) fn entry(self, index: usize) -> Option<(usize, Option<usize>)> {
        if index >= self.rows() {
            return None;
        }
        let next = (index + 1 < self.rows()).then_some(index + 1);
        Some((0, next))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_pad_counts_match_fixed_pattern_lanes() {
        for (pattern, d0, d1) in [(0x55, 320, 0), (0xaa, 0, 320)] {
            let mut row = [0; ROW_STREAM_BYTES];
            encode_drive(&[pattern; DRIVE_ROW_BYTES], &mut row);
            let counts = row_pad_counts(&row);
            assert_eq!(counts.rows, 1);
            assert_eq!(counts.cl, 336);
            assert_eq!(counts.sph_low, 320);
            assert_eq!(counts.le, 1);
            assert_eq!(counts.d0_high, d0);
            assert_eq!(counts.d1_high, d1);
        }
    }
    use crate::{
        scanline::pack_gray_row,
        waveform::{GrayPhase, PHASES},
    };

    #[test]
    fn explicit_profile_disables_tx_auto_stop_for_multi_descriptor_chains() {
        assert_eq!(EXPLICIT_CONF1, (1 << 0) | (1 << 3) | (1 << 7));
        assert_eq!(EXPLICIT_TX_STOP_EN, 1 << 8);
        assert_eq!(EXPLICIT_CONF1 & EXPLICIT_TX_STOP_EN, 0);
    }

    #[test]
    fn exact_clock_and_plan() {
        assert!(clock_matches(0x0010_8102));
        assert!(!clock_matches(0x0010_4005));
        assert_eq!(ROW_STREAM_BYTES, 1536);
        let plan = Plan::Uniform720;
        assert_eq!(plan.rows(), 720);
        for i in 0..720 {
            let (slot, next) = plan.entry(i).unwrap();
            assert_eq!(slot, 0);
            assert_eq!(next, (i + 1 < 720).then_some(i + 1));
        }
        assert_eq!(plan.entry(720), None);
        assert_eq!(plan.entry(usize::MAX), None);
    }

    #[test]
    fn every_phase_and_quad_matches_existing_packer() {
        let mut source = [0; ROW_BYTES];
        let mut logical = [0; DRIVE_ROW_BYTES];
        let mut old = [0; crate::scanline::DMA_ROW_BYTES];
        let mut fused = [0xff; ROW_STREAM_BYTES];
        let mut scalar = [0; ROW_STREAM_BYTES];
        for phase in 0..PHASES {
            let encoder = FusedPhase::new(phase).unwrap();
            let reference = GrayPhase::new(phase).unwrap();
            initialize_tail(&mut fused);
            for start in (0..65536_usize).step_by(DRIVE_ROW_BYTES) {
                for (i, pair) in source.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                    pair.copy_from_slice(&((start + i) as u16).to_be_bytes());
                }
                reference.encode(&source, &mut logical);
                pack_gray_row(&logical, &mut old);
                encode_drive(&logical, &mut scalar);
                encoder.fill_active(&source, &mut fused);
                assert_eq!(fused, scalar);
                encode_drive_active(&logical, &mut fused);
                assert_eq!(fused, scalar);
                for (i, pair) in fused[..ACTIVE_BYTES].as_chunks::<4>().0.iter().enumerate() {
                    assert_eq!(pair[0], old[i ^ 2]);
                    assert_eq!(pair[2], old[i ^ 2]);
                }
            }
        }
        assert!(FusedPhase::new(PHASES).is_none());
    }
    #[test]
    fn producer_profile_totals_account_for_all_phases() {
        let mut sample = super::ProducerProfileSample {
            detail: true,
            psram_read_cycles: 500,
            psram_warm_cycles: 100,
            encode_cycles: 200,
            sram_write_cycles: 50,
            descriptor_cycles: 40,
            handoff_cycles: 60,
            fill_total_cycles: 900,
            ..Default::default()
        };
        sample.finish();
        assert_eq!(sample.producer_total_cycles, 1000);
        assert_eq!(sample.cache_stall_cycles, 400);
        assert_eq!(sample.stall_cycles, 50);
        let mut raw = super::ProducerProfileSample {
            fill_total_cycles: 900,
            descriptor_cycles: 40,
            handoff_cycles: 60,
            ..Default::default()
        };
        raw.finish();
        assert_eq!(raw.producer_total_cycles, 1000);
        assert_eq!(raw.stall_cycles, 0);
        assert_eq!(raw.cache_stall_cycles, 0);
    }
}
