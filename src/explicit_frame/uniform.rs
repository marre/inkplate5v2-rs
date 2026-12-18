// SPDX-License-Identifier: Apache-2.0
//! Pure row-plan and independent count expectations for the logic-only
//! uniform qualification path.

use super::Plan;

/// Classic ESP32 GPIO_FUNCn_OUT_SEL_CFG bits 11:0. Check both inversions,
/// software output enable and the selected lane. Ignore reserved bits.
#[cfg(any(test, feature = "explicit-uniform-logic"))]
pub(crate) fn route_matches(lane: u16, readback: u32) -> bool {
    readback & 0xfff == (1 << 10) | u32::from(lane)
}

#[cfg(any(test, feature = "explicit-uniform-logic"))]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct ClockRelease {
    pub driven_high: bool,
    pub handover_high: bool,
    pub released_high: bool,
    pub before_pause: u16,
    pub after_release: u16,
}

#[cfg(any(test, feature = "explicit-uniform-logic"))]
impl ClockRelease {
    pub(crate) fn valid(self) -> bool {
        !self.driven_high
            && !self.handover_high
            && self.released_high
            && self.before_pause == self.after_release
    }
}

/// Sixteen-bit PCNT-visible edge totals. The classic ESP32 counter wraps
/// modulo 65536; the 720-row values are compared modulo that width.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct UniformCounts {
    pub cl: u16,
    pub sph_low: u16,
    pub le: u16,
    pub d0_high: u16,
    pub d1_high: u16,
}

/// CPU-observed levels of the five input-enabled routed lanes.
/// Bit order: 0 = CL, 1 = SPH, 2 = LE, 3 = D0, 4 = D1.
pub const TAP_LANE_MASK: u8 = 0x1f;

pub(crate) const SESSION_ROWS: usize = 720;

/// Maximum elapsed time between counter snapshots for exact accumulation.
/// At the configured 16 MHz CL ceiling this bounds each interval well
/// below one 65536-edge wrap; a larger gap or implausible delta rejects
/// exact accumulation rather than trusting a wrapping residue.
pub const MAX_EXACT_GAP_US: u32 = 1000;
const MAX_EDGES_PER_US: u64 = 32;
const EDGE_SLACK: u64 = 128;

/// Non-wrapping PCNT totals accumulated from bounded snapshots.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct UniformExactCounts {
    pub cl: u64,
    pub sph_low: u64,
    pub le: u64,
    pub d0_high: u64,
    pub d1_high: u64,
}

impl UniformExactCounts {
    pub(crate) const ZERO: Self = Self {
        cl: 0,
        sph_low: 0,
        le: 0,
        d0_high: 0,
        d1_high: 0,
    };

    pub(crate) const fn add(self, other: Self) -> Self {
        Self {
            cl: self.cl + other.cl,
            sph_low: self.sph_low + other.sph_low,
            le: self.le + other.le,
            d0_high: self.d0_high + other.d0_high,
            d1_high: self.d1_high + other.d1_high,
        }
    }

    pub(crate) const fn residues(self) -> UniformCounts {
        UniformCounts {
            cl: self.cl as u16,
            sph_low: self.sph_low as u16,
            le: self.le as u16,
            d0_high: self.d0_high as u16,
            d1_high: self.d1_high as u16,
        }
    }
}

