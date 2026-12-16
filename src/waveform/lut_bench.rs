// SPDX-License-Identifier: Apache-2.0

//! Diagnostic candidates derived from our native row and MIT waveform contracts.

use super::{DRIVE_ROW_BYTES, GRAYSCALE_WAVEFORM, PHASES};
use crate::{ROW_BYTES, scanline::DMA_ROW_BYTES};

#[derive(Clone, Copy)]
struct Tables<T> {
    high: [T; 256],
    low: [T; 256],
}

const fn phase8(phase: usize) -> Tables<u8> {
    let mut tables = Tables {
        high: [0; 256],
        low: [0; 256],
    };
    let codes = GRAYSCALE_WAVEFORM[phase];
    let mut byte = 0;
    while byte < 256 {
        let pair = (codes[(byte >> 1) & 7] << 2) | codes[byte >> 5];
        tables.low[byte] = pair;
        tables.high[byte] = pair << 4;
        byte += 1;
    }
    tables
}

const fn bank8() -> [Tables<u8>; PHASES] {
    let mut bank = [phase8(0); PHASES];
    let mut phase = 0;
    while phase < PHASES {
        bank[phase] = phase8(phase);
        phase += 1;
    }
    bank
}

const fn bank32() -> [Tables<u32>; PHASES] {
    let mut bank = [Tables {
        high: [0; 256],
        low: [0; 256],
    }; PHASES];
    let source = bank8();
    let mut phase = 0;
    while phase < PHASES {
        let mut byte = 0;
        while byte < 256 {
            bank[phase].high[byte] = source[phase].high[byte] as u32;
            bank[phase].low[byte] = source[phase].low[byte] as u32;
            byte += 1;
        }
        phase += 1;
    }
    bank
}

static FLASH8: [Tables<u8>; PHASES] = bank8();
static FLASH32: [Tables<u32>; PHASES] = bank32();

#[inline(always)]
fn quad<T: Copy + Into<u32>>(tables: &Tables<T>, a: u8, b: u8) -> u8 {
    (tables.high[usize::from(b)].into() | tables.low[usize::from(a)].into()) as u8
}

// The physical byte order comes from the independently tested scanline contract.
// The same kernel is instantiated for both widths and both instruction locations.
#[inline(always)]
fn group<T: Copy + Into<u32>>(tables: &Tables<T>, input: &[u8; 8]) -> [u8; 4] {
    [
        quad(tables, input[2], input[3]),
        quad(tables, input[0], input[1]),
        quad(tables, input[6], input[7]),
        quad(tables, input[4], input[5]),
    ]
}

#[inline(always)]
fn bytes<T: Copy + Into<u32>>(
    tables: &Tables<T>,
    source: &[u8; ROW_BYTES],
    dest: &mut [u8; DMA_ROW_BYTES],
) {
    for (input, output) in source
        .as_chunks::<8>()
        .0
        .iter()
        .rev()
        .zip(dest[..DRIVE_ROW_BYTES].as_chunks_mut::<4>().0)
    {
        *output = group(tables, input);
    }
    dest[DRIVE_ROW_BYTES..].fill(0);
}

#[inline(never)]
fn flash8(tables: &Tables<u8>, source: &[u8; ROW_BYTES], dest: &mut [u8; DMA_ROW_BYTES]) {
    bytes(tables, source, dest);
}

#[inline(never)]
fn flash32(tables: &Tables<u32>, source: &[u8; ROW_BYTES], dest: &mut [u8; DMA_ROW_BYTES]) {
    bytes(tables, source, dest);
}

#[cfg_attr(all(feature = "demo", target_arch = "xtensa"), esp_hal::ram)]
#[cfg_attr(not(all(feature = "demo", target_arch = "xtensa")), inline(never))]
fn iram8(tables: &Tables<u8>, source: &[u8; ROW_BYTES], dest: &mut [u8; DMA_ROW_BYTES]) {
    bytes(tables, source, dest);
}

#[cfg_attr(all(feature = "demo", target_arch = "xtensa"), esp_hal::ram)]
#[cfg_attr(not(all(feature = "demo", target_arch = "xtensa")), inline(never))]
fn iram32(tables: &Tables<u32>, source: &[u8; ROW_BYTES], dest: &mut [u8; DMA_ROW_BYTES]) {
    bytes(tables, source, dest);
}

#[inline(never)]
fn words32(tables: &Tables<u32>, source: &[u8; ROW_BYTES], dest: &mut [u32; DMA_ROW_BYTES / 4]) {
    for (input, output) in source
        .as_chunks::<8>()
        .0
        .iter()
        .rev()
        .zip(&mut dest[..DRIVE_ROW_BYTES / 4])
    {
        *output = u32::from_le_bytes(group(tables, input));
    }
    dest[DRIVE_ROW_BYTES / 4..].fill(0);
}

