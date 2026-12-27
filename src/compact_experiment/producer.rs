// SPDX-License-Identifier: Apache-2.0

use crate::{
    Frame, HEIGHT, ROW_BYTES,
    compact_frame::{
        NATIVE8_ROW_BYTES, NATIVE16_ROW_BYTES, fill_native8_active, fill_native16_active,
        initialize_native8_tail, initialize_native16_tail,
    },
    explicit_frame::{
        FusedPhase, ROW_STREAM_BYTES, encode_drive, initialize_tail,
        word::{WordKernel, WordTables},
    },
    scanline::reverse_pixels,
    waveform::{DRIVE_ROW_BYTES, GrayPhase, PHASES},
};
use core::sync::atomic::{AtomicBool, Ordering};
use esp_hal::{clock::cpu_clock, xtensa_lx::timer::get_cycle_count};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum CompactEncoder {
    Explicit,
    Native8,
    Native16,
}

impl CompactEncoder {
    const fn output_bytes(self) -> u32 {
        match self {
            Self::Explicit => ROW_STREAM_BYTES as u32,
            Self::Native8 => NATIVE8_ROW_BYTES as u32,
            Self::Native16 => NATIVE16_ROW_BYTES as u32,
        }
    }

    const fn lut_bytes(self) -> u32 {
        match self {
            Self::Explicit => (2 * 256 * 4 + 2 * 256) as u32,
            Self::Native8 | Self::Native16 => (2 * 256) as u32,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum CompactProducerError {
    Busy,
    InvalidFrame,
    Encoding(CompactEncoder),
    Validation {
        encoder: CompactEncoder,
        phase: u8,
        row: u16,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct CompactBenchStat {
    pub encoder: CompactEncoder,
    pub phase: u8,
    pub rows: u32,
    pub lut_setup_cycles: u32,
    pub tail_init_cycles: u32,
    pub row_cycles_sum: u64,
    pub wall_cycles: u64,
    pub elapsed_us: u64,
    pub row_elapsed_us: u64,
    pub mean_cycles: u32,
    pub p50_cycles: u32,
    pub p95_cycles: u32,
    pub p99_cycles: u32,
    pub max_cycles: u32,
    pub input_bytes: u32,
    pub output_bytes: u32,
    pub lut_bytes: u32,
    pub cpu_hz: u32,
    pub validated: bool,
}

impl CompactBenchStat {
    pub const ALL_PHASES: u8 = u8::MAX;
}

#[repr(align(4))]
struct Aligned<const N: usize>([u8; N]);

#[derive(Clone, Copy)]
struct PhaseRecord {
    lut_setup_cycles: u32,
    wall_cycles: u32,
    row_sum: u64,
    mean: u32,
    p50: u32,
    p95: u32,
    p99: u32,
    max: u32,
}

impl PhaseRecord {
    const EMPTY: Self = Self {
        lut_setup_cycles: 0,
        wall_cycles: 0,
        row_sum: 0,
        mean: 0,
        p50: 0,
        p95: 0,
        p99: 0,
        max: 0,
    };
}

static BUSY: AtomicBool = AtomicBool::new(false);
static mut SAMPLES: [u32; HEIGHT * PHASES] = [0; HEIGHT * PHASES];

fn percentile_rank(percent: u32, rows: usize) -> usize {
    let scaled = percent as usize * rows;
    ((scaled + 99) / 100)
        .saturating_sub(1)
        .min(rows.saturating_sub(1))
}

fn sorted_phase_record(
    samples: &mut [u32; HEIGHT],
    lut_setup_cycles: u32,
    wall_cycles: u32,
    row_sum: u64,
    max: u32,
) -> PhaseRecord {
    samples.sort_unstable();
    let at = |percent| {
        samples
            .get(percentile_rank(percent, HEIGHT))
            .copied()
            .unwrap_or(max)
    };
    PhaseRecord {
        lut_setup_cycles,
        wall_cycles,
        row_sum,
        mean: (row_sum / HEIGHT as u64).min(u64::from(u32::MAX)) as u32,
        p50: at(50),
        p95: at(95),
        p99: at(99),
        max,
    }
}

fn overall_percentile(samples: &[u32; HEIGHT * PHASES], percent: u32, max: u32) -> u32 {
    let rank = percentile_rank(percent, HEIGHT * PHASES);
    let mut lo = 0u32;
    let mut hi = max;
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let mut count = 0usize;
        for chunk in samples.as_chunks::<HEIGHT>().0.iter() {
            count += chunk[..].partition_point(|&value| value <= mid);
        }
        if count > rank {
            hi = mid;
        } else {
            lo = mid.saturating_add(1);
        }
    }
    lo
}

fn cycles_to_us(cycles: u64, cpu_hz: u32) -> u64 {
    cycles.saturating_mul(1_000_000) / u64::from(cpu_hz.max(1))
}

#[inline(never)]
fn warm_source_cache(source_rows: &[[u8; ROW_BYTES]]) {
    let mut acc = 0u8;
    for row in source_rows {
        for &byte in row {
            acc ^= byte;
        }
    }
    core::hint::black_box(acc);
}

#[allow(clippy::too_many_arguments)]
fn emit_phase(
    encoder: CompactEncoder,
    phase: usize,
    rows: u32,
    record: &PhaseRecord,
    tail_init_cycles: u32,
    cpu_hz: u32,
    values: (u32, u32, u32, u32, u32),
    on_stat: &mut dyn FnMut(CompactBenchStat),
) {
    let (mean, p50, p95, p99, max) = values;
    on_stat(CompactBenchStat {
        encoder,
        phase: phase as u8,
        rows,
        lut_setup_cycles: record.lut_setup_cycles,
        tail_init_cycles,
        row_cycles_sum: record.row_sum,
        wall_cycles: u64::from(record.wall_cycles),
        elapsed_us: cycles_to_us(u64::from(record.wall_cycles), cpu_hz),
        row_elapsed_us: cycles_to_us(record.row_sum, cpu_hz),
        mean_cycles: mean,
        p50_cycles: p50,
        p95_cycles: p95,
        p99_cycles: p99,
        max_cycles: max,
        input_bytes: ROW_BYTES as u32,
        output_bytes: encoder.output_bytes(),
        lut_bytes: encoder.lut_bytes(),
        cpu_hz,
        validated: true,
    });
}

fn overall_values(
    records: &[PhaseRecord; PHASES],
    samples: &[u32; HEIGHT * PHASES],
) -> (u32, u32, u32, u32, u32) {
    let mut sum = 0u64;
    let mut max = 0u32;
    for record in records {
        sum = sum.saturating_add(record.row_sum);
        max = max.max(record.max);
    }
    let mean = (sum / (HEIGHT * PHASES) as u64).min(u64::from(u32::MAX)) as u32;
    (
        mean,
        overall_percentile(samples, 50, max),
        overall_percentile(samples, 95, max),
        overall_percentile(samples, 99, max),
        max,
    )
}

fn build_native8_reference(logical: &[u8; DRIVE_ROW_BYTES], out: &mut [u8; NATIVE8_ROW_BYTES]) {
    initialize_native8_tail(out);
    for (logical_chunk, memory) in logical
        .as_chunks::<4>()
        .0
        .iter()
        .rev()
        .zip(out[..DRIVE_ROW_BYTES].as_chunks_mut::<4>().0)
    {
        memory[0] = reverse_pixels(logical_chunk[1]);
        memory[1] = reverse_pixels(logical_chunk[0]);
        memory[2] = reverse_pixels(logical_chunk[3]);
        memory[3] = reverse_pixels(logical_chunk[2]);
    }
}

fn build_native16_reference(logical: &[u8; DRIVE_ROW_BYTES], out: &mut [u8; NATIVE16_ROW_BYTES]) {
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
}

fn validate_explicit(
    source_rows: &[[u8; ROW_BYTES]],
    row: &mut [u8; ROW_STREAM_BYTES],
) -> Result<(), CompactProducerError> {
    initialize_tail(row);
    let mut expected = Aligned([0u8; ROW_STREAM_BYTES]);
    let mut logical = [0u8; DRIVE_ROW_BYTES];
    for phase_index in 0..PHASES {
        let phase = FusedPhase::new(phase_index)
            .ok_or(CompactProducerError::Encoding(CompactEncoder::Explicit))?;
        let reference = GrayPhase::new(phase_index)
            .ok_or(CompactProducerError::Encoding(CompactEncoder::Explicit))?;
        let mut tables = WordTables::EMPTY;
        tables.prepare(&phase);
        for (row_index, source) in source_rows.iter().enumerate().take(HEIGHT) {
            reference.encode(source, &mut logical);
            encode_drive(&logical, &mut expected.0);
            WordKernel::Positioned4
                .fill(&phase, &tables, source, row)
                .ok_or(CompactProducerError::Encoding(CompactEncoder::Explicit))?;
            if *row != expected.0 {
                return Err(CompactProducerError::Validation {
                    encoder: CompactEncoder::Explicit,
                    phase: phase_index as u8,
                    row: u16::try_from(row_index).unwrap_or(u16::MAX),
                });
            }
        }
    }
    Ok(())
}

fn validate_native8(
    source_rows: &[[u8; ROW_BYTES]],
    row: &mut [u8; NATIVE8_ROW_BYTES],
) -> Result<(), CompactProducerError> {
    initialize_native8_tail(row);
    let mut expected = Aligned([0u8; NATIVE8_ROW_BYTES]);
    let mut logical = [0u8; DRIVE_ROW_BYTES];
    for phase_index in 0..PHASES {
        let phase = FusedPhase::new(phase_index)
            .ok_or(CompactProducerError::Encoding(CompactEncoder::Native8))?;
        let reference = GrayPhase::new(phase_index)
            .ok_or(CompactProducerError::Encoding(CompactEncoder::Native8))?;
        for (row_index, source) in source_rows.iter().enumerate().take(HEIGHT) {
            reference.encode(source, &mut logical);
            build_native8_reference(&logical, &mut expected.0);
            fill_native8_active(&phase, source, row)
                .ok_or(CompactProducerError::Encoding(CompactEncoder::Native8))?;
            if *row != expected.0 {
                return Err(CompactProducerError::Validation {
                    encoder: CompactEncoder::Native8,
                    phase: phase_index as u8,
                    row: u16::try_from(row_index).unwrap_or(u16::MAX),
                });
            }
        }
    }
    Ok(())
}

fn validate_native16(
    source_rows: &[[u8; ROW_BYTES]],
    row: &mut [u8; NATIVE16_ROW_BYTES],
) -> Result<(), CompactProducerError> {
    initialize_native16_tail(row);
    let mut expected = Aligned([0u8; NATIVE16_ROW_BYTES]);
    let mut logical = [0u8; DRIVE_ROW_BYTES];
    for phase_index in 0..PHASES {
        let phase = FusedPhase::new(phase_index)
            .ok_or(CompactProducerError::Encoding(CompactEncoder::Native16))?;
        let reference = GrayPhase::new(phase_index)
            .ok_or(CompactProducerError::Encoding(CompactEncoder::Native16))?;
        for (row_index, source) in source_rows.iter().enumerate().take(HEIGHT) {
            reference.encode(source, &mut logical);
            build_native16_reference(&logical, &mut expected.0);
            fill_native16_active(&phase, source, row)
                .ok_or(CompactProducerError::Encoding(CompactEncoder::Native16))?;
            if *row != expected.0 {
                return Err(CompactProducerError::Validation {
                    encoder: CompactEncoder::Native16,
                    phase: phase_index as u8,
                    row: u16::try_from(row_index).unwrap_or(u16::MAX),
                });
            }
        }
    }
    Ok(())
}

fn emit_encoder(
    encoder: CompactEncoder,
    records: &[PhaseRecord; PHASES],
    overall: (u32, u32, u32, u32, u32),
    overall_lut_setup_cycles: u32,
    tail_init_cycles: u32,
    overall_wall_cycles: u32,
    overall_row_sum: u64,
    cpu_hz: u32,
    on_stat: &mut dyn FnMut(CompactBenchStat),
) {
    for (phase, record) in records.iter().enumerate() {
        emit_phase(
            encoder,
            phase,
            HEIGHT as u32,
            record,
            0,
            cpu_hz,
            (record.mean, record.p50, record.p95, record.p99, record.max),
            on_stat,
        );
    }
    let (mean, p50, p95, p99, max) = overall;
    on_stat(CompactBenchStat {
        encoder,
        phase: CompactBenchStat::ALL_PHASES,
        rows: (HEIGHT * PHASES) as u32,
        lut_setup_cycles: overall_lut_setup_cycles,
        tail_init_cycles,
        row_cycles_sum: overall_row_sum,
        wall_cycles: u64::from(overall_wall_cycles),
        elapsed_us: cycles_to_us(u64::from(overall_wall_cycles), cpu_hz),
        row_elapsed_us: cycles_to_us(overall_row_sum, cpu_hz),
        mean_cycles: mean,
        p50_cycles: p50,
        p95_cycles: p95,
        p99_cycles: p99,
        max_cycles: max,
        input_bytes: ROW_BYTES as u32,
        output_bytes: encoder.output_bytes(),
        lut_bytes: encoder.lut_bytes(),
        cpu_hz,
        validated: true,
    });
}

fn bench_explicit(
    source_rows: &[[u8; ROW_BYTES]],
    samples: &mut [u32; HEIGHT * PHASES],
    cpu_hz: u32,
    on_stat: &mut dyn FnMut(CompactBenchStat),
) -> Result<(), CompactProducerError> {
    let mut row = Aligned([0u8; ROW_STREAM_BYTES]);
    let tail_start = get_cycle_count();
    initialize_tail(&mut row.0);
    let tail_init_cycles = get_cycle_count().wrapping_sub(tail_start);
    let all_start = get_cycle_count();
    let mut records = [PhaseRecord::EMPTY; PHASES];
    let mut lut_setup_total = 0u32;
    for (phase_index, (record, phase_samples)) in records
        .iter_mut()
        .zip(samples.as_chunks_mut::<HEIGHT>().0.iter_mut())
        .enumerate()
    {
        let wall_start = get_cycle_count();
        let setup_start = get_cycle_count();
        let phase = FusedPhase::new(phase_index)
            .ok_or(CompactProducerError::Encoding(CompactEncoder::Explicit))?;
        let mut tables = WordTables::EMPTY;
        tables.prepare(&phase);
        let lut_setup_cycles = get_cycle_count().wrapping_sub(setup_start);
        lut_setup_total = lut_setup_total.saturating_add(lut_setup_cycles);
        let mut row_sum = 0u64;
        let mut row_max = 0u32;
        for (row_index, slot) in phase_samples.iter_mut().enumerate() {
            let source = source_rows
                .get(row_index)
                .ok_or(CompactProducerError::InvalidFrame)?;
            let start = get_cycle_count();
            WordKernel::Positioned4
                .fill(&phase, &tables, source, &mut row.0)
                .ok_or(CompactProducerError::Encoding(CompactEncoder::Explicit))?;
            let _ = core::hint::black_box(&row.0);
            let delta = get_cycle_count().wrapping_sub(start);
            *slot = delta;
            row_sum = row_sum.saturating_add(u64::from(delta));
            row_max = row_max.max(delta);
        }
        let wall_cycles = get_cycle_count().wrapping_sub(wall_start);
        *record = sorted_phase_record(
            phase_samples,
            lut_setup_cycles,
            wall_cycles,
            row_sum,
            row_max,
        );
    }
    let overall_wall_cycles = get_cycle_count().wrapping_sub(all_start);
    let overall = overall_values(&records, samples);
    let overall_row_sum = records
        .iter()
        .fold(0u64, |sum, record| sum.saturating_add(record.row_sum));
    validate_explicit(source_rows, &mut row.0)?;
    emit_encoder(
        CompactEncoder::Explicit,
        &records,
        overall,
        lut_setup_total,
        tail_init_cycles,
        overall_wall_cycles,
        overall_row_sum,
        cpu_hz,
        on_stat,
    );
    Ok(())
}

fn bench_native8(
    source_rows: &[[u8; ROW_BYTES]],
    samples: &mut [u32; HEIGHT * PHASES],
    cpu_hz: u32,
    on_stat: &mut dyn FnMut(CompactBenchStat),
) -> Result<(), CompactProducerError> {
    let mut row = Aligned([0u8; NATIVE8_ROW_BYTES]);
    let tail_start = get_cycle_count();
    initialize_native8_tail(&mut row.0);
    let tail_init_cycles = get_cycle_count().wrapping_sub(tail_start);
    let all_start = get_cycle_count();
    let mut records = [PhaseRecord::EMPTY; PHASES];
    let mut lut_setup_total = 0u32;
    for (phase_index, (record, phase_samples)) in records
        .iter_mut()
        .zip(samples.as_chunks_mut::<HEIGHT>().0.iter_mut())
        .enumerate()
    {
        let wall_start = get_cycle_count();
        let setup_start = get_cycle_count();
        let phase = FusedPhase::new(phase_index)
            .ok_or(CompactProducerError::Encoding(CompactEncoder::Native8))?;
        let lut_setup_cycles = get_cycle_count().wrapping_sub(setup_start);
        lut_setup_total = lut_setup_total.saturating_add(lut_setup_cycles);
        let mut row_sum = 0u64;
        let mut row_max = 0u32;
        for (row_index, slot) in phase_samples.iter_mut().enumerate() {
            let source = source_rows
                .get(row_index)
                .ok_or(CompactProducerError::InvalidFrame)?;
            let start = get_cycle_count();
            fill_native8_active(&phase, source, &mut row.0)
                .ok_or(CompactProducerError::Encoding(CompactEncoder::Native8))?;
            let _ = core::hint::black_box(&row.0);
            let delta = get_cycle_count().wrapping_sub(start);
            *slot = delta;
            row_sum = row_sum.saturating_add(u64::from(delta));
            row_max = row_max.max(delta);
        }
        let wall_cycles = get_cycle_count().wrapping_sub(wall_start);
        *record = sorted_phase_record(
            phase_samples,
            lut_setup_cycles,
            wall_cycles,
            row_sum,
            row_max,
        );
    }
    let overall_wall_cycles = get_cycle_count().wrapping_sub(all_start);
    let overall = overall_values(&records, samples);
    let overall_row_sum = records
        .iter()
        .fold(0u64, |sum, record| sum.saturating_add(record.row_sum));
    validate_native8(source_rows, &mut row.0)?;
    emit_encoder(
        CompactEncoder::Native8,
        &records,
        overall,
        lut_setup_total,
        tail_init_cycles,
        overall_wall_cycles,
        overall_row_sum,
        cpu_hz,
        on_stat,
    );
    Ok(())
}

fn bench_native16(
    source_rows: &[[u8; ROW_BYTES]],
    samples: &mut [u32; HEIGHT * PHASES],
    cpu_hz: u32,
    on_stat: &mut dyn FnMut(CompactBenchStat),
) -> Result<(), CompactProducerError> {
    let mut row = Aligned([0u8; NATIVE16_ROW_BYTES]);
    let tail_start = get_cycle_count();
    initialize_native16_tail(&mut row.0);
    let tail_init_cycles = get_cycle_count().wrapping_sub(tail_start);
    let all_start = get_cycle_count();
    let mut records = [PhaseRecord::EMPTY; PHASES];
    let mut lut_setup_total = 0u32;
    for (phase_index, (record, phase_samples)) in records
        .iter_mut()
        .zip(samples.as_chunks_mut::<HEIGHT>().0.iter_mut())
        .enumerate()
    {
        let wall_start = get_cycle_count();
        let setup_start = get_cycle_count();
        let phase = FusedPhase::new(phase_index)
            .ok_or(CompactProducerError::Encoding(CompactEncoder::Native16))?;
        let lut_setup_cycles = get_cycle_count().wrapping_sub(setup_start);
        lut_setup_total = lut_setup_total.saturating_add(lut_setup_cycles);
        let mut row_sum = 0u64;
        let mut row_max = 0u32;
        for (row_index, slot) in phase_samples.iter_mut().enumerate() {
            let source = source_rows
                .get(row_index)
                .ok_or(CompactProducerError::InvalidFrame)?;
            let start = get_cycle_count();
            fill_native16_active(&phase, source, &mut row.0)
                .ok_or(CompactProducerError::Encoding(CompactEncoder::Native16))?;
            let _ = core::hint::black_box(&row.0);
            let delta = get_cycle_count().wrapping_sub(start);
            *slot = delta;
            row_sum = row_sum.saturating_add(u64::from(delta));
            row_max = row_max.max(delta);
        }
        let wall_cycles = get_cycle_count().wrapping_sub(wall_start);
        *record = sorted_phase_record(
            phase_samples,
            lut_setup_cycles,
            wall_cycles,
            row_sum,
            row_max,
        );
    }
    let overall_wall_cycles = get_cycle_count().wrapping_sub(all_start);
    let overall = overall_values(&records, samples);
    let overall_row_sum = records
        .iter()
        .fold(0u64, |sum, record| sum.saturating_add(record.row_sum));
    validate_native16(source_rows, &mut row.0)?;
    emit_encoder(
        CompactEncoder::Native16,
        &records,
        overall,
        lut_setup_total,
        tail_init_cycles,
        overall_wall_cycles,
        overall_row_sum,
        cpu_hz,
        on_stat,
    );
    Ok(())
}

#[allow(unsafe_code)]
fn samples_mut() -> &'static mut [u32; HEIGHT * PHASES] {
    // SAFETY: BUSY is held for the entire producer_benchmark call, so at most
    // one invocation accesses this static storage. The reference does not
    // escape the call and no interrupt handler or other core writes it.
    unsafe { &mut *core::ptr::addr_of_mut!(SAMPLES) }
}

fn run(
    frame: Frame<'_>,
    on_stat: &mut dyn FnMut(CompactBenchStat),
) -> Result<(), CompactProducerError> {
    let (source_rows, remainder) = frame.as_bytes().as_chunks::<ROW_BYTES>();
    if !remainder.is_empty() || source_rows.len() != HEIGHT {
        return Err(CompactProducerError::InvalidFrame);
    }
    let cpu_hz = cpu_clock().as_hz();
    warm_source_cache(source_rows);
    let samples = samples_mut();
    bench_explicit(source_rows, samples, cpu_hz, on_stat)?;
    bench_native8(source_rows, samples, cpu_hz, on_stat)?;
    bench_native16(source_rows, samples, cpu_hz, on_stat)?;
    Ok(())
}

pub fn producer_benchmark(
    frame: Frame<'_>,
    on_stat: &mut dyn FnMut(CompactBenchStat),
) -> Result<(), CompactProducerError> {
    if BUSY.swap(true, Ordering::AcqRel) {
        return Err(CompactProducerError::Busy);
    }
    let result = run(frame, on_stat);
    BUSY.store(false, Ordering::Release);
    result
}
