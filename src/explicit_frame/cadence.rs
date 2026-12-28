// SPDX-License-Identifier: Apache-2.0

//! Deterministic image row cadence and finite paced-descriptor planning.
//! Pure logic: no peripheral access or hardware timing claim.

use super::ROW_STREAM_BYTES;
#[cfg(test)]
use super::SPH;

pub(crate) const I2S_SAMPLE_HZ: u64 = 32_000_000;
pub(crate) const BASE_ROW_PAIRS: u32 = (ROW_STREAM_BYTES / 4) as u32;
pub(crate) const TIMING_PAIR_BYTES: [u8; 4] = [0x00, 0x01, 0x00, 0x01];
pub(crate) const MAX_TIMING_BYTES: usize = 4092;
pub(crate) const MAX_EXTRA_PAIRS: u32 = (MAX_TIMING_BYTES / 4) as u32;
/// Image-phase timing schedule selected once from the verified PSRAM profile.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct ImageSchedule {
    pub(crate) extra_pairs: u32,
    pub(crate) block_us: u64,
    pub(crate) slot_us: u64,
}

/// 40 MHz Normal PSRAM compatibility schedule: 79.625 us row target.
pub(crate) const NORMAL40_IMAGE_SCHEDULE: ImageSchedule = ImageSchedule {
    extra_pairs: 890,
    block_us: 1911,
    slot_us: 2120,
};

/// 80 MHz Normal PSRAM default schedule: 60 us row target, unchanged 209 us gap.
pub(crate) const NORMAL80_IMAGE_SCHEDULE: ImageSchedule = ImageSchedule {
    extra_pairs: 576,
    block_us: 1440,
    slot_us: 1649,
};

/// Compatibility/provisional 40 MHz target used by the archived experiment surfaces.
pub(crate) const PROVISIONAL_IMAGE_EXTRA_PAIRS: u32 = NORMAL40_IMAGE_SCHEDULE.extra_pairs;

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

#[cfg(feature = "compact-native16")]
pub const REDUCED_SLOT_GAP_US: u64 = 209;

#[cfg(feature = "compact-native16")]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum ReducedFillerTarget {
    Baseline,
    Row77,
    Row75,
    Row72,
    Row68,
    Row65,
    Row62,
    Row60,
    Row58,
    Row55,
    Row52,
    Row50,
}

#[cfg(feature = "compact-native16")]
impl ReducedFillerTarget {
    pub const fn extra_pairs(self) -> u32 {
        match self {
            Self::Baseline => PROVISIONAL_IMAGE_EXTRA_PAIRS,
            Self::Row77 => 848,
            Self::Row75 => 816,
            Self::Row72 => 768,
            Self::Row68 => 704,
            Self::Row65 => 656,
            Self::Row62 => 608,
            Self::Row60 => 576,
            Self::Row58 => 544,
            Self::Row55 => 496,
            Self::Row52 => 448,
            Self::Row50 => 416,
        }
    }

    pub const fn row_nanos(self) -> u64 {
        match self {
            Self::Baseline => 79_625,
            Self::Row77 => 77_000,
            Self::Row75 => 75_000,
            Self::Row72 => 72_000,
            Self::Row68 => 68_000,
            Self::Row65 => 65_000,
            Self::Row62 => 62_000,
            Self::Row60 => 60_000,
            Self::Row58 => 58_000,
            Self::Row55 => 55_000,
            Self::Row52 => 52_000,
            Self::Row50 => 50_000,
        }
    }

    pub const fn block_us(self) -> u64 {
        self.row_nanos() * BLOCK_ROWS as u64 / 1000
    }

    pub const fn slot_us(self) -> u64 {
        self.block_us() + REDUCED_SLOT_GAP_US
    }

    pub(crate) const fn cadence(self) -> Option<ImageCadence> {
        ImageCadence::new(self.extra_pairs())
    }
}

