// SPDX-License-Identifier: Apache-2.0

//! Portable timing compiler and finite descriptor plan. No peripheral access.

use crate::{
    HEIGHT, ROW_BYTES,
    scanline::{PAD_BYTES, reverse_pixels},
    waveform::{DRIVE_ROW_BYTES, pair_codes},
};

#[cfg(any(test, feature = "explicit-input-controls"))]
pub(crate) mod cadence;
#[cfg(any(test, feature = "explicit-input-controls"))]
pub(crate) mod word;
#[cfg(any(test, feature = "explicit-input-controls"))]
use word::{CompactTables, WordKernel, WordTables};
#[cfg(any(test, feature = "explicit-uniform-logic"))]
pub(crate) mod uniform;

/// Explicit 16-bit LCD CONF1 profile: TX_PCM_CONF=1, TX_PCM_BYPASS=1,
/// RX_PCM_BYPASS=1. TX_STOP_EN (bit 8) stays clear: with it set, a
/// multi-descriptor TX chain froze the parallel output after row 0
/// while the DMA still consumed the remaining descriptors. Finite
/// explicit chains stop with the checked link/TX_STOP sequence.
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
pub(crate) const STREAM_SIZES: [usize; 3] = [8, 16, 32];
pub(crate) const STREAM_ROWS: usize = 640;
pub(crate) const HALF_BYTES: usize = 16 * ROW_STREAM_BYTES;
pub(crate) const STREAM_BYTES: usize = 4 * HALF_BYTES;
pub const COPY_STORAGE_BYTES: usize = STREAM_ROWS * ROW_STREAM_BYTES;

pub const COMPACT_STORAGE_BYTES: usize = STREAM_ROWS * DRIVE_ROW_BYTES;

/// Detached source-locality controls. All windows divide the 640-row
/// trial and contain a whole number of each supported block size.
#[cfg(any(test, feature = "explicit-input-controls"))]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StreamInput {
    Full,
    PsramWindow,
    SramWindow,
    SramRepeated,
    Words(WordKernel),
    WordsImage(WordKernel),
    WordsImagePaced(WordKernel),
    DetachedCycle,
    DetachedPrefill,
    WordsPsramWindow(WordKernel),
    WordsSramWindow(WordKernel),
    WordsSramRepeated(WordKernel),
    CompactFull,
    CompactPsramWindow,
    CompactSramWindow,
    CompactLut4,
}

#[cfg(any(test, feature = "explicit-input-controls"))]
impl StreamInput {
    pub(crate) const fn range(self) -> core::ops::Range<usize> {
        match self {
            Self::Full | Self::CompactFull | Self::CompactLut4 | Self::Words(_) => 0..STREAM_ROWS,
            Self::WordsImage(_)
            | Self::WordsImagePaced(_)
            | Self::DetachedCycle
            | Self::DetachedPrefill => 0..HEIGHT,
            Self::PsramWindow
            | Self::SramWindow
            | Self::CompactPsramWindow
            | Self::CompactSramWindow
            | Self::WordsPsramWindow(_)
            | Self::WordsSramWindow(_) => 320..352,
            Self::SramRepeated | Self::WordsSramRepeated(_) => 112..144,
        }
    }

    pub(crate) const fn compact(self) -> bool {
        matches!(
            self,
            Self::CompactFull
                | Self::CompactPsramWindow
                | Self::CompactSramWindow
                | Self::CompactLut4
        )
    }

    pub(crate) const fn compact_lut4(self) -> bool {
        matches!(self, Self::CompactLut4)
    }

    pub(crate) const fn kernel(self) -> Option<WordKernel> {
        match self {
            Self::Words(kernel)
            | Self::WordsImage(kernel)
            | Self::WordsImagePaced(kernel)
            | Self::WordsPsramWindow(kernel)
            | Self::WordsSramWindow(kernel)
            | Self::WordsSramRepeated(kernel) => Some(kernel),
            _ => None,
        }
    }

    pub(crate) const fn sram_staged(self) -> bool {
        matches!(
            self,
            Self::SramWindow
                | Self::SramRepeated
                | Self::CompactSramWindow
                | Self::WordsSramWindow(_)
                | Self::WordsSramRepeated(_)
        )
    }

    pub(crate) fn first(self, index: usize, rows: usize) -> usize {
        index * rows % self.range().len()
    }
}

