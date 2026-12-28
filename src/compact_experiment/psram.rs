// SPDX-License-Identifier: Apache-2.0

use super::samples;
use crate::{
    Frame, HEIGHT, ROW_BYTES,
    compact_frame::{
        attribution_checksum, attribution_checksum_aligned, attribution_copy_aligned,
        attribution_store_active,
    },
    explicit_frame::{
        FusedPhase, ROW_STREAM_BYTES, encode_drive, initialize_tail,
        word::{WordKernel, WordTables},
    },
    waveform::{DRIVE_ROW_BYTES, GrayPhase, PHASES},
};
use core::hint::black_box;
use esp_hal::{clock::cpu_clock, xtensa_lx::timer::get_cycle_count};

const TILE_ROWS: usize = 4;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum PsramControl {
    ExplicitPsramColdPhase0,
    ExplicitPsramChanging,
    ExplicitPsramWarmRepeated,
    ChecksumPsramChanging,
    CopyPsramToSramChanging,
    ExplicitSramStagedEndToEnd,
    ExplicitSramTileEncodeOnly,
    ExplicitSramRepeated,
    ChecksumSramRepeated,
    StoreOnlySram,
}

impl PsramControl {
    const MAIN: [Self; 9] = [
        Self::ExplicitPsramChanging,
        Self::ExplicitPsramWarmRepeated,
        Self::ChecksumPsramChanging,
        Self::CopyPsramToSramChanging,
        Self::ExplicitSramStagedEndToEnd,
        Self::ExplicitSramTileEncodeOnly,
        Self::ExplicitSramRepeated,
        Self::ChecksumSramRepeated,
        Self::StoreOnlySram,
    ];

    const ALL: [Self; 10] = [
        Self::ExplicitPsramColdPhase0,
        Self::ExplicitPsramChanging,
        Self::ExplicitPsramWarmRepeated,
        Self::ChecksumPsramChanging,
        Self::CopyPsramToSramChanging,
        Self::ExplicitSramStagedEndToEnd,
        Self::ExplicitSramTileEncodeOnly,
        Self::ExplicitSramRepeated,
        Self::ChecksumSramRepeated,
        Self::StoreOnlySram,
    ];

