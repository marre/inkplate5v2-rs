// SPDX-License-Identifier: Apache-2.0

//! Portable support for the experimental multicore diagnostic.

pub const HALF_WORDS: usize = 2 * 1024 * 1024 / 4;
pub const CHUNK_WORDS: usize = 1024;
pub const PASSES: u32 = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Single,
    Idle,
    Stress,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Memory,
    Normal,
    Invert,
    Fixture,
}

pub fn command(line: &[u8]) -> Option<(Mode, Operation)> {
    let line = core::str::from_utf8(line).ok()?;
    let mut parts = line.split_ascii_whitespace();
    if parts.next()? != "ARM" {
        return None;
    }
    let mode = match parts.next()? {
        "SINGLE" => Mode::Single,
        "IDLE" => Mode::Idle,
        "STRESS" => Mode::Stress,
        _ => return None,
    };
    let operation = match parts.next()? {
        "MEMORY" => Operation::Memory,
        "NORMAL" => Operation::Normal,
        "INVERT" => Operation::Invert,
        "FIXTURE" => Operation::Fixture,
        _ => return None,
    };
    if parts.next().is_some() {
        return None;
    }
    Some((mode, operation))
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