/// Keep the row width in the type when slicing blocks for the two cores.
#[derive(Clone, Copy)]
pub(crate) enum SourceRows<'a> {
    Gray(&'a [[u8; ROW_BYTES]]),
    #[cfg(any(test, feature = "explicit-input-controls"))]
    Compact(&'a [[u8; DRIVE_ROW_BYTES]]),
    #[cfg(any(test, feature = "explicit-input-controls"))]
    CompactWords(&'a [[u8; DRIVE_ROW_BYTES]], &'a CompactTables),
    #[cfg(any(test, feature = "explicit-input-controls"))]
    Words(&'a [[u8; ROW_BYTES]], WordKernel, &'a WordTables),
}

impl SourceRows<'_> {
    pub(crate) fn len(self) -> usize {
        match self {
            Self::Gray(rows) => rows.len(),
            #[cfg(any(test, feature = "explicit-input-controls"))]
            Self::Compact(rows) => rows.len(),
            #[cfg(any(test, feature = "explicit-input-controls"))]
            Self::CompactWords(rows, _) => rows.len(),
            #[cfg(any(test, feature = "explicit-input-controls"))]
            Self::Words(rows, ..) => rows.len(),
        }
    }

    pub(crate) fn slice(self, range: core::ops::Range<usize>) -> Self {
        match self {
            Self::Gray(rows) => Self::Gray(&rows[range]),
            #[cfg(any(test, feature = "explicit-input-controls"))]
            Self::Compact(rows) => Self::Compact(&rows[range]),
            #[cfg(any(test, feature = "explicit-input-controls"))]
            Self::CompactWords(rows, tables) => Self::CompactWords(&rows[range], tables),
            #[cfg(any(test, feature = "explicit-input-controls"))]
            Self::Words(rows, kernel, tables) => Self::Words(&rows[range], kernel, tables),
        }
    }

    #[inline(always)]
    pub(crate) fn encode_half(self, phase: &FusedPhase, output: &mut [u8]) -> Option<()> {
        use core::hint::black_box;
        if self.len() > output.len() / ROW_STREAM_BYTES {
            return None;
        }
        let destinations = output.as_chunks_mut::<ROW_STREAM_BYTES>().0;
        match self {
            Self::Gray(rows) => {
                for (row, dest) in rows.iter().zip(destinations) {
                    phase.fill_active(black_box(row), dest);
                    black_box(&*dest);
                }
            }
            #[cfg(any(test, feature = "explicit-input-controls"))]
            Self::Words(rows, kernel, tables) => {
                for (row, dest) in rows.iter().zip(destinations) {
                    kernel.fill(phase, tables, black_box(row), dest)?;
                    black_box(&*dest);
                }
            }
            #[cfg(any(test, feature = "explicit-input-controls"))]
            Self::Compact(rows) => {
                for (row, dest) in rows.iter().zip(destinations) {
                    encode_drive_active(black_box(row), dest);
                    black_box(&*dest);
                }
            }
            #[cfg(any(test, feature = "explicit-input-controls"))]
            Self::CompactWords(rows, tables) => {
                for (row, dest) in rows.iter().zip(destinations) {
                    word::fill_compact(tables, black_box(row), dest)?;
                    black_box(&*dest);
                }
            }
        }
        Some(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StreamKind {
    Prefilled,
    SingleCpu,
    DualCpu,
    SingleOverlap,
    DualOverlap,
    PsramCopy,
    SramWrite,
}

impl StreamKind {
    pub(crate) const ALL: [Self; 7] = [
        Self::Prefilled,
        Self::SingleCpu,
        Self::SingleOverlap,
        Self::PsramCopy,
        Self::SramWrite,
        Self::DualCpu,
        Self::DualOverlap,
    ];

    pub(crate) const fn dual(self) -> bool {
        matches!(self, Self::DualCpu | Self::DualOverlap)
    }

    pub(crate) const fn dma(self) -> bool {
        !matches!(self, Self::SingleCpu | Self::DualCpu)
    }
}

/// One finite-block streaming trial. Times exclude the separate validation
/// pass; EOF observed after a refill is not a physical underrun counter.
#[cfg(feature = "explicit-input-controls")]
#[derive(Clone, Copy, Debug, Default)]
pub struct ImagePhaseTrial {
    pub phase: usize,
    pub rows_total: usize,
    pub rows_per_block: usize,
    pub blocks: usize,
    pub elapsed_us: u64,
    pub initial_fill_us: u64,
    pub refill_count: usize,
    pub refill_us: u64,
    pub max_refill_us: u64,
    pub start_us: u64,
    pub max_start_us: u64,
    pub max_handoff_us: u64,
    pub wait_us: u64,
    pub max_wait_us: u64,
    pub dma_observed_us: u64,
    pub max_dma_observed_us: u64,
    pub already_idle_after_refill: usize,
    pub validation_us: u64,
}

#[cfg(feature = "explicit-input-controls")]
impl ImagePhaseTrial {
    pub(crate) const EMPTY: Self = Self {
        phase: 0,
        rows_total: 0,
        rows_per_block: 0,
        blocks: 0,
        elapsed_us: 0,
        initial_fill_us: 0,
        refill_count: 0,
        refill_us: 0,
        max_refill_us: 0,
        start_us: 0,
        max_start_us: 0,
        max_handoff_us: 0,
        wait_us: 0,
        max_wait_us: 0,
        dma_observed_us: 0,
        max_dma_observed_us: 0,
        already_idle_after_refill: 0,
        validation_us: 0,
    };
}

#[cfg(feature = "explicit-input-controls")]
#[derive(Clone, Copy, Debug, Default)]
pub struct ImageStreamReport {
    pub extra_pairs: u32,
    pub phases: [ImagePhaseTrial; crate::waveform::PHASES - 1],
}

#[cfg(feature = "explicit-input-controls")]
impl ImageStreamReport {
    pub(crate) const EMPTY: Self = Self {
        extra_pairs: 0,
        phases: [ImagePhaseTrial::EMPTY; crate::waveform::PHASES - 1],
    };
}

#[derive(Clone, Copy, Debug)]
pub struct StreamTrial {
    pub kind: StreamKind,
    pub rows_per_block: usize,
    pub rows: usize,
    pub elapsed_us: u64,
    pub initial_fill_us: u64,
    pub refill_count: usize,
    pub refill_us: u64,
    pub max_refill_us: u64,
    pub core_wait_us: u64,
    pub max_core_wait_us: u64,
    pub dma_blocks: usize,
    /// OUT_LINK_START to observed verified stop, including concurrent refill.
    pub dma_observed_us: u64,
    pub max_dma_observed_us: u64,
    pub start_us: u64,
    pub max_start_us: u64,
    pub wait_us: u64,
    pub max_wait_us: u64,
    pub already_idle_after_refill: usize,
    pub max_handoff_us: u64,
    pub validation_us: u64,
}

impl StreamTrial {
    pub(crate) const fn new(kind: StreamKind, rows_per_block: usize) -> Self {
        Self {
            kind,
            rows_per_block,
            rows: STREAM_ROWS,
            elapsed_us: 0,
            initial_fill_us: 0,
            refill_count: 0,
            refill_us: 0,
            max_refill_us: 0,
            core_wait_us: 0,
            max_core_wait_us: 0,
            dma_blocks: 0,
            dma_observed_us: 0,
            max_dma_observed_us: 0,
            start_us: 0,
            max_start_us: 0,
            wait_us: 0,
            max_wait_us: 0,
            already_idle_after_refill: 0,
            max_handoff_us: 0,
            validation_us: 0,
        }
    }
}

#[derive(Debug)]
pub struct StreamReport {
    #[cfg(feature = "explicit-input-controls")]
    pub input: StreamInput,
    #[cfg(feature = "explicit-input-controls")]
    pub stage_us: u64,
    #[cfg(feature = "explicit-input-controls")]
    pub compact_prepare_us: u64,
    pub copy_prepare_us: u64,
    pub dual_requested: bool,
    pub trials: [Option<StreamTrial>; 21],
}

impl StreamReport {
    pub(crate) const EMPTY: Self = Self {
        #[cfg(feature = "explicit-input-controls")]
        input: StreamInput::Full,
        #[cfg(feature = "explicit-input-controls")]
        stage_us: 0,
        #[cfg(feature = "explicit-input-controls")]
        compact_prepare_us: 0,
        copy_prepare_us: 0,
        dual_requested: false,
        trials: [None; 21],
    };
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
/// Subsequent encoders need update only the active prefix.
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

/// Two-stage comparison with exactly the same fixed-tail policy as fused encoding.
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

/// Candidate fused encoder. The two tables already position reversed
/// two-pixel codes; no intermediate drive row or PSRAM phase is required.
/// The caller initializes the constant tail before the first active fill.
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
    Single,
    Asymmetric,
    RepeatPair,
    Chain(usize),
    Uniform32,
    Uniform720,
}

impl Plan {
    pub(crate) const ALL: [Self; 3] = [Self::Asymmetric, Self::Uniform32, Self::Uniform720];

    pub(crate) const fn rows(self) -> usize {
        match self {
            Self::Single => 1,
            Self::Asymmetric | Self::RepeatPair => 2,
            Self::Chain(rows) => rows,
            Self::Uniform32 => 32,
            Self::Uniform720 => HEIGHT,
        }
    }

    /// The asymmetric chain uses two distinct staged rows; all single-row
    /// and uniform descriptors point to slot zero. Last descriptor has no
    /// successor.
    pub(crate) fn entry(self, index: usize) -> Option<(usize, Option<usize>)> {
        if index >= self.rows() {
            return None;
        }
        let slot = if self == Self::Asymmetric { index } else { 0 };
        let next = (index + 1 < self.rows()).then_some(index + 1);
        Some((slot, next))
    }
}

/// CPU-observed elapsed time; bytes are the programmed list length,
/// not a physical output measurement.
#[derive(Clone, Copy, Debug, Default)]
pub struct FrameTrial {
    pub rows: usize,
    pub bytes: usize,
    /// Reset, stopped verification, row encoding and descriptor preparation.
    pub prepare_us: u64,
    /// CPU-observed OUT_LINK_START to verified stop.
    pub elapsed_us: u64,
}

/// CPU-only elapsed microseconds for the same eight variable phases.
/// Each trial rotates the traversal order. All modes write fixed-tail
/// timing rows into the same internal SRAM destination.
#[derive(Clone, Copy, Debug, Default)]
pub struct EncoderTrial {
    pub two_stage_us: u64,
    pub fused_direct_us: u64,
    pub fused_cached_us: u64,
    #[cfg(feature = "explicit-input-controls")]
    pub word_us: Option<u64>,
}

#[derive(Debug)]
pub struct ExplicitFrameReport {
    pub trials: [FrameTrial; 3],
    pub fused_rows: usize,
    /// First direct-fused trial, retained for earlier log readers.
    pub fused_encode_us: u64,
    pub encoder_trials: [EncoderTrial; 3],
    pub reference_validation_us: u64,
    pub clkm_conf: u32,
    pub sample_rate_conf: u32,
    pub fifo_conf: u32,
    #[cfg(feature = "explicit-input-controls")]
    pub image_stream: Option<&'static ImageStreamReport>,
    #[cfg(feature = "explicit-input-controls")]
    pub cycle: Option<cadence::CycleReport>,
    pub stream: Option<&'static StreamReport>,
}

#[cfg(test)]
mod tests {
    use super::*;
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
    fn source_windows_keep_every_block_contiguous_and_in_order() {
        for (input, start, period) in [
            (StreamInput::Full, 0, 640),
            (StreamInput::PsramWindow, 320, 32),
            (StreamInput::SramWindow, 320, 32),
            (StreamInput::SramRepeated, 112, 32),
            (StreamInput::CompactFull, 0, 640),
            (StreamInput::CompactPsramWindow, 320, 32),
            (StreamInput::CompactSramWindow, 320, 32),
            (StreamInput::CompactLut4, 0, 640),
            (StreamInput::WordsImage(WordKernel::Positioned4), 0, 720),
            (
                StreamInput::WordsImagePaced(WordKernel::Positioned4),
                0,
                720,
            ),
            (
                StreamInput::WordsPsramWindow(WordKernel::Positioned4),
                320,
                32,
            ),
            (
                StreamInput::WordsSramWindow(WordKernel::Positioned4),
                320,
                32,
            ),
            (
                StreamInput::WordsSramRepeated(WordKernel::Positioned4),
                112,
                32,
            ),
        ] {
            for rows in STREAM_SIZES {
                let actual = (0..640 / rows).flat_map(|i| {
                    let first = input.range().start + input.first(i, rows);
                    assert!(first + rows <= input.range().end);
                    first..first + rows
                });
                assert!(actual.eq((start..start + period).cycle().take(640)));
            }
        }
    }

    #[test]
    fn compact_halves_match_fused_rows_and_preserve_unused_slot_bytes() {
        assert_eq!(COMPACT_STORAGE_BYTES, 204_800);
        let mut gray = [[0; ROW_BYTES]; 32];
        for (i, row) in gray.iter_mut().enumerate() {
            for (j, byte) in row.iter_mut().enumerate() {
                *byte = (i * 43 + j * 17 + j / 5) as u8;
            }
        }
        let mut compact = [[0; DRIVE_ROW_BYTES]; 32];
        for index in 0..PHASES - 1 {
            let phase = FusedPhase::new(index).unwrap();
            let reference = GrayPhase::new(index).unwrap();
            for (input, dest) in gray.iter().zip(&mut compact) {
                reference.encode(input, dest);
            }
            for rows in STREAM_SIZES {
                for start in (0..32).step_by(rows / 2) {
                    let mut output = [0x73; HALF_BYTES];
                    for dest in output
                        .as_chunks_mut::<ROW_STREAM_BYTES>()
                        .0
                        .iter_mut()
                        .take(rows / 2)
                    {
                        initialize_tail(dest);
                    }
                    let source = SourceRows::Compact(&compact).slice(start..start + rows / 2);
                    assert_eq!(source.len(), rows / 2);
                    source.encode_half(&phase, &mut output).unwrap();
                    for (n, actual) in output.as_chunks::<ROW_STREAM_BYTES>().0.iter().enumerate() {
                        if n < rows / 2 {
                            let mut expected = [0; ROW_STREAM_BYTES];
                            initialize_tail(&mut expected);
                            phase.fill_active(&gray[start + n], &mut expected);
                            assert_eq!(actual, &expected);
                        } else {
                            assert_eq!(actual, &[0x73; ROW_STREAM_BYTES]);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn stream_sizes_partition_equal_work() {
        for rows in STREAM_SIZES {
            assert_eq!(STREAM_ROWS % rows, 0);
            assert_eq!(rows % 2, 0);
            assert!(rows / 2 * ROW_STREAM_BYTES <= HALF_BYTES);
        }
        assert_eq!(STREAM_BYTES, 96 * 1024);
        assert_eq!(COPY_STORAGE_BYTES, 983040);
        assert_eq!(StreamKind::ALL.iter().filter(|kind| kind.dual()).count(), 2);
    }

    #[test]
    fn exact_clock_and_plan() {
        assert!(clock_matches(0x0010_8102));
        assert!(!clock_matches(0x0010_4005));
        assert_eq!(ROW_STREAM_BYTES, 1536);
        assert_eq!(Plan::ALL.map(Plan::rows), [2, 32, 720]);
        assert_eq!(Plan::Single.rows(), 1);
        assert_eq!(Plan::Single.entry(0), Some((0, None)));
        assert_eq!(Plan::Single.entry(1), None);
        for plan in Plan::ALL {
            for i in 0..plan.rows() {
                let (slot, next) = plan.entry(i).unwrap();
                assert_eq!(slot, if plan == Plan::Asymmetric { i } else { 0 });
                assert_eq!(
                    next,
                    if i + 1 == plan.rows() {
                        None
                    } else {
                        Some(i + 1)
                    }
                );
            }
            assert_eq!(plan.entry(plan.rows()), None);
            assert_eq!(plan.entry(usize::MAX), None);
        }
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
                // Repeated fixed-tail two-stage fill must match the full
                // reference, including all padding and guard bytes.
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
    fn adjacent_asymmetric_rows_have_exact_edges_and_data() {
        let mut logical = [0; DRIVE_ROW_BYTES];
        let mut row = [0; ROW_STREAM_BYTES];
        let mut old = [0; crate::scanline::DMA_ROW_BYTES];
        let mut previous = 0x0100;
        for offset in [13_u8, 193] {
            for (i, byte) in logical.iter_mut().enumerate() {
                *byte = (i as u8).wrapping_mul(71).wrapping_add(offset);
            }
            encode_drive(&logical, &mut row);
            pack_gray_row(&logical, &mut old);
            let mut clocks = 0;
            let mut active = 0;
            let mut latch = 0;
            let mut gate = 0;
            let mut guard_words = 0;
            for word in row.as_chunks::<4>().0.iter().flat_map(|pair| {
                [
                    u16::from_le_bytes([pair[2], pair[3]]),
                    u16::from_le_bytes([pair[0], pair[1]]),
                ]
            }) {
                assert_eq!(word & 0xf000, 0);
                if word & 0x0800 != 0 && previous & 0x0800 == 0 {
                    assert_eq!(word & 0x0600, 0x0400);
                    assert_eq!(word & !0x0800, previous);
                    assert_eq!(word as u8, old[clocks ^ 2]);
                    clocks += 1;
                    if word & 0x0100 == 0 {
                        active += 1;
                    }
                }
                if word & 0x0200 != 0 && previous & 0x0200 == 0 {
                    latch += 1;
                }
                if word & 0x0400 != 0 && previous & 0x0400 == 0 {
                    gate += 1;
                }
                if word & 0x0400 == 0 {
                    assert_eq!(word & !0x0200, 0x0100);
                    assert_eq!(word & 0x0200 != 0, (32..64).contains(&guard_words));
                    guard_words += 1;
                }
                previous = word;
            }
            assert_eq!(
                (clocks, active, latch, gate, guard_words),
                (336, 320, 1, 1, 96)
            );
            assert_eq!(previous, 0x0100);
        }
    }
}
