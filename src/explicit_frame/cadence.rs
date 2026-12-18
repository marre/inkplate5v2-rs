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

pub(crate) const BLOCK_ROWS: usize = 24;
pub(crate) const SLOT_US: u64 = 2120;
pub(crate) const BLOCK_US: u64 = 1911;
pub(crate) const UNIFORM_US: u64 = 17280;
/// Documented allowed lateness for a link submission, including setup.
pub(crate) const LAUNCH_LATE_US: u64 = 20;
/// Allowed overshoot of the bounded spin once preparation is complete.
pub(crate) const SPIN_LATE_US: u64 = 10;

#[derive(Debug, Default)]
pub struct CycleReport {
    pub prefill_complete_us: Option<u64>,
    pub frames: usize,
    pub blocks: usize,
    pub max_refill_us: u64,
    pub max_late_us: u64,
    pub min_margin_us: u64,
    pub max_handoff_us: u64,
    pub uniform_range_us: [u64; 2],
    pub image_range_us: [u64; 2],
    pub elapsed_us: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum TimingFault {
    ProducerLate,
    UnexpectedEnd,
    Short,
    Stall,
    Handoff,
    Session,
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

/// Use the same progress observation window on the first cleaning chain
/// and on the first image block. Other cleaning frames retain their
/// original completion checks.
pub(crate) fn observe_launch(prefill: bool, frame: usize, block: usize, blocks: usize) -> bool {
    (prefill && frame == 0 && block == 0) || block.checked_add(1).is_some_and(|next| next < blocks)
}

/// Observe a prefilled block for its bounded progress window. Propagate
/// sample faults; reject a clock that does not monotonically advance.
pub(crate) fn observe_prefill<E>(
    mut sample: impl FnMut() -> Result<u64, E>,
    clock_error: E,
) -> Result<(), E> {
    let mut previous = 0;
    for _ in 0..100_000 {
        let now = sample()?;
        if now < previous {
            return Err(clock_error);
        }
        if now >= 1826 {
            return Ok(());
        }
        previous = now;
    }
    Err(clock_error)
}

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
}

impl ProgressWatch {
    pub(crate) const fn new(descriptor: u32) -> Self {
        Self {
            descriptor,
            last_progress_us: 0,
        }
    }