#[cfg(feature = "compact-native16")]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct ReducedFillerReport {
    pub target: Option<ReducedFillerTarget>,
    pub extra_pairs: u32,
    pub row_nanos: u64,
    pub block_us: u64,
    pub slot_us: u64,
    pub phases: u32,
    pub blocks: u32,
    pub max_refill_us: u64,
    pub min_margin_us: u64,
    pub max_late_us: u64,
    pub max_handoff_us: u64,
    pub total_elapsed_us: u64,
    pub min_phase_elapsed_us: u64,
    pub max_phase_elapsed_us: u64,
    pub refill_samples: u32,
    pub refill_min_us: u64,
    pub refill_mean_us: u64,
    pub refill_p50_us: u64,
    pub refill_p95_us: u64,
    pub refill_p99_us: u64,
    pub pads_ok: bool,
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

pub(crate) const BLOCK_ROWS: usize = 24;
pub(crate) const SLOT_US: u64 = NORMAL40_IMAGE_SCHEDULE.slot_us;
pub(crate) const BLOCK_US: u64 = NORMAL40_IMAGE_SCHEDULE.block_us;
pub(crate) const UNIFORM_US: u64 = 17280;
/// Documented allowed lateness for a link submission, including setup.
pub(crate) const LAUNCH_LATE_US: u64 = 20;
/// Allowed overshoot of the bounded spin once preparation is complete.
pub(crate) const SPIN_LATE_US: u64 = 10;

#[derive(Debug, Default)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct CycleReport {
    pub frames: usize,
    pub blocks: usize,
    pub max_refill_us: u64,
    pub max_late_us: u64,
    pub min_margin_us: u64,
    pub max_handoff_us: u64,
    pub uniform_range_us: [u64; 2],
    pub image_range_us: [u64; 2],
    pub elapsed_us: u64,
    #[cfg(feature = "compact-native16")]
    pub refill_us: [u64; 30],
    #[cfg(feature = "compact-native16")]
    pub refill_count: u8,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum TimingFault {
    ProducerLate,
    UnexpectedEnd,
    Short,
    Stall,
    Handoff,
    Clock,
}

/// Prepare either already satisfies the slot target and may launch within
/// the allowed lateness, or needs a bounded spin to the target.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum LaunchWait {
    Ready,
    Spin,
}

pub(crate) fn launch_wait(ready_us: u64, target_us: u64) -> Result<LaunchWait, TimingFault> {
    if ready_us > target_us.saturating_add(LAUNCH_LATE_US) {
        Err(TimingFault::Handoff)
    } else if ready_us >= target_us {
        Ok(LaunchWait::Ready)
    } else {
        Ok(LaunchWait::Spin)
    }
}

pub(crate) fn spin_result(elapsed_us: u64, target_us: u64) -> Result<(), TimingFault> {
    if elapsed_us < target_us || elapsed_us > target_us.saturating_add(SPIN_LATE_US) {
        Err(TimingFault::Handoff)
    } else {
        Ok(())
    }
}

/// Validate the last link timestamp against the original frame epoch
/// and the previous stop. Reject clock discontinuities independently.
pub(crate) fn launch_offsets(
    first: u64,
    stop: u64,
    target: u64,
    now: u64,
) -> Result<(u64, u64), TimingFault> {
    let since = now.checked_sub(first).ok_or(TimingFault::Clock)?;
    let gap = now.checked_sub(stop).ok_or(TimingFault::Clock)?;
    let late = since.checked_sub(target).ok_or(TimingFault::Handoff)?;
    if late > LAUNCH_LATE_US || gap > 250 {
        return Err(TimingFault::Handoff);
    }
    Ok((late, gap))
}

/// Largest scheduled descriptor is the shared pacing filler (3560 bytes),
/// 55.625 us at the 32 Mword/s profile. Require a descriptor-pointer advance
/// within 500 us (about six paced row periods) while OUT_TOTAL_EOF is clear
/// before treating a block as stalled.
pub(crate) const PROGRESS_STALL_US: u64 = 500;

