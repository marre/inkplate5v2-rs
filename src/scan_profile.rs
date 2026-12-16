// SPDX-License-Identifier: Apache-2.0

//! Fixed classic ESP32 I2S1 LCD mode used for ED052TC4 rows.
//! See docs/i2s-transport.md for source and register provenance.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Register {
    Conf,
    Conf2,
    SampleRate,
    Fifo,
    Conf1,
    Channel,
    Timing,
}

// Only I2S-local configuration; no system clock, reset or DMA start bits.
// In particular CONF1 is written from zero, not PAC reset defaults.
pub(crate) const PROFILE: [(Register, u32); 7] = [
    (Register::Conf, 0),
    (Register::Conf2, 0x22),
    (Register::SampleRate, 0x0020_8082),
    (Register::Fifo, 0x0018_3041),
    (Register::Conf1, 0x108),
    (Register::Channel, 9),
    (Register::Timing, 0),
];

// Classic ESP32 CLKM_CONF: integer divisor 5, fractional B=0/A=1,
// PLL source (CLKA_EN=0). Ignore the clock gate here: HAL owns it.
const CLOCK_FIELDS: u32 = 0x002f_ffff;
const CLOCK_EXPECTED: u32 = 0x0000_4005;

pub(crate) const fn clock_matches(value: u32) -> bool {
    value & CLOCK_FIELDS == CLOCK_EXPECTED
}

// The uninstrumented IRAM build's logic-only sweep found guard 2
// produced 320 SPH-low clocks for all four patterns, versus 319 at 1.
// This is a build-specific candidate, not a hardware-synchronized edge.
// Revalidate strict counts and physical timing after any build change.
pub(crate) const SOURCE_RELEASE_GUARD_PERIODS: u32 = if cfg!(feature = "iram-transport") {
    2
} else {
    1
};

/// Nominal CPU cycles per 16 MHz source clock. This is a timing guard,
/// not a hardware-synchronized edge; pad counts must validate its effect.
pub(crate) const fn source_release_guard_cycles(cpu_hz: u32) -> u32 {
    cpu_hz.div_ceil(16_000_000)
}

/// Round up the nominal cycles needed for a one-microsecond guard.
#[cfg(any(test, all(feature = "uniform-auto-stop", target_arch = "xtensa")))]
#[inline(always)]
pub(crate) const fn row_guard_cycles(cpu_hz: u32) -> u32 {
    cpu_hz.div_ceil(1_000_000)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_release_guard_matches_characterized_feature() {
        #[cfg(feature = "iram-transport")]
        assert_eq!(SOURCE_RELEASE_GUARD_PERIODS, 2);
        #[cfg(not(feature = "iram-transport"))]
        assert_eq!(SOURCE_RELEASE_GUARD_PERIODS, 1);
    }

    #[test]
    fn row_guard_rounds_up_at_supported_and_fractional_mhz() {
        for (hz, cycles) in [
            (80_000_000, 80),
            (160_000_000, 160),
            (240_000_000, 240),
            (80_000_001, 81),
        ] {
            assert_eq!(row_guard_cycles(hz), cycles);
            assert!(u64::from(cycles) * 1_000_000 >= u64::from(hz));
        }
    }

    #[test]
    fn source_guard_tracks_supported_cpu_frequencies() {
        assert_eq!(source_release_guard_cycles(80_000_000), 5);
        assert_eq!(source_release_guard_cycles(160_000_000), 10);
        assert_eq!(source_release_guard_cycles(240_000_000), 15);
    }

    #[test]
    fn exact_clock_divisors_and_source_are_required() {
        assert!(clock_matches(0x0010_4005));
        assert!(clock_matches(0x0000_4005));
        for bit in 0..22 {
            if CLOCK_FIELDS & (1 << bit) != 0 {
                assert!(!clock_matches(0x0010_4005 ^ (1 << bit)));
            }
        }
    }

    #[test]
    fn profile_uses_eight_bit_parallel_and_stops_after_fifo_drain() {
        assert_eq!(PROFILE[1], (Register::Conf2, 0x22));
        assert_eq!(PROFILE[2], (Register::SampleRate, 0x0020_8082));
        assert_eq!(PROFILE[3], (Register::Fifo, 0x0018_3041));
        assert_eq!(PROFILE[4], (Register::Conf1, 0x108));
        assert_eq!(PROFILE[0], (Register::Conf, 0));
    }
}