fn equivalent(
    tables8: &Tables<u8>,
    tables32: &Tables<u32>,
    row: &[u8; ROW_BYTES],
    expected: &[u8; DMA_ROW_BYTES],
) -> bool {
    let mut actual = [0xff; DMA_ROW_BYTES];
    for encode in [flash8, iram8] {
        actual.fill(0xff);
        encode(tables8, row, &mut actual);
        if &actual != expected {
            return false;
        }
    }
    for encode in [flash32, iram32] {
        actual.fill(0xff);
        encode(tables32, row, &mut actual);
        if &actual != expected {
            return false;
        }
    }
    let mut words = [u32::MAX; DMA_ROW_BYTES / 4];
    words32(tables32, row, &mut words);
    words
        .iter()
        .zip(expected.as_chunks::<4>().0)
        .all(|(word, bytes)| word.to_le_bytes() == *bytes)
}

#[cfg(all(feature = "demo", target_arch = "xtensa"))]
mod device {
    use super::*;
    use crate::{Frame, scanline::pack_gray_row, waveform::GrayPhase};
    use core::hint::black_box;
    use esp_hal::{
        dma::{BurstConfig, DmaTxBuf, DmaTxBuffer},
        time::Instant,
    };

    // Initialized read-only data in internal DRAM, not large stack arrays.
    #[esp_hal::ram]
    static DRAM8: [Tables<u8>; PHASES] = bank8();
    #[esp_hal::ram]
    static DRAM32: [Tables<u32>; PHASES] = bank32();

    #[repr(align(4))]
    struct AlignedRow([u8; DMA_ROW_BYTES]);

    #[derive(Debug)]
    pub struct LutReport {
        pub times_us: [[u64; 8]; 3],
        /// FLASH8, FLASH32, DRAM8, DRAM32, flash8, flash32, iram8, iram32.
        pub addresses: [usize; 8],
        pub table_bytes: [usize; 2],
    }

    fn measure<T>(
        frame: Frame<'_>,
        bank: &[Tables<T>; PHASES],
        encode: fn(&Tables<T>, &[u8; ROW_BYTES], &mut [u8; DMA_ROW_BYTES]),
    ) -> u64 {
        let mut output = AlignedRow([0; DMA_ROW_BYTES]);
        let start = Instant::now();
        for table in black_box(bank) {
            for row in frame.as_bytes().as_chunks::<ROW_BYTES>().0 {
                encode(table, black_box(row), &mut output.0);
                black_box(&output.0);
            }
        }
        start.elapsed().as_micros()
    }

    fn runtime(frame: Frame<'_>) -> u64 {
        let mut output = AlignedRow([0; DMA_ROW_BYTES]);
        let start = Instant::now();
        for phase in 0..PHASES {
            let table = phase8(black_box(phase));
            let table = black_box(&table);
            for row in frame.as_bytes().as_chunks::<ROW_BYTES>().0 {
                flash8(table, black_box(row), &mut output.0);
                black_box(&output.0);
            }
        }
        start.elapsed().as_micros()
    }

    fn word_output(frame: Frame<'_>) -> u64 {
        let mut output = [0u32; DMA_ROW_BYTES / 4];
        let start = Instant::now();
        for table in black_box(&DRAM32) {
            for row in frame.as_bytes().as_chunks::<ROW_BYTES>().0 {
                words32(table, black_box(row), &mut output);
                black_box(&output);
            }
        }
        start.elapsed().as_micros()
    }

    // The caller supplies a dedicated, never-connected diagnostic DMA buffer.
    // prepare() may publish descriptor ownership bits in RAM, but no link
    // address is ever programmed and no DMA engine has access to this buffer.
    fn dma_time(frame: Frame<'_>, buffer: &mut DmaTxBuf, variant: usize) -> Option<u64> {
        let mut packed = AlignedRow([0; DMA_ROW_BYTES]);
        buffer.set_length(DMA_ROW_BYTES);
        buffer.set_burst_config(BurstConfig::Enabled).ok()?;
        let start = Instant::now();
        for table in black_box(&DRAM8) {
            for row in frame.as_bytes().as_chunks::<ROW_BYTES>().0 {
                let row = black_box(row);
                if variant <= 1 {
                    flash8(table, row, &mut packed.0);
                    buffer.fill(black_box(&packed.0));
                    if variant == 0 {
                        buffer.set_burst_config(BurstConfig::Enabled).ok()?;
                    }
                } else {
                    flash8(table, row, buffer.as_mut_slice().try_into().ok()?);
                }
                if variant != 3 {
                    black_box(buffer.prepare());
                }
                black_box(buffer.as_slice());
            }
        }
        Some(start.elapsed().as_micros())
    }