/// Hardware edge totals for a uniform logical row byte. D0/D1 output bits
/// come from logical bits 6/7 after the right-to-left pixel reversal.
pub(crate) const fn uniform_exact(pattern: u8, rows: usize) -> UniformExactCounts {
    let rows = rows as u64;
    UniformExactCounts {
        cl: rows * 336,
        sph_low: rows * 320,
        le: rows,
        d0_high: if pattern & 0x40 != 0 { rows * 320 } else { 0 },
        d1_high: if pattern & 0x80 != 0 { rows * 320 } else { 0 },
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CountAccumulator {
    last_counts: UniformCounts,
    last_us: u32,
    total: UniformExactCounts,
    max_gap_us: u32,
    updates: u32,
    valid: bool,
}

impl Default for CountAccumulator {
    fn default() -> Self {
        Self {
            last_counts: UniformCounts::ZERO,
            last_us: 0,
            total: UniformExactCounts::ZERO,
            max_gap_us: 0,
            updates: 0,
            valid: true,
        }
    }
}

impl CountAccumulator {
    pub(crate) fn update(&mut self, us: u32, counts: UniformCounts) {
        if us < self.last_us {
            self.valid = false;
        }
        let gap = us.saturating_sub(self.last_us);
        self.max_gap_us = self.max_gap_us.max(gap);
        if gap > MAX_EXACT_GAP_US {
            self.valid = false;
        }
        let deltas = [
            u64::from(counts.cl.wrapping_sub(self.last_counts.cl)),
            u64::from(counts.sph_low.wrapping_sub(self.last_counts.sph_low)),
            u64::from(counts.le.wrapping_sub(self.last_counts.le)),
            u64::from(counts.d0_high.wrapping_sub(self.last_counts.d0_high)),
            u64::from(counts.d1_high.wrapping_sub(self.last_counts.d1_high)),
        ];
        if gap == 0 {
            if counts != self.last_counts {
                self.valid = false;
            }
        } else {
            let bound = u64::from(gap) * MAX_EDGES_PER_US + EDGE_SLACK;
            if deltas.iter().any(|&delta| delta > bound) {
                self.valid = false;
            }
        }
        self.total = UniformExactCounts {
            cl: self.total.cl + deltas[0],
            sph_low: self.total.sph_low + deltas[1],
            le: self.total.le + deltas[2],
            d0_high: self.total.d0_high + deltas[3],
            d1_high: self.total.d1_high + deltas[4],
        };
        self.last_counts = counts;
        self.last_us = us;
        self.updates = self.updates.saturating_add(1);
    }

    pub(crate) fn finish(mut self, us: u32, counts: UniformCounts) -> Self {
        self.update(us, counts);
        self
    }

    pub(crate) fn exact(&self) -> Option<UniformExactCounts> {
        self.valid.then_some(self.total)
    }

    pub(crate) fn max_gap_us(&self) -> u32 {
        self.max_gap_us
    }

    pub(crate) fn updates(&self) -> u32 {
        self.updates
    }

    #[cfg(test)]
    pub(crate) fn total(&self) -> UniformExactCounts {
        self.total
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PadTally {
    pub saw_high: u8,
    pub saw_low: u8,
    pub last: u8,
    pub transitions: u32,
    pub samples: u32,
}

impl PadTally {
    pub(crate) fn record(&mut self, lanes: u8) {
        let lanes = lanes & TAP_LANE_MASK;
        self.saw_high |= lanes;
        self.saw_low |= !lanes & TAP_LANE_MASK;
        if self.samples != 0 && lanes != self.last {
            self.transitions = self.transitions.saturating_add(1);
        }
        self.last = lanes;
        self.samples = self.samples.saturating_add(1);
    }

    pub(crate) fn merge(&mut self, other: Self) {
        self.saw_high |= other.saw_high;
        self.saw_low |= other.saw_low;
        self.last = other.last;
        self.transitions = self.transitions.saturating_add(other.transitions);
        self.samples = self.samples.saturating_add(other.samples);
    }
}

/// Read-only I2S DMA status captured alongside a counter sample.
/// Values are raw registers; interpretation is limited to diagnostics.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct I2sProgress {
    pub out_link: u32,
    pub outlink_dscr: u32,
    pub outlink_dscr_bf0: u32,
    pub outlink_dscr_bf1: u32,
    pub out_eof_des: u32,
    pub out_eof_bfr_des: u32,
    pub int_raw: u32,
    pub state: u32,
    pub conf: u32,
    pub lc_conf: u32,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ProgressSample {
    pub us: u32,
    pub counts: UniformCounts,
    pub lanes: u8,
    /// Sequential reads following the PCNT snapshot. Never a stop predicate.
    pub state: u32,
    pub int_raw: u32,
    pub outlink_dscr: u32,
}

pub const PROGRESS_SAMPLES: usize = 16;

/// Chain progress gathered without pausing counters or touching packets.
/// Pad tallies are CPU samples, not edge counters. Times are relative
/// to the link start and include poll overhead.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    pub samples: [Option<ProgressSample>; PROGRESS_SAMPLES],
    pub pads: PadTally,
    pub fifo_ready_us: u32,
    pub tx_started_us: u32,
    pub complete_us: u32,
    pub chain_us: u32,
    pub exact: Option<UniformExactCounts>,
    pub exact_max_gap_us: u32,
    pub exact_updates: u32,
    pub end_i2s: I2sProgress,
    pub end: Option<ProgressSample>,
}

impl Progress {
    pub(crate) fn record_pad(&mut self, lanes: u8) {
        self.pads.record(lanes);
    }

    pub(crate) fn wants_sample(&self) -> bool {
        self.samples.iter().any(|slot| slot.is_none())
    }

    pub(crate) fn push_sample(&mut self, sample: ProgressSample) {
        if let Some(slot) = self.samples.iter_mut().find(|slot| slot.is_none()) {
            *slot = Some(sample);
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum UniformPlan {
    Single,
    TwoAsymmetric,
    TwoUniform,
    TwoRepeated,
    Chain(usize),
    Uniform32,
    Uniform720,
    Session { frame: usize, pattern: u8 },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum UniformSessionKind {
    Two,
    Batch8,
    CleaningParking,
}

impl UniformSessionKind {
    pub(crate) const fn from_chains(chains: usize) -> Option<Self> {
        match chains {
            2 => Some(Self::Two),
            8 => Some(Self::Batch8),
            49 => Some(Self::CleaningParking),
            _ => None,
        }
    }

    pub(crate) const fn chains(self) -> usize {
        match self {
            Self::Two => 2,
            Self::Batch8 => 8,
            Self::CleaningParking => 49,
        }
    }

    pub(crate) fn pattern(self, index: usize) -> Option<u8> {
        if index >= self.chains() {
            return None;
        }
        match self {
            Self::Two => Some(if index == 0 { 0xaa } else { 0x55 }),
            Self::Batch8 => Some([0xaa, 0x55, 0x00, 0xff][index % 4]),
            Self::CleaningParking => {
                let step = if index < crate::refresh_plan::CLEAN_FRAMES {
                    crate::refresh_plan::full_step(index)
                } else {
                    crate::refresh_plan::full_step(
                        crate::refresh_plan::CLEAN_FRAMES + crate::waveform::PHASES,
                    )
                };
                match step {
                    Some(crate::refresh_plan::FrameStep::Uniform(byte)) => Some(byte),
                    _ => None,
                }
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn pattern_count(self, pattern: u8) -> usize {
        (0..self.chains())
            .filter(|&index| self.pattern(index) == Some(pattern))
            .count()
    }
}

impl UniformCounts {
    pub(crate) const ZERO: Self = Self {
        cl: 0,
        sph_low: 0,
        le: 0,
        d0_high: 0,
        d1_high: 0,
    };
}

impl UniformPlan {
    pub(crate) const ALL: [Self; 10] = [
        Self::Single,
        Self::TwoAsymmetric,
        Self::TwoUniform,
        Self::TwoRepeated,
        Self::Chain(3),
        Self::Chain(4),
        Self::Chain(8),
        Self::Chain(16),
        Self::Uniform32,
        Self::Uniform720,
    ];

    pub(crate) const fn from_rows(rows: usize) -> Option<Self> {
        match rows {
            1 => Some(Self::Single),
            2 => Some(Self::TwoAsymmetric),
            3 | 4 | 8 | 16 => Some(Self::Chain(rows)),
            32 => Some(Self::Uniform32),
            720 => Some(Self::Uniform720),
            _ => None,
        }
    }

    pub(crate) const fn rows(self) -> usize {
        match self {
            Self::Single => 1,
            Self::TwoAsymmetric | Self::TwoUniform | Self::TwoRepeated => 2,
            Self::Chain(rows) => rows,
            Self::Uniform32 => 32,
            Self::Uniform720 | Self::Session { .. } => SESSION_ROWS,
        }
    }

    pub(crate) const fn plan(self) -> Plan {
        match self {
            Self::Single => Plan::Single,
            Self::TwoAsymmetric | Self::TwoUniform => Plan::Asymmetric,
            Self::TwoRepeated => Plan::RepeatPair,
            Self::Chain(rows) => Plan::Chain(rows),
            Self::Uniform32 => Plan::Uniform32,
            Self::Uniform720 | Self::Session { .. } => Plan::Uniform720,
        }
    }

    /// Distinct-address pairs vary the first payload. Repeated-address
    /// plans keep slot one as an opposite-pattern pointer trap that flips
    /// both observed data bits (D0/D1) when resolved through the wire map.
    pub(crate) const fn patterns(self) -> (u8, u8) {
        match self {
            Self::Single | Self::TwoAsymmetric => (0x55, 0xaa),
            Self::TwoUniform => (0xaa, 0xaa),
            Self::TwoRepeated | Self::Chain(_) | Self::Uniform32 | Self::Uniform720 => (0xaa, 0x55),
            Self::Session { pattern, .. } => (pattern, pattern ^ 0xc0),
        }
    }

    pub(crate) const fn expected_exact_counts(self) -> UniformExactCounts {
        match self {
            Self::Single => uniform_exact(self.patterns().0, 1),
            Self::TwoAsymmetric | Self::TwoUniform => {
                let (first, second) = self.patterns();
                uniform_exact(first, 1).add(uniform_exact(second, 1))
            }
            Self::TwoRepeated
            | Self::Chain(_)
            | Self::Uniform32
            | Self::Uniform720
            | Self::Session { .. } => uniform_exact(self.patterns().0, self.rows()),
        }
    }

    pub(crate) const fn expected_counts(self) -> UniformCounts {
        self.expected_exact_counts().residues()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn release_requires_low_through_handover_then_high_and_stable_counts() {
        let good = super::ClockRelease {
            driven_high: false,
            handover_high: false,
            released_high: true,
            before_pause: 336,
            after_release: 336,
        };
        assert!(good.valid());
        for bad in [
            super::ClockRelease {
                driven_high: true,
                ..good
            },
            super::ClockRelease {
                handover_high: true,
                ..good
            },
            super::ClockRelease {
                released_high: false,
                ..good
            },
            super::ClockRelease {
                after_release: 337,
                ..good
            },
        ] {
            assert!(!bad.valid());
        }
    }

    #[test]
    fn explicit_matrix_requires_software_enable_and_noninverted_lane() {
        assert!(super::route_matches(174, 0x4ae));
        assert!(super::route_matches(185, 0x4b9));
        for wrong in [0x0b9, 0x6b9, 0xcb9, 0x4b8] {
            assert!(!super::route_matches(185, wrong));
        }
    }

    use super::*;
    use crate::{
        explicit_frame::{ROW_STREAM_BYTES, encode_drive},
        waveform::DRIVE_ROW_BYTES,
    };

    #[test]
    fn uniform_pair_changes_only_first_payload_at_fixed_addresses() {
        let control = UniformPlan::TwoUniform;
        assert_eq!(control.rows(), 2);
        assert_eq!(control.patterns(), (0xaa, 0xaa));
        assert_eq!(control.plan(), UniformPlan::TwoAsymmetric.plan());
        assert_eq!(control.plan().entry(0), Some((0, Some(1))));
        assert_eq!(control.plan().entry(1), Some((1, None)));
        assert_eq!(control.plan().entry(2), None);
        assert_eq!(
            control.expected_counts(),
            UniformCounts {
                cl: 672,
                sph_low: 640,
                le: 2,
                d0_high: 0,
                d1_high: 640
            }
        );
    }

    #[test]
    fn repeat_pair_keeps_both_descriptors_on_slot_zero() {
        let control = UniformPlan::TwoRepeated;
        assert_eq!(control.rows(), 2);
        assert_eq!(control.patterns(), (0xaa, 0x55));
        assert_eq!(control.plan().entry(0), Some((0, Some(1))));
        assert_eq!(control.plan().entry(1), Some((0, None)));
        assert_eq!(control.plan().entry(2), None);
        assert_eq!(
            control.expected_counts(),
            UniformPlan::TwoUniform.expected_counts()
        );
    }

    #[test]
    fn row_counts_map_to_plans_and_patterns() {
        for (rows, plan) in [
            (1, UniformPlan::Single),
            (2, UniformPlan::TwoAsymmetric),
            (3, UniformPlan::Chain(3)),
            (4, UniformPlan::Chain(4)),
            (8, UniformPlan::Chain(8)),
            (16, UniformPlan::Chain(16)),
            (32, UniformPlan::Uniform32),
            (720, UniformPlan::Uniform720),
        ] {
            assert_eq!(UniformPlan::from_rows(rows), Some(plan));
            assert_eq!(plan.rows(), rows);
            assert_eq!(plan.plan().rows(), rows);
            assert_eq!(plan.plan().entry(rows), None);
            if rows > 2 {
                assert_eq!(plan.patterns(), (0xaa, 0x55));
                for i in 0..rows {
                    let (slot, next) = plan.plan().entry(i).unwrap();
                    assert_eq!(slot, 0);
                    assert_eq!(next, (i + 1 < rows).then_some(i + 1));
                }
            }
        }
        assert_eq!(UniformPlan::from_rows(0), None);
        assert_eq!(UniformPlan::from_rows(5), None);
        assert_eq!(UniformPlan::from_rows(15), None);
        assert_eq!(UniformPlan::from_rows(719), None);
        assert_eq!(UniformPlan::from_rows(721), None);
        assert_eq!(UniformPlan::Single.patterns(), (0x55, 0xaa));
        assert_eq!(UniformPlan::TwoAsymmetric.patterns(), (0x55, 0xaa));
        assert_eq!(UniformPlan::Uniform32.patterns(), (0xaa, 0x55));
        assert_eq!(UniformPlan::Uniform720.patterns(), (0xaa, 0x55));
    }

    #[test]
    fn pad_tally_records_both_levels_transitions_and_caps_mask() {
        let mut tally = PadTally::default();
        tally.record(0x15);
        assert_eq!((tally.saw_high, tally.saw_low), (0x15, 0x0a));
        assert_eq!(tally.transitions, 0);
        tally.record(0x0a);
        assert_eq!((tally.saw_high, tally.saw_low), (0x1f, 0x1f));
        assert_eq!(tally.transitions, 1);
        tally.record(0xff);
        assert_eq!(tally.last, 0x1f);
        assert_eq!(tally.transitions, 2);
        assert_eq!(tally.samples, 3);
    }

    #[test]
    fn progress_keeps_first_sixteen_samples_and_records_pads() {
        let mut progress = Progress::default();
        for index in 0..PROGRESS_SAMPLES + 4 {
            progress.record_pad((index % 0x20) as u8);
            progress.push_sample(ProgressSample {
                us: index as u32,
                state: (index % 2) as u32,
                int_raw: if index == 3 { 0x82a } else { 0x2a },
                outlink_dscr: 0x3ffb89e8 + 12 * index as u32,
                ..Default::default()
            });
        }
        assert_eq!(progress.pads.samples, (PROGRESS_SAMPLES + 4) as u32);
        assert_eq!(progress.samples[0].unwrap().us, 0);
        let sample = progress.samples[3].unwrap();
        assert_eq!(
            (sample.us, sample.state, sample.int_raw, sample.outlink_dscr),
            (3, 1, 0x82a, 0x3ffb8a0c)
        );
        assert_eq!(
            progress.samples[PROGRESS_SAMPLES - 1].unwrap().us,
            (PROGRESS_SAMPLES - 1) as u32
        );
        assert!(progress.samples.iter().all(|slot| slot.is_some()));
    }

    fn count_row(pattern: u8) -> (u16, u16, u16, u16, u16) {
        let logical = [pattern; DRIVE_ROW_BYTES];
        let mut row = [0; ROW_STREAM_BYTES];
        encode_drive(&logical, &mut row);
        let mut previous = 0x0100_u16;
        let mut cl = 0;
        let mut sph_low = 0;
        let mut le = 0;
        let mut d0_high = 0;
        let mut d1_high = 0;
        for word in row.as_chunks::<4>().0.iter().flat_map(|pair| {
            [
                u16::from_le_bytes([pair[2], pair[3]]),
                u16::from_le_bytes([pair[0], pair[1]]),
            ]
        }) {
            if word & 0x0800 != 0 && previous & 0x0800 == 0 {
                cl += 1;
                if word & 0x0100 == 0 {
                    sph_low += 1;
                }
                if word & 1 != 0 {
                    d0_high += 1;
                }
                if word & 2 != 0 {
                    d1_high += 1;
                }
            }
            if word & 0x0200 != 0 && previous & 0x0200 == 0 {
                le += 1;
            }
            previous = word;
        }
        (cl, sph_low, le, d0_high, d1_high)
    }

    #[test]
    fn expected_counts_match_decoded_wire_rows() {
        let first = count_row(0x55);
        let second = count_row(0xaa);
        assert_eq!(first, (336, 320, 1, 320, 0));
        assert_eq!(second, (336, 320, 1, 0, 320));
        for pattern in [0x00, 0x40, 0x80, 0xc0, 0x55, 0xaa, 0xff] {
            let (cl, sph_low, le, d0_high, d1_high) = count_row(pattern);
            assert_eq!(
                uniform_exact(pattern, 1),
                UniformExactCounts {
                    cl: u64::from(cl),
                    sph_low: u64::from(sph_low),
                    le: u64::from(le),
                    d0_high: u64::from(d0_high),
                    d1_high: u64::from(d1_high),
                }
            );
        }
        for plan in UniformPlan::ALL {
            let (a, b) = plan.patterns();
            let ra = count_row(a);
            let rb = count_row(b);
            let expected = plan.expected_counts();
            let rows = plan.rows();
            let exact = match plan {
                UniformPlan::Single => UniformExactCounts {
                    cl: u64::from(ra.0),
                    sph_low: u64::from(ra.1),
                    le: u64::from(ra.2),
                    d0_high: u64::from(ra.3),
                    d1_high: u64::from(ra.4),
                },
                UniformPlan::TwoAsymmetric | UniformPlan::TwoUniform => UniformExactCounts {
                    cl: u64::from(ra.0 + rb.0),
                    sph_low: u64::from(ra.1 + rb.1),
                    le: u64::from(ra.2 + rb.2),
                    d0_high: u64::from(ra.3 + rb.3),
                    d1_high: u64::from(ra.4 + rb.4),
                },
                UniformPlan::TwoRepeated
                | UniformPlan::Chain(_)
                | UniformPlan::Uniform32
                | UniformPlan::Uniform720
                | UniformPlan::Session { .. } => UniformExactCounts {
                    cl: u64::from(ra.0) * rows as u64,
                    sph_low: u64::from(ra.1) * rows as u64,
                    le: u64::from(ra.2) * rows as u64,
                    d0_high: u64::from(ra.3) * rows as u64,
                    d1_high: u64::from(ra.4) * rows as u64,
                },
            };
            assert_eq!(exact, plan.expected_exact_counts());
            assert_eq!(exact.residues(), expected);
        }
        assert_eq!(
            UniformPlan::Uniform720.expected_counts(),
            UniformCounts {
                cl: 45312,
                sph_low: 33792,
                le: 720,
                d0_high: 0,
                d1_high: 33792,
            }
        );
        assert_eq!(
            UniformPlan::Uniform720.expected_exact_counts(),
            UniformExactCounts {
                cl: 241_920,
                sph_low: 230_400,
                le: 720,
                d0_high: 0,
                d1_high: 230_400,
            }
        );
    }

    #[test]
    fn session_sequences_cover_patterns_traps_and_exact_totals() {
        for kind in [
            UniformSessionKind::Two,
            UniformSessionKind::Batch8,
            UniformSessionKind::CleaningParking,
        ] {
            let chains = kind.chains();
            assert_eq!(kind.pattern(chains), None);
            let mut total = UniformExactCounts::ZERO;
            for frame in 0..chains {
                let pattern = kind.pattern(frame).unwrap();
                let plan = UniformPlan::Session { frame, pattern };
                assert_eq!(plan.rows(), SESSION_ROWS);
                assert_eq!(plan.plan().rows(), SESSION_ROWS);
                assert_eq!(plan.plan().entry(SESSION_ROWS), None);
                let (first, trap) = plan.patterns();
                assert_eq!(first, pattern);
                let actual = uniform_exact(pattern, 1);
                let trapped = uniform_exact(trap, 1);
                assert_ne!(
                    (actual.d0_high, actual.d1_high),
                    (trapped.d0_high, trapped.d1_high)
                );
                let expected = plan.expected_exact_counts();
                assert_eq!(expected, uniform_exact(pattern, SESSION_ROWS));
                assert_eq!(plan.expected_counts(), expected.residues());
                total = total.add(expected);
            }
            let expected = match kind {
                UniformSessionKind::Two => UniformExactCounts {
                    cl: 483_840,
                    sph_low: 460_800,
                    le: 1_440,
                    d0_high: 230_400,
                    d1_high: 230_400,
                },
                UniformSessionKind::Batch8 => UniformExactCounts {
                    cl: 1_935_360,
                    sph_low: 1_843_200,
                    le: 5_760,
                    d0_high: 921_600,
                    d1_high: 921_600,
                },
                UniformSessionKind::CleaningParking => UniformExactCounts {
                    cl: 11_854_080,
                    sph_low: 11_289_600,
                    le: 35_280,
                    d0_high: 5_299_200,
                    d1_high: 5_529_600,
                },
            };
            assert_eq!(total, expected);
        }
        assert_eq!(
            UniformSessionKind::from_chains(2),
            Some(UniformSessionKind::Two)
        );
        assert_eq!(
            UniformSessionKind::from_chains(8),
            Some(UniformSessionKind::Batch8)
        );
        assert_eq!(
            UniformSessionKind::from_chains(49),
            Some(UniformSessionKind::CleaningParking)
        );
        assert_eq!(UniformSessionKind::from_chains(1), None);
        assert_eq!(UniformSessionKind::from_chains(50), None);
        let cleaning = UniformSessionKind::CleaningParking;
        assert_eq!(cleaning.pattern_count(0xaa), 23);
        assert_eq!(cleaning.pattern_count(0x55), 22);
        assert_eq!(cleaning.pattern_count(0x00), 3);
        assert_eq!(cleaning.pattern_count(0xff), 1);
    }

    #[test]
    fn exact_accumulator_handles_multiple_wraps_and_rejects_ambiguous_gaps() {
        let target = UniformExactCounts {
            cl: 241_920,
            sph_low: 230_400,
            le: 720,
            d0_high: 0,
            d1_high: 230_400,
        };
        let mut accumulator = CountAccumulator::default();
        for step in 1..=200_u64 {
            let sample = |value: u64| (value * step / 200) as u16;
            accumulator.update(
                (step * 100) as u32,
                UniformCounts {
                    cl: sample(target.cl),
                    sph_low: sample(target.sph_low),
                    le: sample(target.le),
                    d0_high: sample(target.d0_high),
                    d1_high: sample(target.d1_high),
                },
            );
        }
        assert_eq!(accumulator.exact(), Some(target));
        assert_eq!(accumulator.max_gap_us(), 100);
        assert_eq!(accumulator.updates(), 200);
        assert_eq!(accumulator.total(), target);

        let mut stalled = CountAccumulator::default();
        stalled.update(0, UniformCounts::ZERO);
        stalled.update(MAX_EXACT_GAP_US + 1, UniformCounts::ZERO);
        assert_eq!(stalled.exact(), None);
        assert_eq!(stalled.max_gap_us(), MAX_EXACT_GAP_US + 1);

        let mut reversed = CountAccumulator::default();
        reversed.update(100, UniformCounts::ZERO);
        reversed.update(99, UniformCounts::ZERO);
        assert_eq!(reversed.exact(), None);

        let mut implausible = CountAccumulator::default();
        implausible.update(
            1,
            UniformCounts {
                cl: 60_000,
                ..UniformCounts::ZERO
            },
        );
        assert_eq!(implausible.exact(), None);

        let mut zero_gap = CountAccumulator::default();
        zero_gap.update(0, UniformCounts::ZERO);
        zero_gap.update(
            0,
            UniformCounts {
                le: 1,
                ..UniformCounts::ZERO
            },
        );
        assert_eq!(zero_gap.exact(), None);
    }

    #[test]
    fn pad_tally_merge_accumulates_session_coverage() {
        let mut a = PadTally::default();
        a.record(0x15);
        a.record(0x0a);
        let mut b = PadTally::default();
        b.record(0x11);
        b.record(0x02);
        a.merge(b);
        assert_eq!(a.saw_high, 0x1f);
        assert_eq!(a.saw_low, 0x1f);
        assert_eq!(a.transitions, 2);
        assert_eq!(a.samples, 4);
        assert_eq!(a.last, 0x02);
    }
}