/// Tracks forward progress of an active block during the observation
/// window. TX_IDLE is a live status that can stay set during normal
/// transmission with TX_STOP_EN clear (docs/i2s-transport.md); it is
/// deliberately not a completion or fault predicate here. OUTLINK_DSCR
/// can read 0 near list exhaustion before OUT_TOTAL_EOF is set, so any
/// change of the descriptor pointer counts as forward progress.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct ProgressWatch {
    descriptor: u32,
    last_progress_us: u64,
    block_us: u64,
}

impl ProgressWatch {
    pub(crate) const fn new(descriptor: u32, block_us: u64) -> Self {
        Self {
            descriptor,
            last_progress_us: 0,
            block_us,
        }
    }

    pub(crate) const fn new_with_budget(descriptor: u32, budget_us: u64) -> Self {
        Self::new(descriptor, budget_us)
    }

    /// Preserve the producer budget, reject early terminal EOF and
    /// descriptor-pointer stalls. Return the remaining producer margin.
    pub(crate) fn observe(
        &mut self,
        us: u64,
        total_eof: bool,
        descriptor: u32,
    ) -> Result<u64, TimingFault> {
        if us >= self.block_us {
            return Err(TimingFault::ProducerLate);
        }
        if total_eof {
            return Err(TimingFault::UnexpectedEnd);
        }
        if descriptor != self.descriptor {
            self.descriptor = descriptor;
            self.last_progress_us = us;
        }
        if us.saturating_sub(self.last_progress_us) >= PROGRESS_STALL_US {
            return Err(TimingFault::Stall);
        }
        Ok(self.block_us - us)
    }

    /// Completion-wait progress check. Called while total EOF is clear; any
    /// descriptor advance restarts the stall window. Once total EOF is set,
    /// the caller uses the completion predicate instead.
    pub(crate) fn observe_completion(
        &mut self,
        us: u64,
        descriptor: u32,
    ) -> Result<(), TimingFault> {
        if us < self.last_progress_us {
            return Err(TimingFault::Clock);
        }
        if descriptor != self.descriptor {
            self.descriptor = descriptor;
            self.last_progress_us = us;
        }
        if us.saturating_sub(self.last_progress_us) >= PROGRESS_STALL_US {
            Err(TimingFault::Stall)
        } else {
            Ok(())
        }
    }
}

/// Diagnostic envelope only. Allow one microsecond of timestamp quantization
/// and at most 250 us of link setup and observation latency.
pub(crate) fn completion(us: u64, expected_us: u64) -> Result<(), TimingFault> {
    if us < expected_us - 1 {
        Err(TimingFault::Short)
    } else if us > expected_us + 250 {
        Err(TimingFault::Stall)
    } else {
        Ok(())
    }
}