    /// Preserve the producer budget, reject early terminal EOF and
    /// descriptor-pointer stalls. Return the remaining producer margin.
    pub(crate) fn observe(
        &mut self,
        us: u64,
        total_eof: bool,
        descriptor: u32,
    ) -> Result<u64, TimingFault> {
        if us >= BLOCK_US {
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
        Ok(BLOCK_US - us)
    }
}

/// Diagnostic envelope only. Allow one microsecond of timestamp quantization
/// and at most 250 us of link setup and observation latency.
pub(crate) fn completion(us: u64, image: bool) -> Result<(), TimingFault> {
    let expected = if image { BLOCK_US } else { UNIFORM_US };
    if us < expected - 1 {
        Err(TimingFault::Short)
    } else if us > expected + 250 {
        Err(TimingFault::Stall)
    } else {
        Ok(())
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
    fn control_samples_uniform_without_changing_producer_schedule() {
        for frame in 0..48 {
            assert_eq!(observe_launch(true, frame, 0, 1), frame == 0);
            assert!(!observe_launch(false, frame, 0, 1));
        }
        assert!(observe_launch(true, 48, 0, 30));
        for frame in 48..57 {
            for block in 0..30 {
                assert_eq!(observe_launch(false, frame, block, 30), block != 29);
            }
        }
        assert!(!observe_launch(false, 57, 0, 1));
    }

    #[test]
    fn prefill_stops_at_first_fault_and_rejects_bad_clocks() {
        let mut samples = [Ok(10), Ok(1796), Err(UnexpectedEnd), Ok(1826)].into_iter();
        assert_eq!(
            observe_prefill(|| samples.next().unwrap(), Clock),
            Err(UnexpectedEnd)
        );
        assert_eq!(samples.next(), Some(Ok(1826)));
        assert_eq!(observe_prefill(|| Ok(5), Clock), Err(Clock));
        let mut times = [1796, 1795].into_iter();
        assert_eq!(
            observe_prefill(|| Ok(times.next().unwrap()), Clock),
            Err(Clock)
        );
        let mut times = [1796, 1825, 1826].into_iter();
        assert_eq!(observe_prefill(|| Ok(times.next().unwrap()), Clock), Ok(()));
        assert_eq!(times.next(), None);
    }

    #[test]
    fn progress_watch_distinguishes_transient_idle_from_stalled_progress() {
        let mut watch = ProgressWatch::new(0x3ffb_8a00);
        // Hardware-observed pattern: OUT_TOTAL_EOF clear while OUTLINK_DSCR
        // advances and TX_IDLE may stay set. Only progress is evaluated.
        assert_eq!(watch.observe(293, false, 0x3ffb_8a54), Ok(BLOCK_US - 293));
        assert_eq!(watch.observe(554, false, 0x3ffb_8aa8), Ok(BLOCK_US - 554));
        // The same descriptor for 499 us since progress is tolerated; at the
        // 500 us bound without an advance the block is stalled even if the
        // stale pointer is nonzero.
        assert_eq!(watch.observe(1053, false, 0x3ffb_8aa8), Ok(BLOCK_US - 1053));
        assert_eq!(watch.observe(1054, false, 0x3ffb_8aa8), Err(Stall));
        // A fresh descriptor transition restores forward progress.
        assert_eq!(watch.observe(1054, false, 0x3ffb_8afc), Ok(BLOCK_US - 1054));
        // Hardware-observed near-end transition: the descriptor pointer
        // can clear to 0 before OUT_TOTAL_EOF sets while the final filler
        // drains. That transition is progress; an unchanged 0 is not.
        let mut ending = ProgressWatch::new(0x3ffb_9a60);
        assert_eq!(ending.observe(1857, false, 0), Ok(BLOCK_US - 1857));
        let mut stalled_end = ProgressWatch::new(0x3ffb_9a60);
        assert_eq!(stalled_end.observe(100, false, 0), Ok(BLOCK_US - 100));
        assert_eq!(stalled_end.observe(600, false, 0), Err(Stall));
        // Zero reads from the launch state do not count until they change.
        let mut zero = ProgressWatch::new(0);
        assert_eq!(zero.observe(499, false, 0), Ok(BLOCK_US - 499));
        assert_eq!(zero.observe(500, false, 0), Err(Stall));
        assert_eq!(zero.observe(500, false, 0x3ffb_8a00), Ok(BLOCK_US - 500));
    }

    #[test]
    fn production_budget_and_terminal_event_fault_boundaries() {
        let cadence = ImageCadence::new(PROVISIONAL_IMAGE_EXTRA_PAIRS).unwrap();
        assert_eq!(cadence.extra_bytes(), 3560);
        assert_eq!(cadence.frame_nanos(BLOCK_ROWS), Some(BLOCK_US * 1000));
        assert_eq!(cadence.frame_nanos(720), Some(57_330_000));
        let mut watch = ProgressWatch::new(100);
        assert_eq!(watch.observe(10, false, 100), Ok(BLOCK_US - 10));
        assert_eq!(watch.observe(1910, false, 112), Ok(1));
        assert_eq!(watch.observe(1911, false, 112), Err(ProducerLate));
        assert_eq!(watch.observe(u64::MAX, false, 112), Err(ProducerLate));
        let mut terminal = ProgressWatch::new(100);
        assert_eq!(terminal.observe(100, true, 112), Err(UnexpectedEnd));
        for (image, us) in [(true, 1911), (false, 17280)] {
            assert_eq!(completion(us - 2, image), Err(Short));
            assert_eq!(completion(us, image), Ok(()));
            assert_eq!(completion(us + 251, image), Err(Stall));
        }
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
