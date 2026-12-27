// SPDX-License-Identifier: Apache-2.0

//! Portable support for the experimental multicore diagnostic.

pub const HALF_WORDS: usize = 2 * 1024 * 1024 / 4;
pub const CHUNK_WORDS: usize = 1024;
pub const SHARED_WORDS: usize = 64 * 1024 / 4;
pub const PRO_WORDS: usize = HALF_WORDS - SHARED_WORDS;
pub const PASSES: u32 = 8;
pub const SOAK_WINDOWS: u32 = 60;
pub const SOAK_WINDOW_MS: u64 = 5_000;
pub const RENDER_ROWS_PER_CHUNK: usize = 10;
pub const RENDER_CHUNKS: usize = inkplate5v2::HEIGHT / RENDER_ROWS_PER_CHUNK;
pub const BOUNDED_ROWS_PER_CHUNK: usize = 1;
pub const BOUNDED_CHUNKS: usize = inkplate5v2::HEIGHT / BOUNDED_ROWS_PER_CHUNK;
pub const BOUNDED_PAUSE_CYCLES: u32 = 24_000_000;
pub const PROFILE_PAIRS: u16 = 6;
pub const PACED_DURATION_MS: u64 = 60_000;
pub const PACED_WINDOW_MS: u64 = 5_000;
pub const PACED_MAX_PHASES: usize = 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Single,
    Idle,
    Stress,
    Render,
    Bounded,
    Cpu,
    Irq,
}

impl Mode {
    pub fn active(self) -> bool {
        matches!(
            self,
            Self::Stress | Self::Render | Self::Bounded | Self::Cpu | Self::Irq
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Memory,
    Soak,
    Normal,
    Invert,
    Fixture,
    Deadline,
    Producer,
    Paced,
    PacedInvert,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mapping {
    Normal,
    Evenodd,
    LowHigh,
}

pub fn command(line: &[u8]) -> Option<(Mode, Operation, Mapping)> {
    let line = core::str::from_utf8(line).ok()?;
    let mut parts = line.split_ascii_whitespace();
    if parts.next()? != "ARM" {
        return None;
    }
    let mode = match parts.next()? {
        "SINGLE" => Mode::Single,
        "IDLE" => Mode::Idle,
        "STRESS" => Mode::Stress,
        "RENDER" => Mode::Render,
        "BOUNDED" => Mode::Bounded,
        "CPU" => Mode::Cpu,
        "IRQ" => Mode::Irq,
        _ => return None,
    };
    let operation = match parts.next()? {
        "MEMORY" => Operation::Memory,
        "SOAK" => Operation::Soak,
        "NORMAL" => Operation::Normal,
        "INVERT" => Operation::Invert,
        "FIXTURE" => Operation::Fixture,
        "DEADLINE" => Operation::Deadline,
        "PRODUCER" => Operation::Producer,
        "PACED" => Operation::Paced,
        "PACED_INVERT" => Operation::PacedInvert,
        _ => return None,
    };
    if matches!(operation, Operation::Paced | Operation::PacedInvert)
        && !matches!(mode, Mode::Render | Mode::Bounded)
    {
        return None;
    }
    let mapping = match (mode, parts.next()) {
        (Mode::Single, None) => Mapping::Normal,
        (Mode::Single, Some(_)) => return None,
        (_, None | Some("EVENODD")) => Mapping::Evenodd,
        (_, Some("LOWHIGH")) => Mapping::LowHigh,
        _ => return None,
    };
    if parts.next().is_some() {
        return None;
    }
    Some((mode, operation, mapping))
}

/// FNV-1a checksum used only to detect accidental framebuffer mutation.
pub fn checksum(bytes: &[u8]) -> u64 {
    let mut state = 0xcbf2_9ce4_8422_2325u64;
    for &byte in bytes {
        state ^= u64::from(byte);
        state = state.wrapping_mul(0x0000_0100_0000_01b3);
    }
    state
}

/// Distinguish every word address in a sweep, and every sweep at an address.
pub fn word(index: usize, epoch: u32) -> u32 {
    (index as u32).wrapping_mul(0x9e37_79b9) ^ epoch.wrapping_mul(0x85eb_ca6b)
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Stats {
    pub chunks: u32,
    pub max_cycles: u32,
    pub histogram: [u32; 6],
}

impl Stats {
    pub fn record(&mut self, cycles: u32) {
        // Fixed 240 MHz CPU; <=100, 250, 500, 1000, 2000 us, then overflow.
        let bin = [24_000, 60_000, 120_000, 240_000, 480_000]
            .iter()
            .position(|&limit| cycles <= limit)
            .unwrap_or(5);
        self.chunks = self.chunks.saturating_add(1);
        self.max_cycles = self.max_cycles.max(cycles);
        self.histogram[bin] = self.histogram[bin].saturating_add(1);
    }
}

/// Read every word before replacing it. The caller owns the complete slice;
/// volatile accesses ensure that the compiler cannot elide the memory traffic.
pub fn sweep(
    words: &mut [u32],
    offset: usize,
    epoch: u32,
    stats: &mut Stats,
    mut clock: impl FnMut() -> u32,
) -> Result<(), usize> {
    for (chunk, values) in words.chunks_mut(CHUNK_WORDS).enumerate() {
        let start = clock();
        for (i, value) in values.iter_mut().enumerate() {
            let index = offset + chunk * CHUNK_WORDS + i;
            // SAFETY: value is an initialized, exclusively owned aligned word.
            if unsafe { core::ptr::read_volatile(value) } != word(index, epoch) {
                return Err(index);
            }
            // SAFETY: the same exclusive reference remains valid for writing.
            unsafe { core::ptr::write_volatile(value, word(index, epoch.wrapping_add(1))) };
        }
        stats.record(clock().wrapping_sub(start));
    }
    Ok(())
}

pub fn progress_ok(mode: Mode, before: u32, after: u32) -> bool {
    !mode.active() || before != after
}

pub fn verify(words: &[u32], offset: usize, epoch: u32) -> Result<(), usize> {
    for (i, value) in words.iter().enumerate() {
        // SAFETY: a shared reference to initialized, immutable storage.
        // Volatile loads ensure a real memory-access workload.
        if unsafe { core::ptr::read_volatile(value) } != word(offset + i, epoch) {
            return Err(offset + i);
        }
    }
    Ok(())
}