    pub(crate) const fn index(self) -> usize {
        match self {
            Self::ExplicitPsramColdPhase0 => 0,
            Self::ExplicitPsramChanging => 1,
            Self::ExplicitPsramWarmRepeated => 2,
            Self::ChecksumPsramChanging => 3,
            Self::CopyPsramToSramChanging => 4,
            Self::ExplicitSramStagedEndToEnd => 5,
            Self::ExplicitSramTileEncodeOnly => 6,
            Self::ExplicitSramRepeated => 7,
            Self::ChecksumSramRepeated => 8,
            Self::StoreOnlySram => 9,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct PsramControlStat {
    pub control: PsramControl,
    pub rotation: u8,
    pub rows: u32,
    pub row_cycles_sum: u64,
    pub row_elapsed_us: u64,
    pub wall_cycles: u64,
    pub wall_us: u64,
    pub mean_cycles: u32,
    pub p50_cycles: u32,
    pub p95_cycles: u32,
    pub p99_cycles: u32,
    pub max_cycles: u32,
    pub lut_setup_cycles: u64,
    pub staging_cycles: u64,
    pub source_bytes: u64,
    pub cold_after_draw: bool,
    pub validated: bool,
    pub cpu_hz: u32,
}

impl PsramControlStat {
    const EMPTY: Self = Self {
        control: PsramControl::ExplicitPsramColdPhase0,
        rotation: 0,
        rows: 0,
        row_cycles_sum: 0,
        row_elapsed_us: 0,
        wall_cycles: 0,
        wall_us: 0,
        mean_cycles: 0,
        p50_cycles: 0,
        p95_cycles: 0,
        p99_cycles: 0,
        max_cycles: 0,
        lut_setup_cycles: 0,
        staging_cycles: 0,
        source_bytes: 0,
        cold_after_draw: false,
        validated: false,
        cpu_hz: 0,
    };
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PsramAttributionError {
    Busy,
    InvalidFrame,
    InvalidRotation,
    UnalignedSource,
    Encoding,
    Validation {
        control: PsramControl,
        phase: u8,
        row: u16,
    },
    ValidationStore,
}

#[repr(align(4))]
struct AttributionScratch {
    tile: [[u8; ROW_BYTES]; TILE_ROWS],
    store_words: [u32; DRIVE_ROW_BYTES],
}

static mut ATTR_SCRATCH: AttributionScratch = AttributionScratch {
    tile: [[0; ROW_BYTES]; TILE_ROWS],
    store_words: [0; DRIVE_ROW_BYTES],
};

#[repr(align(4))]
struct OutputRow([u8; ROW_STREAM_BYTES]);

#[allow(unsafe_code)]
fn scratch_mut() -> &'static mut AttributionScratch {
    // SAFETY: samples::begin() is held for the entire attribution run, which
    // excludes concurrent callers; the scratch is internal SRAM, bounded to
    // four source rows plus one store-control word array, and no reference
    // escapes the run.
    unsafe { &mut *core::ptr::addr_of_mut!(ATTR_SCRATCH) }
}

fn percentile_rank(percent: u32, rows: usize) -> usize {
    let scaled = percent as usize * rows;
    ((scaled + 99) / 100)
        .saturating_sub(1)
        .min(rows.saturating_sub(1))
}

fn cycles_to_us(cycles: u64, cpu_hz: u32) -> u64 {
    cycles.saturating_mul(1_000_000) / u64::from(cpu_hz.max(1))
}

#[inline(never)]
fn warm_source_cache(rows: &[[u8; ROW_BYTES]]) {
    let mut acc = 0u8;
    for row in rows {
        for &byte in row {
            acc ^= byte;
        }
    }
    black_box(acc);
}

fn record_sample(
    samples: &mut [u32; HEIGHT * PHASES],
    index: usize,
    cycles: u32,
) -> Result<(), PsramAttributionError> {
    let slot = samples
        .get_mut(index)
        .ok_or(PsramAttributionError::InvalidFrame)?;
    *slot = cycles;
    Ok(())
}

fn finalize_stat(
    stat: &mut PsramControlStat,
    samples: &mut [u32; HEIGHT * PHASES],
    rows: usize,
    row_sum: u64,
    max: u32,
    wall_cycles: u64,
    lut_setup_cycles: u64,
    staging_cycles: u64,
    source_bytes: u64,
    cpu_hz: u32,
) -> Result<(), PsramAttributionError> {
    let slice = samples
        .get_mut(..rows)
        .ok_or(PsramAttributionError::InvalidFrame)?;
    slice.sort_unstable();
    let at = |percent: u32| {
        slice
            .get(percentile_rank(percent, rows))
            .copied()
            .unwrap_or(max)
    };
    stat.rows = u32::try_from(rows).map_err(|_| PsramAttributionError::InvalidFrame)?;
    stat.row_cycles_sum = row_sum;
    stat.row_elapsed_us = cycles_to_us(row_sum, cpu_hz);
    stat.wall_cycles = wall_cycles;
    stat.wall_us = cycles_to_us(wall_cycles, cpu_hz);
    stat.mean_cycles = (row_sum / rows as u64).min(u64::from(u32::MAX)) as u32;
    stat.p50_cycles = at(50);
    stat.p95_cycles = at(95);
    stat.p99_cycles = at(99);
    stat.max_cycles = max;
    stat.lut_setup_cycles = lut_setup_cycles;
    stat.staging_cycles = staging_cycles;
    stat.source_bytes = source_bytes;
    stat.cpu_hz = cpu_hz;
    Ok(())
}

fn prepare_phase_tables(
    phase_index: usize,
    tables: &mut WordTables,
) -> Result<FusedPhase, PsramAttributionError> {
    let phase = FusedPhase::new(phase_index).ok_or(PsramAttributionError::Encoding)?;
    tables.prepare(&phase);
    Ok(phase)
}

fn encode_timed(
    phase: &FusedPhase,
    tables: &WordTables,
    source: &[u8; ROW_BYTES],
    output: &mut OutputRow,
) -> Result<u32, PsramAttributionError> {
    let start = get_cycle_count();
    WordKernel::Positioned4
        .fill(phase, tables, source, &mut output.0)
        .ok_or(PsramAttributionError::Encoding)?;
    let _ = black_box(&output.0);
    Ok(get_cycle_count().wrapping_sub(start))
}

#[allow(clippy::too_many_arguments)]
fn run_control(
    control: PsramControl,
    rotation: u8,
    rows: &[[u8; ROW_BYTES]],
    scratch: &mut AttributionScratch,
    output: &mut OutputRow,
    samples: &mut [u32; HEIGHT * PHASES],
    cpu_hz: u32,
) -> Result<PsramControlStat, PsramAttributionError> {
    let mut stat = PsramControlStat {
        control,
        rotation,
        cold_after_draw: control == PsramControl::ExplicitPsramColdPhase0,
        cpu_hz,
        ..PsramControlStat::EMPTY
    };
    let wall_start = get_cycle_count();
    let mut row_sum = 0u64;
    let mut max = 0u32;
    let mut lut_setup_cycles = 0u64;
    let mut staging_cycles = 0u64;
    let mut acc = 0u32;
    let mut rows_done = 0usize;
    let mut source_bytes = 0u64;
    match control {
        PsramControl::ExplicitPsramColdPhase0 => {
            let mut tables = WordTables::EMPTY;
            let setup_start = get_cycle_count();
            let phase = prepare_phase_tables(0, &mut tables)?;
            lut_setup_cycles = lut_setup_cycles
                .saturating_add(u64::from(get_cycle_count().wrapping_sub(setup_start)));
            for (row_index, source) in rows.iter().enumerate().take(HEIGHT) {
                let cycles = encode_timed(&phase, &tables, source, output)?;
                record_sample(samples, row_index, cycles)?;
                row_sum = row_sum.saturating_add(u64::from(cycles));
                max = max.max(cycles);
                rows_done += 1;
                source_bytes = source_bytes.saturating_add(ROW_BYTES as u64);
            }
        }
        PsramControl::ExplicitPsramChanging => {
            let mut row_index_out = 0usize;
            for phase_index in 0..PHASES {
                let mut tables = WordTables::EMPTY;
                let setup_start = get_cycle_count();
                let phase = prepare_phase_tables(phase_index, &mut tables)?;
                lut_setup_cycles = lut_setup_cycles
                    .saturating_add(u64::from(get_cycle_count().wrapping_sub(setup_start)));
                for source in rows.iter().take(HEIGHT) {
                    let cycles = encode_timed(&phase, &tables, source, output)?;
                    record_sample(samples, row_index_out, cycles)?;
                    row_index_out += 1;
                    row_sum = row_sum.saturating_add(u64::from(cycles));
                    max = max.max(cycles);
                    rows_done += 1;
                    source_bytes = source_bytes.saturating_add(ROW_BYTES as u64);
                }
            }
        }
        PsramControl::ExplicitPsramWarmRepeated => {
            let source = rows.first().ok_or(PsramAttributionError::InvalidFrame)?;
            let mut row_index_out = 0usize;
            for phase_index in 0..PHASES {
                let mut tables = WordTables::EMPTY;
                let setup_start = get_cycle_count();
                let phase = prepare_phase_tables(phase_index, &mut tables)?;
                lut_setup_cycles = lut_setup_cycles
                    .saturating_add(u64::from(get_cycle_count().wrapping_sub(setup_start)));
                for _ in 0..HEIGHT {
                    let start = get_cycle_count();
                    let source = black_box(source);
                    WordKernel::Positioned4
                        .fill(&phase, &tables, source, &mut output.0)
                        .ok_or(PsramAttributionError::Encoding)?;
                    let _ = black_box(&output.0);
                    let cycles = get_cycle_count().wrapping_sub(start);
                    record_sample(samples, row_index_out, cycles)?;
                    row_index_out += 1;
                    row_sum = row_sum.saturating_add(u64::from(cycles));
                    max = max.max(cycles);
                    rows_done += 1;
                    source_bytes = source_bytes.saturating_add(ROW_BYTES as u64);
                }
            }
        }
        PsramControl::ChecksumPsramChanging => {
            let mut row_index_out = 0usize;
            for _phase in 0..PHASES {
                for source in rows.iter().take(HEIGHT) {
                    let start = get_cycle_count();
                    let checksum = unsafe {
                        // SAFETY: source is a 4-byte-aligned 640-byte row.
                        attribution_checksum_aligned(source.as_ptr())
                    };
                    let checksum = black_box(checksum);
                    acc = acc.wrapping_add(checksum).rotate_left(3);
                    let cycles = get_cycle_count().wrapping_sub(start);
                    record_sample(samples, row_index_out, cycles)?;
                    row_index_out += 1;
                    row_sum = row_sum.saturating_add(u64::from(cycles));
                    max = max.max(cycles);
                    rows_done += 1;
                    source_bytes = source_bytes.saturating_add(ROW_BYTES as u64);
                }
            }
            black_box(acc);
        }
        PsramControl::CopyPsramToSramChanging => {
            let mut row_index_out = 0usize;
            for _phase in 0..PHASES {
                for source in rows.iter().take(HEIGHT) {
                    let start = get_cycle_count();
                    let checksum = unsafe {
                        attribution_copy_aligned(source.as_ptr(), scratch.tile[0].as_mut_ptr())
                    };
                    let checksum = black_box(checksum);
                    acc = acc.wrapping_add(checksum).rotate_left(3);
                    let _ = black_box(&scratch.tile[0]);
                    let cycles = get_cycle_count().wrapping_sub(start);
                    record_sample(samples, row_index_out, cycles)?;
                    row_index_out += 1;
                    row_sum = row_sum.saturating_add(u64::from(cycles));
                    max = max.max(cycles);
                    rows_done += 1;
                    source_bytes = source_bytes.saturating_add(ROW_BYTES as u64);
                }
            }
            black_box(acc);
        }
        PsramControl::ExplicitSramStagedEndToEnd => {
            let mut row_index_out = 0usize;
            for phase_index in 0..PHASES {
                let mut tables = WordTables::EMPTY;
                let setup_start = get_cycle_count();
                let phase = prepare_phase_tables(phase_index, &mut tables)?;
                lut_setup_cycles = lut_setup_cycles
                    .saturating_add(u64::from(get_cycle_count().wrapping_sub(setup_start)));
                for source in rows.iter().take(HEIGHT) {
                    let start = get_cycle_count();
                    let checksum = unsafe {
                        attribution_copy_aligned(source.as_ptr(), scratch.tile[0].as_mut_ptr())
                    };
                    let checksum = black_box(checksum);
                    acc = acc.wrapping_add(checksum).rotate_left(3);
                    WordKernel::Positioned4
                        .fill(&phase, &tables, &scratch.tile[0], &mut output.0)
                        .ok_or(PsramAttributionError::Encoding)?;
                    let _ = black_box(&output.0);
                    let cycles = get_cycle_count().wrapping_sub(start);
                    record_sample(samples, row_index_out, cycles)?;
                    row_index_out += 1;
                    row_sum = row_sum.saturating_add(u64::from(cycles));
                    max = max.max(cycles);
                    rows_done += 1;
                    source_bytes = source_bytes.saturating_add(ROW_BYTES as u64);
                }
            }
            black_box(acc);
        }
        PsramControl::ExplicitSramTileEncodeOnly => {
            let mut row_index_out = 0usize;
            for phase_index in 0..PHASES {
                let mut tables = WordTables::EMPTY;
                let setup_start = get_cycle_count();
                let phase = prepare_phase_tables(phase_index, &mut tables)?;
                lut_setup_cycles = lut_setup_cycles
                    .saturating_add(u64::from(get_cycle_count().wrapping_sub(setup_start)));
                for tile_start in (0..HEIGHT).step_by(TILE_ROWS) {
                    let copy_start = get_cycle_count();
                    for slot in 0..TILE_ROWS {
                        let source = rows
                            .get(tile_start + slot)
                            .ok_or(PsramAttributionError::InvalidFrame)?;
                        let checksum = unsafe {
                            // SAFETY: source and aligned tile slots are valid,
                            // non-overlapping, 4-byte-aligned 640-byte rows.
                            attribution_copy_aligned(
                                source.as_ptr(),
                                scratch.tile[slot].as_mut_ptr(),
                            )
                        };
                        acc = acc.wrapping_add(black_box(checksum)).rotate_left(3);
                    }
                    let _ = black_box(&scratch.tile);
                    staging_cycles = staging_cycles
                        .saturating_add(u64::from(get_cycle_count().wrapping_sub(copy_start)));
                    for slot in 0..TILE_ROWS {
                        let cycles = encode_timed(&phase, &tables, &scratch.tile[slot], output)?;
                        record_sample(samples, row_index_out, cycles)?;
                        row_index_out += 1;
                        row_sum = row_sum.saturating_add(u64::from(cycles));
                        max = max.max(cycles);
                        rows_done += 1;
                        source_bytes = source_bytes.saturating_add(ROW_BYTES as u64);
                    }
                }
            }
            black_box(acc);
        }
        PsramControl::ExplicitSramRepeated => {
            let source = rows.first().ok_or(PsramAttributionError::InvalidFrame)?;
            let copy_start = get_cycle_count();
            let checksum = unsafe {
                // SAFETY: source and aligned tile row are valid, non-overlapping
                // 4-byte-aligned 640-byte regions.
                attribution_copy_aligned(source.as_ptr(), scratch.tile[0].as_mut_ptr())
            };
            acc = acc.wrapping_add(black_box(checksum)).rotate_left(3);
            let _ = black_box(&scratch.tile[0]);
            staging_cycles = staging_cycles
                .saturating_add(u64::from(get_cycle_count().wrapping_sub(copy_start)));
            let mut row_index_out = 0usize;
            for phase_index in 0..PHASES {
                let mut tables = WordTables::EMPTY;
                let setup_start = get_cycle_count();
                let phase = prepare_phase_tables(phase_index, &mut tables)?;
                lut_setup_cycles = lut_setup_cycles
                    .saturating_add(u64::from(get_cycle_count().wrapping_sub(setup_start)));
                for _ in 0..HEIGHT {
                    let start = get_cycle_count();
                    let source = black_box(&scratch.tile[0]);
                    WordKernel::Positioned4
                        .fill(&phase, &tables, source, &mut output.0)
                        .ok_or(PsramAttributionError::Encoding)?;
                    let _ = black_box(&output.0);
                    let cycles = get_cycle_count().wrapping_sub(start);
                    record_sample(samples, row_index_out, cycles)?;
                    row_index_out += 1;
                    row_sum = row_sum.saturating_add(u64::from(cycles));
                    max = max.max(cycles);
                    rows_done += 1;
                    source_bytes = source_bytes.saturating_add(ROW_BYTES as u64);
                }
            }
            black_box(acc);
        }
        PsramControl::ChecksumSramRepeated => {
            let source = rows.first().ok_or(PsramAttributionError::InvalidFrame)?;
            let copy_start = get_cycle_count();
            let checksum = unsafe {
                // SAFETY: source and aligned tile row are valid, non-overlapping
                // 4-byte-aligned 640-byte regions.
                attribution_copy_aligned(source.as_ptr(), scratch.tile[0].as_mut_ptr())
            };
            acc = acc.wrapping_add(black_box(checksum)).rotate_left(3);
            let _ = black_box(&scratch.tile[0]);
            staging_cycles = staging_cycles
                .saturating_add(u64::from(get_cycle_count().wrapping_sub(copy_start)));
            let mut row_index_out = 0usize;
            for _phase in 0..PHASES {
                for _ in 0..HEIGHT {
                    let start = get_cycle_count();
                    let tile = black_box(&scratch.tile[0]);
                    let checksum = unsafe {
                        // SAFETY: tile is a 4-byte-aligned 640-byte row.
                        attribution_checksum_aligned(tile.as_ptr())
                    };
                    acc = acc.wrapping_add(black_box(checksum)).rotate_left(3);
                    let cycles = get_cycle_count().wrapping_sub(start);
                    record_sample(samples, row_index_out, cycles)?;
                    row_index_out += 1;
                    row_sum = row_sum.saturating_add(u64::from(cycles));
                    max = max.max(cycles);
                    rows_done += 1;
                    source_bytes = source_bytes.saturating_add(ROW_BYTES as u64);
                }
            }
            black_box(acc);
        }
        PsramControl::StoreOnlySram => {
            for (index, word) in scratch.store_words.iter_mut().enumerate() {
                *word = 0x1357_0000u32 ^ (index as u32).wrapping_mul(0x9e37_79b9);
            }
            let mut row_index_out = 0usize;
            for _phase in 0..PHASES {
                for _ in 0..HEIGHT {
                    let start = get_cycle_count();
                    let words = black_box(&scratch.store_words);
                    attribution_store_active(words, &mut output.0)
                        .ok_or(PsramAttributionError::Encoding)?;
                    let _ = black_box(&output.0);
                    let cycles = get_cycle_count().wrapping_sub(start);
                    record_sample(samples, row_index_out, cycles)?;
                    row_index_out += 1;
                    row_sum = row_sum.saturating_add(u64::from(cycles));
                    max = max.max(cycles);
                    rows_done += 1;
                }
            }
        }
    }
    let wall_cycles = u64::from(get_cycle_count().wrapping_sub(wall_start));
    finalize_stat(
        &mut stat,
        samples,
        rows_done,
        row_sum,
        max,
        wall_cycles,
        lut_setup_cycles,
        staging_cycles,
        source_bytes,
        cpu_hz,
    )?;
    Ok(stat)
}

fn validate_controls(
    rows: &[[u8; ROW_BYTES]],
    scratch: &mut AttributionScratch,
    output: &mut OutputRow,
    stats: &mut [PsramControlStat; PsramControl::ALL.len()],
) -> Result<(), PsramAttributionError> {
    initialize_tail(&mut output.0);
    let mut expected = OutputRow([0; ROW_STREAM_BYTES]);
    let mut logical = [0u8; DRIVE_ROW_BYTES];
    for phase_index in 0..PHASES {
        let mut tables = WordTables::EMPTY;
        let phase = prepare_phase_tables(phase_index, &mut tables)?;
        let reference = GrayPhase::new(phase_index).ok_or(PsramAttributionError::Encoding)?;
        for (row_index, source) in rows.iter().enumerate().take(HEIGHT) {
            reference.encode(source, &mut logical);
            encode_drive(&logical, &mut expected.0);
            WordKernel::Positioned4
                .fill(&phase, &tables, source, &mut output.0)
                .ok_or(PsramAttributionError::Encoding)?;
            if output.0 != expected.0 {
                return Err(PsramAttributionError::Validation {
                    control: PsramControl::ExplicitPsramChanging,
                    phase: phase_index as u8,
                    row: u16::try_from(row_index).unwrap_or(u16::MAX),
                });
            }
            let safe_checksum = attribution_checksum(source);
            let aligned_checksum = unsafe {
                // SAFETY: source is a 4-byte-aligned 640-byte row.
                attribution_checksum_aligned(source.as_ptr())
            };
            if aligned_checksum != safe_checksum {
                return Err(PsramAttributionError::Validation {
                    control: PsramControl::ChecksumPsramChanging,
                    phase: phase_index as u8,
                    row: u16::try_from(row_index).unwrap_or(u16::MAX),
                });
            }
            let slot = row_index % TILE_ROWS;
            let copied_checksum = unsafe {
                // SAFETY: source and tile slot are valid, non-overlapping
                // 4-byte-aligned 640-byte rows.
                attribution_copy_aligned(source.as_ptr(), scratch.tile[slot].as_mut_ptr())
            };
            if copied_checksum != safe_checksum || scratch.tile[slot] != *source {
                return Err(PsramAttributionError::Validation {
                    control: PsramControl::CopyPsramToSramChanging,
                    phase: phase_index as u8,
                    row: u16::try_from(row_index).unwrap_or(u16::MAX),
                });
            }
            WordKernel::Positioned4
                .fill(&phase, &tables, &scratch.tile[slot], &mut output.0)
                .ok_or(PsramAttributionError::Encoding)?;
            if output.0 != expected.0 {
                return Err(PsramAttributionError::Validation {
                    control: PsramControl::ExplicitSramStagedEndToEnd,
                    phase: phase_index as u8,
                    row: u16::try_from(row_index).unwrap_or(u16::MAX),
                });
            }
        }
    }
    attribution_store_active(&scratch.store_words, &mut output.0)
        .ok_or(PsramAttributionError::ValidationStore)?;
    for (word, bytes) in scratch
        .store_words
        .iter()
        .zip(output.0[..DRIVE_ROW_BYTES * 4].as_chunks::<4>().0)
    {
        if word.to_le_bytes() != bytes[..] {
            return Err(PsramAttributionError::ValidationStore);
        }
    }
    for control in PsramControl::ALL {
        stats[control.index()].validated = true;
    }
    Ok(())
}

pub fn psram_attribution_benchmark(
    frame: Frame<'_>,
    rotation: u8,
    on_stat: &mut dyn FnMut(PsramControlStat),
) -> Result<(), PsramAttributionError> {
    if rotation >= 3 {
        return Err(PsramAttributionError::InvalidRotation);
    }
    if !samples::begin() {
        return Err(PsramAttributionError::Busy);
    }
    let result = psram_attribution_inner(frame, rotation, on_stat);
    samples::end();
    result
}

fn psram_attribution_inner(
    frame: Frame<'_>,
    rotation: u8,
    on_stat: &mut dyn FnMut(PsramControlStat),
) -> Result<(), PsramAttributionError> {
    let (rows, remainder) = frame.as_bytes().as_chunks::<ROW_BYTES>();
    if !remainder.is_empty() || rows.len() != HEIGHT {
        return Err(PsramAttributionError::InvalidFrame);
    }
    if (rows.as_ptr() as usize) & 3 != 0 {
        return Err(PsramAttributionError::UnalignedSource);
    }
    let cpu_hz = cpu_clock().as_hz();
    let scratch = scratch_mut();
    let mut output = OutputRow([0; ROW_STREAM_BYTES]);
    initialize_tail(&mut output.0);
    let samples = samples::samples_mut();
    let mut stats = [PsramControlStat::EMPTY; PsramControl::ALL.len()];
    stats[PsramControl::ExplicitPsramColdPhase0.index()] = run_control(
        PsramControl::ExplicitPsramColdPhase0,
        rotation,
        rows,
        scratch,
        &mut output,
        samples,
        cpu_hz,
    )?;
    warm_source_cache(rows);
    let main = PsramControl::MAIN;
    let start = main.len() * usize::from(rotation) / 3;
    let mut order = [PsramControl::ExplicitPsramColdPhase0; 9];
    for (step, control) in (0..main.len()).map(|step| (step, main[(start + step) % main.len()])) {
        let stat = run_control(
            control,
            rotation,
            rows,
            scratch,
            &mut output,
            samples,
            cpu_hz,
        )?;
        stats[control.index()] = stat;
        order[step] = control;
    }
    validate_controls(rows, scratch, &mut output, &mut stats)?;
    on_stat(stats[PsramControl::ExplicitPsramColdPhase0.index()]);
    for control in order {
        on_stat(stats[control.index()]);
    }
    Ok(())
}
