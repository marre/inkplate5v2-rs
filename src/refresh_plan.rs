// SPDX-License-Identifier: Apache-2.0

//! Fixed full-refresh sequence for the ED052TC4.
//!
//! The eight cleaning runs and final park byte are verified against the
//! official MIT MicroPython board driver. Use the zero-filled trailing
//! clocks of the hardware-tested EPDPi baseline, not MicroPython's uniform
//! fill of the entire DMA buffer. This is a pure plan, not a power operation.

use crate::waveform::PHASES;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum FrameStep {
    Uniform(u8),
    Image(usize),
}

const CLEAN_RUNS: [(u8, usize); 8] = [
    (0xaa, 1),
    (0x55, 11),
    (0x00, 1),
    (0xaa, 11),
    (0x00, 1),
    (0x55, 11),
    (0x00, 1),
    (0xaa, 11),
];

pub(crate) const CLEAN_FRAMES: usize = 48;
pub(crate) const FULL_FRAMES: usize = CLEAN_FRAMES + PHASES + 1;

/// Returns the ordered frame at an index, without allocation or hardware access.
pub(crate) fn full_step(mut index: usize) -> Option<FrameStep> {
    if index < CLEAN_FRAMES {
        for (byte, count) in CLEAN_RUNS {
            if index < count {
                return Some(FrameStep::Uniform(byte));
            }
            index -= count;
        }
        return None;
    }
    let phase = index - CLEAN_FRAMES;
    if phase < PHASES {
        Some(FrameStep::Image(phase))
    } else if phase == PHASES {
        Some(FrameStep::Uniform(0xff))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_refresh_matches_documented_passes() {
        assert_eq!(FULL_FRAMES, 58);
        let mut counts = [0; 4];
        for i in 0..48 {
            let expected = match i {
                0 | 13..=23 | 37..=47 => 0xaa,
                1..=11 | 25..=35 => 0x55,
                12 | 24 | 36 => 0x00,
                _ => unreachable!(),
            };
            assert_eq!(full_step(i), Some(FrameStep::Uniform(expected)));
            counts[(expected & 3) as usize] += 1;
        }
        assert_eq!(counts, [3, 22, 23, 0]);
        for phase in 0..9 {
            assert_eq!(full_step(48 + phase), Some(FrameStep::Image(phase)));
        }
        assert_eq!(full_step(57), Some(FrameStep::Uniform(0xff)));
        assert_eq!(full_step(58), None);
        assert_eq!(full_step(usize::MAX), None);
    }
}