    /// Compare real buffer and descriptor CPU costs without starting I2S.
    pub fn run_dma(frame: Frame<'_>, buffer: &mut DmaTxBuf) -> Option<[[u64; 4]; 3]> {
        if buffer.capacity() != DMA_ROW_BYTES {
            return None;
        }
        let mut logical = [0; DRIVE_ROW_BYTES];
        let mut expected = [0; DMA_ROW_BYTES];
        buffer.set_length(DMA_ROW_BYTES);
        buffer.set_burst_config(BurstConfig::Enabled).ok()?;
        for (index, table) in DRAM8.iter().enumerate() {
            let phase = GrayPhase::new(index)?;
            for row in frame.as_bytes().as_chunks::<ROW_BYTES>().0 {
                phase.encode(row, &mut logical);
                pack_gray_row(&logical, &mut expected);
                flash8(table, row, buffer.as_mut_slice().try_into().ok()?);
                if buffer.as_slice() != expected {
                    return None;
                }
                buffer.fill(&expected);
                buffer.set_burst_config(BurstConfig::Enabled).ok()?;
                black_box(buffer.prepare());
                if buffer.as_slice() != expected || buffer.len() != DMA_ROW_BYTES {
                    return None;
                }
            }
        }
        let mut results = [[0; 4]; 3];
        for (trial, result) in results.iter_mut().enumerate() {
            for offset in 0..4 {
                let variant = (trial + offset) % 4;
                result[variant] = dma_time(frame, buffer, variant)?;
            }
        }
        Some(results)
    }

    /// No board access or DMA. Validate every row before measuring.
    pub fn run(frame: Frame<'_>) -> Option<LutReport> {
        let mut logical = [0; DRIVE_ROW_BYTES];
        let mut expected = [0; DMA_ROW_BYTES];
        for index in 0..PHASES {
            let phase = GrayPhase::new(index)?;
            let local = phase8(index);
            for row in frame.as_bytes().as_chunks::<ROW_BYTES>().0 {
                phase.encode(row, &mut logical);
                pack_gray_row(&logical, &mut expected);
                if !equivalent(&FLASH8[index], &FLASH32[index], row, &expected)
                    || !equivalent(&DRAM8[index], &DRAM32[index], row, &expected)
                    || !equivalent(&local, &DRAM32[index], row, &expected)
                {
                    return None;
                }
            }
        }
        let mut times_us = [[0; 8]; 3];
        for (trial, result) in times_us.iter_mut().enumerate() {
            for offset in 0..8 {
                let variant = (offset + trial * 3) % 8;
                result[variant] = match variant {
                    0 => runtime(frame),
                    1 => measure(frame, &FLASH8, flash8),
                    2 => measure(frame, &DRAM8, flash8),
                    3 => measure(frame, &FLASH32, flash32),
                    4 => measure(frame, &DRAM32, flash32),
                    5 => measure(frame, &DRAM8, iram8),
                    6 => measure(frame, &DRAM32, iram32),
                    _ => word_output(frame),
                };
            }
        }
        Some(LutReport {
            times_us,
            addresses: [
                FLASH8.as_ptr() as usize,
                FLASH32.as_ptr() as usize,
                DRAM8.as_ptr() as usize,
                DRAM32.as_ptr() as usize,
                flash8 as *const () as usize,
                flash32 as *const () as usize,
                iram8 as *const () as usize,
                iram32 as *const () as usize,
            ],
            table_bytes: [
                core::mem::size_of_val(&DRAM8),
                core::mem::size_of_val(&DRAM32),
            ],
        })
    }
}

#[cfg(all(feature = "demo", target_arch = "xtensa"))]
pub use device::{LutReport, run, run_dma};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{scanline::pack_gray_row, waveform::GrayPhase};

    #[test]
    fn all_lut_widths_and_store_variants_match_reference() {
        let mut row = [0; ROW_BYTES];
        let mut logical = [0; DRIVE_ROW_BYTES];
        let mut expected = [0; DMA_ROW_BYTES];
        for index in 0..PHASES {
            let phase = GrayPhase::new(index).unwrap();
            for start in (0..65536).step_by(DRIVE_ROW_BYTES) {
                for (offset, pair) in row.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                    pair.copy_from_slice(&((start + offset) as u16).to_be_bytes());
                }
                phase.encode(&row, &mut logical);
                pack_gray_row(&logical, &mut expected);
                assert!(equivalent(&FLASH8[index], &FLASH32[index], &row, &expected));
            }
        }
    }
}
