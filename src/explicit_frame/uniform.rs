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
            Self::Uniform720 => 720,
        }
    }

    pub(crate) const fn plan(self) -> Plan {
        match self {
            Self::Single => Plan::Single,
            Self::TwoAsymmetric | Self::TwoUniform => Plan::Asymmetric,
            Self::TwoRepeated => Plan::RepeatPair,
            Self::Chain(rows) => Plan::Chain(rows),
            Self::Uniform32 => Plan::Uniform32,
            Self::Uniform720 => Plan::Uniform720,
        }
    }

    /// Distinct-address pairs vary the first payload. Repeated-address
    /// plans keep slot one as an opposite-pattern pointer trap.
    pub(crate) const fn patterns(self) -> (u8, u8) {
        match self {
            Self::Single | Self::TwoAsymmetric => (0x55, 0xaa),
            Self::TwoUniform => (0xaa, 0xaa),
            Self::TwoRepeated | Self::Chain(_) | Self::Uniform32 | Self::Uniform720 => (0xaa, 0x55),
        }
    }

    pub(crate) const fn expected_counts(self) -> UniformCounts {
        let rows = self.rows();
        let (d0_high, d1_high) = match self {
            Self::Single => (320, 0),
            Self::TwoAsymmetric => (320, 320),
            Self::TwoUniform
            | Self::TwoRepeated
            | Self::Chain(_)
            | Self::Uniform32
            | Self::Uniform720 => (0, (rows * 320) as u16),
        };
        UniformCounts {
            cl: (rows * 336) as u16,
            sph_low: (rows * 320) as u16,
            le: rows as u16,
            d0_high,
            d1_high,
        }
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
                ..Default::default()
            });
        }
        assert_eq!(progress.pads.samples, (PROGRESS_SAMPLES + 4) as u32);
        assert_eq!(progress.samples[0].unwrap().us, 0);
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
        for plan in UniformPlan::ALL {
            let (a, b) = plan.patterns();
            let ra = count_row(a);
            let rb = count_row(b);
            let expected = plan.expected_counts();
            let rows = plan.rows();
            let counts = match plan {
                UniformPlan::Single => ra,
                UniformPlan::TwoAsymmetric | UniformPlan::TwoUniform => (
                    ra.0 + rb.0,
                    ra.1 + rb.1,
                    ra.2 + rb.2,
                    ra.3 + rb.3,
                    ra.4 + rb.4,
                ),
                UniformPlan::TwoRepeated
                | UniformPlan::Chain(_)
                | UniformPlan::Uniform32
                | UniformPlan::Uniform720 => (
                    (ra.0 as usize * rows) as u16,
                    (ra.1 as usize * rows) as u16,
                    (ra.2 as usize * rows) as u16,
                    (ra.3 as usize * rows) as u16,
                    (ra.4 as usize * rows) as u16,
                ),
            };
            assert_eq!(
                UniformCounts {
                    cl: counts.0,
                    sph_low: counts.1,
                    le: counts.2,
                    d0_high: counts.3,
                    d1_high: counts.4,
                },
                expected
            );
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
    }
}
