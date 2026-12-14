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

#[cfg(test)]
mod tests {
    use super::*;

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