pub(crate) fn completion_with_budget(us: u64, expected_us: u64) -> Result<(), TimingFault> {
    completion(us, expected_us)
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct RefillStats {
    pub(crate) samples: u32,
    pub(crate) min_us: u64,
    pub(crate) mean_us: u64,
    pub(crate) p50_us: u64,
    pub(crate) p95_us: u64,
    pub(crate) p99_us: u64,
    pub(crate) max_us: u64,
}

pub(crate) fn summarize_refills(samples: &mut [u16]) -> RefillStats {
    if samples.is_empty() {
        return RefillStats::default();
    }
    samples.sort_unstable();
    let count = samples.len();
    let at = |percent: usize| {
        let index = (percent * count).div_ceil(100);
        u64::from(
            samples
                .get(index.saturating_sub(1).min(count - 1))
                .copied()
                .unwrap_or(0),
        )
    };
    let sum: u64 = samples.iter().map(|&value| u64::from(value)).sum();
    RefillStats {
        samples: count as u32,
        min_us: u64::from(samples[0]),
        mean_us: sum / (count as u64),
        p50_us: at(50),
        p95_us: at(95),
        p99_us: at(99),
        max_us: u64::from(samples[count - 1]),
    }
}

#[cfg(test)]
mod tests {
    use super::TimingFault::*;
    #[test]
    fn link_timestamp_rejects_missed_slots_without_accumulating_drift() {
        for first in [0, u64::from(u32::MAX) - 100, u64::MAX - 65_000] {
            for block in 1..30 {
                let target = block * 2120;
                let intended = first + target;
                let stop = intended - 230;
                assert_eq!(
                    launch_offsets(first, stop, target, intended + 20),
                    Ok((20, 250))
                );
                assert_eq!(
                    launch_offsets(first, stop + 1, target, intended + 21),
                    Err(Handoff)
                );
                assert_eq!(
                    launch_offsets(first, stop - 1, target, intended + 20),
                    Err(Handoff)
                );
                assert_eq!(
                    launch_offsets(first, stop, target, intended - 1),
                    Err(Handoff)
                );
                assert_eq!(launch_offsets(first, stop, target, stop - 1), Err(Clock));
            }
        }
        assert_eq!(launch_offsets(u64::MAX, 0, 2120, 1), Err(Clock));
    }

    #[test]
    fn launch_wait_uses_the_documented_late_and_spin_envelopes() {
        assert_eq!(launch_wait(2119, 2120), Ok(LaunchWait::Spin));
        assert_eq!(launch_wait(2120, 2120), Ok(LaunchWait::Ready));
        assert_eq!(launch_wait(2122, 2120), Ok(LaunchWait::Ready));
        assert_eq!(launch_wait(2140, 2120), Ok(LaunchWait::Ready));
        assert_eq!(launch_wait(2141, 2120), Err(Handoff));
        assert_eq!(spin_result(2119, 2120), Err(Handoff));
        assert_eq!(spin_result(2120, 2120), Ok(()));
        assert_eq!(spin_result(2130, 2120), Ok(()));
        assert_eq!(spin_result(2131, 2120), Err(Handoff));
        assert_eq!(launch_wait(u64::MAX, u64::MAX), Ok(LaunchWait::Ready));
        assert_eq!(launch_wait(u64::MAX, 0), Err(Handoff));
        assert_eq!(spin_result(u64::MAX, u64::MAX), Ok(()));
    }

    #[test]
    fn completion_watch_enforces_stall_until_total_eof() {
        let mut watch = ProgressWatch::new(0x3ffb_8a00, NORMAL40_IMAGE_SCHEDULE.block_us);
        assert_eq!(watch.observe_completion(100, 0x3ffb_8a54), Ok(()));
        assert_eq!(watch.observe_completion(599, 0x3ffb_8a54), Ok(()));
        assert_eq!(
            watch.observe_completion(600, 0x3ffb_8a54),
            Err(TimingFault::Stall)
        );
        assert_eq!(watch.observe_completion(600, 0x3ffb_8aa8), Ok(()));
        assert_eq!(
            watch.observe_completion(50, 0x3ffb_8aa8),
            Err(TimingFault::Clock)
        );
        let mut final_block = ProgressWatch::new(0x3ffb_9a60, NORMAL40_IMAGE_SCHEDULE.block_us);
        assert_eq!(
            final_block.observe_completion(500, 0x3ffb_9a60),
            Err(TimingFault::Stall)
        );
        assert_eq!(final_block.observe_completion(500, 0), Ok(()));
    }

    #[test]
    fn progress_watch_distinguishes_transient_idle_from_stalled_progress() {
        let mut watch = ProgressWatch::new(0x3ffb_8a00, NORMAL40_IMAGE_SCHEDULE.block_us);
        // Hardware-observed pattern: OUT_TOTAL_EOF clear while OUTLINK_DSCR
        // advances and TX_IDLE may stay set. Only progress is evaluated.
        assert_eq!(
            watch.observe(293, false, 0x3ffb_8a54),
            Ok(NORMAL40_IMAGE_SCHEDULE.block_us - 293)
        );
        assert_eq!(
            watch.observe(554, false, 0x3ffb_8aa8),
            Ok(NORMAL40_IMAGE_SCHEDULE.block_us - 554)
        );
        // The same descriptor for 499 us since progress is tolerated; at the
        // 500 us bound without an advance the block is stalled even if the
        // stale pointer is nonzero.
        assert_eq!(
            watch.observe(1053, false, 0x3ffb_8aa8),
            Ok(NORMAL40_IMAGE_SCHEDULE.block_us - 1053)
        );
        assert_eq!(watch.observe(1054, false, 0x3ffb_8aa8), Err(Stall));
        // A fresh descriptor transition restores forward progress.
        assert_eq!(
            watch.observe(1054, false, 0x3ffb_8afc),
            Ok(NORMAL40_IMAGE_SCHEDULE.block_us - 1054)
        );
        // Hardware-observed near-end transition: the descriptor pointer
        // can clear to 0 before OUT_TOTAL_EOF sets while the final filler
        // drains. That transition is progress; an unchanged 0 is not.
        let mut ending = ProgressWatch::new(0x3ffb_9a60, NORMAL40_IMAGE_SCHEDULE.block_us);
        assert_eq!(
            ending.observe(1857, false, 0),
            Ok(NORMAL40_IMAGE_SCHEDULE.block_us - 1857)
        );
        let mut stalled_end = ProgressWatch::new(0x3ffb_9a60, NORMAL40_IMAGE_SCHEDULE.block_us);
        assert_eq!(
            stalled_end.observe(100, false, 0),
            Ok(NORMAL40_IMAGE_SCHEDULE.block_us - 100)
        );
        assert_eq!(stalled_end.observe(600, false, 0), Err(Stall));
        // Zero reads from the launch state do not count until they change.
        let mut zero = ProgressWatch::new(0, NORMAL40_IMAGE_SCHEDULE.block_us);
        assert_eq!(
            zero.observe(499, false, 0),
            Ok(NORMAL40_IMAGE_SCHEDULE.block_us - 499)
        );
        assert_eq!(zero.observe(500, false, 0), Err(Stall));
        assert_eq!(
            zero.observe(500, false, 0x3ffb_8a00),
            Ok(NORMAL40_IMAGE_SCHEDULE.block_us - 500)
        );
    }

    #[test]
    fn refill_summary_uses_sorted_nearest_rank_and_handles_empty() {
        assert_eq!(summarize_refills(&mut []), RefillStats::default());
        let mut samples = [32u16, 10, 20, 40, 100, 60, 80, 90, 50, 70];
        let stats = summarize_refills(&mut samples);
        assert_eq!(stats.samples, 10);
        assert_eq!(stats.min_us, 10);
        assert_eq!(stats.mean_us, 55);
        assert_eq!(stats.p50_us, 50);
        assert_eq!(stats.p95_us, 100);
        assert_eq!(stats.p99_us, 100);
        assert_eq!(stats.max_us, 100);
        assert_eq!(
            &samples,
            &[10, 20, 32, 40, 50, 60, 70, 80, 90, 100],
            "summary sorts in place"
        );
    }

    #[test]
    fn production_budget_and_terminal_event_fault_boundaries() {
        for schedule in [NORMAL40_IMAGE_SCHEDULE, NORMAL80_IMAGE_SCHEDULE] {
            let cadence = ImageCadence::new(schedule.extra_pairs).unwrap();
            assert_eq!(cadence.extra_bytes(), schedule.extra_pairs as usize * 4);
            assert_eq!(
                cadence.frame_nanos(BLOCK_ROWS),
                Some(schedule.block_us * 1000)
            );
            let mut watch = ProgressWatch::new(100, schedule.block_us);
            assert_eq!(watch.observe(10, false, 100), Ok(schedule.block_us - 10));
            assert_eq!(watch.observe(schedule.block_us - 1, false, 112), Ok(1));
            assert_eq!(
                watch.observe(schedule.block_us, false, 112),
                Err(ProducerLate)
            );
            assert_eq!(watch.observe(u64::MAX, false, 112), Err(ProducerLate));
            let mut terminal = ProgressWatch::new(100, schedule.block_us);
            assert_eq!(terminal.observe(100, true, 112), Err(UnexpectedEnd));
            for expected in [schedule.block_us, UNIFORM_US] {
                assert_eq!(completion(expected - 2, expected), Err(Short));
                assert_eq!(completion(expected, expected), Ok(()));
                assert_eq!(completion(expected + 251, expected), Err(Stall));
            }
        }
        let cadence = ImageCadence::new(NORMAL40_IMAGE_SCHEDULE.extra_pairs).unwrap();
        assert_eq!(cadence.frame_nanos(720), Some(57_330_000));
        let cadence = ImageCadence::new(NORMAL80_IMAGE_SCHEDULE.extra_pairs).unwrap();
        assert_eq!(cadence.frame_nanos(720), Some(43_200_000));
        assert_eq!(
            NORMAL40_IMAGE_SCHEDULE.slot_us - NORMAL40_IMAGE_SCHEDULE.block_us,
            209
        );
        assert_eq!(
            NORMAL80_IMAGE_SCHEDULE.slot_us - NORMAL80_IMAGE_SCHEDULE.block_us,
            209
        );
    }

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

#[cfg(all(test, feature = "compact-native16"))]
mod reduced_tests {
    use super::*;

    #[test]
    fn reduced_filler_targets_derive_exact_cadence_and_slot_shrink() {
        for (target, pairs, row_ns, block_us, slot_us) in [
            (ReducedFillerTarget::Baseline, 890, 79_625, 1911, 2120),
            (ReducedFillerTarget::Row77, 848, 77_000, 1848, 2057),
            (ReducedFillerTarget::Row75, 816, 75_000, 1800, 2009),
            (ReducedFillerTarget::Row72, 768, 72_000, 1728, 1937),
            (ReducedFillerTarget::Row68, 704, 68_000, 1632, 1841),
            (ReducedFillerTarget::Row65, 656, 65_000, 1560, 1769),
            (ReducedFillerTarget::Row62, 608, 62_000, 1488, 1697),
            (ReducedFillerTarget::Row60, 576, 60_000, 1440, 1649),
            (ReducedFillerTarget::Row58, 544, 58_000, 1392, 1601),
            (ReducedFillerTarget::Row55, 496, 55_000, 1320, 1529),
            (ReducedFillerTarget::Row52, 448, 52_000, 1248, 1457),
            (ReducedFillerTarget::Row50, 416, 50_000, 1200, 1409),
        ] {
            let cadence = target.cadence().unwrap();
            assert_eq!(target.extra_pairs(), pairs);
            assert_eq!(cadence.extra_pairs(), pairs);
            assert_eq!(cadence.row_nanos(), Some(row_ns));
            assert_eq!(target.block_us(), block_us);
            assert_eq!(target.slot_us(), slot_us);
            assert_eq!(target.slot_us() - target.block_us(), REDUCED_SLOT_GAP_US);
            assert!(target.slot_us() - target.block_us() <= 250);
        }
    }

    #[test]
    fn reduced_progress_budget_and_completion_use_the_selected_block_time() {
        let mut watch = ProgressWatch::new_with_budget(100, 1800);
        assert_eq!(watch.observe(1799, false, 112), Ok(1));
        assert_eq!(
            watch.observe(1800, false, 112),
            Err(TimingFault::ProducerLate)
        );
        assert_eq!(completion_with_budget(1799, 1800), Ok(()));
        assert_eq!(completion_with_budget(1798, 1800), Err(TimingFault::Short));
        assert_eq!(completion_with_budget(2050, 1800), Ok(()));
        assert_eq!(completion_with_budget(2051, 1800), Err(TimingFault::Stall));
    }
}

#[cfg(test)]
mod cycle_tests {
    extern crate std;
    use crate::{
        FRAME_BYTES, Framebuffer, cycle_pattern,
        explicit_frame::{
            FusedPhase, ROW_STREAM_BYTES, encode_drive, initialize_tail,
            word::{WordKernel, WordTables},
        },
        refresh_plan::{FrameStep, full_step},
        waveform::GrayPhase,
    };
    #[repr(align(4))]
    struct Row([u8; ROW_STREAM_BYTES]);

    #[test]
    fn native_chart_all_frames_match_scalar_lanes_and_control_edges() {
        let mut bytes = std::vec![0;FRAME_BYTES];
        let mut fb = Framebuffer::new(&mut bytes).unwrap();
        cycle_pattern::draw(&mut fb, false);
        let mut tables = WordTables::EMPTY;
        let mut row = Row([0; ROW_STREAM_BYTES]);
        let mut lanes = [0u32; 8];
        let mut edges = [0u32; 4];
        for index in 0..58 {
            let frame = full_step(index).unwrap();
            let mut logical = [0; 320];
            let image = match frame {
                FrameStep::Uniform(byte) => {
                    logical.fill(byte);
                    encode_drive(&logical, &mut row.0);
                    None
                }
                FrameStep::Image(n) => {
                    let phase = FusedPhase::new(n).unwrap();
                    tables.prepare(&phase);
                    initialize_tail(&mut row.0);
                    Some((phase, GrayPhase::new(n).unwrap()))
                }
            };
            for input in bytes.as_chunks::<640>().0 {
                if let Some((phase, reference)) = &image {
                    WordKernel::Positioned4
                        .fill(phase, &tables, input, &mut row.0)
                        .unwrap();
                    reference.encode(input, &mut logical);
                }
                let mut last = 0x100u16;
                for (i, pair) in row.0.as_chunks::<4>().0.iter().enumerate() {
                    let low = u16::from_le_bytes([pair[2], pair[3]]);
                    let high = u16::from_le_bytes([pair[0], pair[1]]);
                    if i < 336 {
                        assert_eq!(low & 0xff00, if i < 320 { 0x400 } else { 0x500 });
                        assert_eq!(high, low | 0x800);
                        let expected = if i < 320 {
                            let b = logical[319 - i];
                            (b >> 6) | ((b >> 2) & 12) | ((b << 2) & 48) | (b << 6)
                        } else {
                            0
                        };
                        assert_eq!(high as u8, expected);
                        for (bit, total) in lanes.iter_mut().enumerate() {
                            *total += u32::from((high >> bit) & 1);
                        }
                        edges[0] += 1;
                        edges[1] += u32::from(high & 0x100 == 0);
                    } else {
                        assert_eq!(
                            low,
                            if (352..368).contains(&i) {
                                0x300
                            } else {
                                0x100
                            }
                        );
                        assert_eq!(high, low);
                    }
                    edges[2] += u32::from(last & 0x400 == 0 && low & 0x400 != 0);
                    edges[3] += u32::from(last & 0x200 == 0 && low & 0x200 != 0);
                    last = high;
                }
                assert_eq!(last, 0x100);
            }
        }
        assert_eq!(edges, [14_031_360, 13_363_200, 41_760, 41_760]);
        // Independent per-pixel histogram: lane 2*(x%4) + drive-1 for nonzero image codes, plus cleaning and park.
        assert_eq!(
            lanes,
            [
                5757610, 5682338, 5659055, 5662627, 5760020, 5682820, 5659595, 5662735
            ]
        );
    }
}
