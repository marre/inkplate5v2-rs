// SPDX-License-Identifier: Apache-2.0

//! Typed startup PSRAM profiles and fail-closed clock/mapping verification.
//!
//! The application keeps ownership of `Psram::new`. The BSP supplies only the
//! HAL configuration and verifies the readback before a faster cadence can be
//! enabled. No shared clock register is written by the BSP.

use crate::explicit_frame::cadence::{
    ImageSchedule, NORMAL40_IMAGE_SCHEDULE, NORMAL80_IMAGE_SCHEDULE,
};

/// Supported Normal single-core PSRAM startup profiles.
///
/// 80 MHz is the supported default operating profile; 40 MHz is the explicit
/// conservative/compatibility profile. Selection happens once before panel
/// initialization and never changes under bias or at runtime.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum PsramProfile {
    /// HAL `PsramCacheF80mS80m`: F80m flash family / 80 MHz PSRAM.
    #[default]
    Normal80MHz,
    /// HAL `PsramCacheF80mS40m`: F80m flash family / 40 MHz PSRAM.
    Normal40MHz,
}

/// Proof that the HAL-applied PSRAM clock/mapping registers matched a profile.
///
/// The field is private; callers obtain this token only from
/// [`PsramProfile::verify`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct VerifiedPsramProfile {
    profile: PsramProfile,
}

impl VerifiedPsramProfile {
    pub const fn profile(self) -> PsramProfile {
        self.profile
    }
}

/// Fail-closed startup profile verification error.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum PsramProfileError {
    /// DPORT PSRAM mapping is not single-core Normal.
    MappingNotNormal,
    /// SPI0 date/clock fields do not match the requested cache-speed family.
    ClockMismatch,
    /// SPI0 SRAM dummy-cycle setting does not match the requested PSRAM speed.
    DummyMismatch,
    /// SPI0 SRAM read command format does not match the full-speed profile.
    CommandMismatch,
}

impl PsramProfile {
    pub(crate) const fn image_schedule(self) -> ImageSchedule {
        match self {
            Self::Normal80MHz => NORMAL80_IMAGE_SCHEDULE,
            Self::Normal40MHz => NORMAL40_IMAGE_SCHEDULE,
        }
    }

    /// HAL-owned PSRAM startup configuration. The application passes this to
    /// `Psram::new`; the BSP never initializes or reconfigures shared clocks.
    #[cfg(all(feature = "esp32", target_arch = "xtensa"))]
    pub const fn config(self) -> esp_hal::psram::PsramConfig {
        use esp_hal::psram::{PsramCacheSpeed, PsramConfig, PsramSize, PsramVaddrMode};
        PsramConfig {
            size: PsramSize::AutoDetect,
            cache_speed: match self {
                Self::Normal80MHz => PsramCacheSpeed::PsramCacheF80mS80m,
                Self::Normal40MHz => PsramCacheSpeed::PsramCacheF80mS40m,
            },
            psram_vaddr_mode: PsramVaddrMode::Normal,
        }
    }

    /// Verify the actual HAL-applied PSRAM mapping and cache-speed readback.
    /// Call after `Psram::new` and before constructing the board; never
    /// writes a clock, mapping or sizing register.
    #[cfg(all(feature = "esp32", target_arch = "xtensa"))]
    pub fn verify(self) -> Result<VerifiedPsramProfile, PsramProfileError> {
        use esp_hal::peripherals::{DPORT, SPI0};
        let pro = DPORT::regs().pro_cache_ctrl().read();
        let app = DPORT::regs().app_cache_ctrl().read();
        if pro.pro_dram_hl().bit_is_set()
            || pro.pro_dram_split().bit_is_set()
            || app.app_dram_hl().bit_is_set()
            || app.app_dram_split().bit_is_set()
        {
            return Err(PsramProfileError::MappingNotNormal);
        }
        let spi = SPI0::regs();
        let sram = spi.cache_sctrl().read();
        let read_cmd = spi.sram_drd_cmd().read();
        let readback = CacheReadback {
            normal_mapping: true,
            date: spi.date().read().bits(),
            clock: spi.clock().read().bits(),
            dummy_cycles: sram.sram_dummy_cyclelen().bits(),
            read_cmd_bitlen: read_cmd.cache_sram_usr_rd_cmd_bitlen().bits(),
            read_cmd_value: read_cmd.cache_sram_usr_rd_cmd_value().bits(),
        };
        verify_readback(self, readback)?;
        Ok(VerifiedPsramProfile { profile: self })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct CacheReadback {
    normal_mapping: bool,
    date: u32,
    clock: u32,
    dummy_cycles: u8,
    read_cmd_bitlen: u8,
    read_cmd_value: u16,
}

// Pinned esp-hal 1.3.0 psram/esp32.rs writes these values through its
// HAL-owned startup path: F80mS80m clears DATE bits31/30 and uses two extra
// dummy cycles with the 7-bit 0xEB read command; F80mS40m sets DATE bit31,
// clears bit30 and programs CLOCK for the 40 MHz PSRAM tuple. SPI0 and DPORT
// are read-only here; no register is modified.
const DATE_SPEED_MASK: u32 = 0x8000_0000;
const DATE_SPLIT_BIT: u32 = 0x4000_0000;
const CLOCK_NORMAL80: u32 = 0x8000_0000;
const CLOCK_NORMAL40: u32 = 0x0000_1001;
const DUMMY_40MHZ: u8 = 6;
const DUMMY_80MHZ: u8 = 7;
const READ_CMD_80MHZ_BITLEN: u8 = 7;
const READ_CMD_80MHZ_VALUE: u16 = 0x00EB;

fn verify_readback(
    profile: PsramProfile,
    readback: CacheReadback,
) -> Result<(), PsramProfileError> {
    if !readback.normal_mapping {
        return Err(PsramProfileError::MappingNotNormal);
    }
    match profile {
        PsramProfile::Normal80MHz => {
            if readback.date & (DATE_SPEED_MASK | DATE_SPLIT_BIT) != 0
                || readback.clock != CLOCK_NORMAL80
            {
                return Err(PsramProfileError::ClockMismatch);
            }
            if readback.dummy_cycles != DUMMY_80MHZ {
                return Err(PsramProfileError::DummyMismatch);
            }
            if readback.read_cmd_bitlen != READ_CMD_80MHZ_BITLEN
                || readback.read_cmd_value != READ_CMD_80MHZ_VALUE
            {
                return Err(PsramProfileError::CommandMismatch);
            }
            Ok(())
        }
        PsramProfile::Normal40MHz => {
            if readback.date & (DATE_SPEED_MASK | DATE_SPLIT_BIT) != DATE_SPEED_MASK
                || readback.clock != CLOCK_NORMAL40
            {
                return Err(PsramProfileError::ClockMismatch);
            }
            if readback.dummy_cycles != DUMMY_40MHZ {
                return Err(PsramProfileError::DummyMismatch);
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const READBACK_80: CacheReadback = CacheReadback {
        normal_mapping: true,
        date: 0x0160_4270,
        clock: 0x8000_0000,
        dummy_cycles: 7,
        read_cmd_bitlen: 7,
        read_cmd_value: 0x00EB,
    };
    const READBACK_40: CacheReadback = CacheReadback {
        normal_mapping: true,
        date: 0x8160_4270,
        clock: 0x0000_1001,
        dummy_cycles: 6,
        read_cmd_bitlen: 15,
        read_cmd_value: 0xEB00,
    };

    #[test]
    fn default_profile_is_normal_80mhz_and_schedules_are_separate() {
        assert_eq!(PsramProfile::default(), PsramProfile::Normal80MHz);
        assert_eq!(
            PsramProfile::Normal80MHz.image_schedule(),
            NORMAL80_IMAGE_SCHEDULE
        );
        assert_eq!(
            PsramProfile::Normal40MHz.image_schedule(),
            NORMAL40_IMAGE_SCHEDULE
        );
        assert_ne!(
            PsramProfile::Normal80MHz.image_schedule(),
            PsramProfile::Normal40MHz.image_schedule()
        );
    }

    #[test]
    fn exact_40_and_80_readbacks_verify_and_cross_profiles_fail() {
        assert_eq!(
            verify_readback(PsramProfile::Normal80MHz, READBACK_80),
            Ok(())
        );
        assert_eq!(
            verify_readback(PsramProfile::Normal40MHz, READBACK_40),
            Ok(())
        );
        assert_eq!(
            verify_readback(PsramProfile::Normal80MHz, READBACK_40),
            Err(PsramProfileError::ClockMismatch)
        );
        assert_eq!(
            verify_readback(PsramProfile::Normal40MHz, READBACK_80),
            Err(PsramProfileError::ClockMismatch)
        );
    }

    #[test]
    fn mapping_clock_dummy_and_command_mismatches_fail_closed() {
        let mut non_normal = READBACK_80;
        non_normal.normal_mapping = false;
        assert_eq!(
            verify_readback(PsramProfile::Normal80MHz, non_normal),
            Err(PsramProfileError::MappingNotNormal)
        );
        assert_eq!(
            verify_readback(PsramProfile::Normal40MHz, non_normal),
            Err(PsramProfileError::MappingNotNormal)
        );
        let mut speed_split = READBACK_80;
        speed_split.date |= DATE_SPLIT_BIT;
        assert_eq!(
            verify_readback(PsramProfile::Normal80MHz, speed_split),
            Err(PsramProfileError::ClockMismatch)
        );
        let mut dummy = READBACK_80;
        dummy.dummy_cycles = 6;
        assert_eq!(
            verify_readback(PsramProfile::Normal80MHz, dummy),
            Err(PsramProfileError::DummyMismatch)
        );
        let mut command = READBACK_80;
        command.read_cmd_bitlen = 15;
        command.read_cmd_value = 0xEB00;
        assert_eq!(
            verify_readback(PsramProfile::Normal80MHz, command),
            Err(PsramProfileError::CommandMismatch)
        );
        let mut f40 = READBACK_80;
        f40.date = 0x0160_4270;
        f40.clock = 0x8000_0000;
        f40.dummy_cycles = 6;
        f40.read_cmd_bitlen = 15;
        f40.read_cmd_value = 0xEB00;
        assert_eq!(
            verify_readback(PsramProfile::Normal80MHz, f40),
            Err(PsramProfileError::DummyMismatch)
        );
        assert_eq!(
            verify_readback(PsramProfile::Normal40MHz, f40),
            Err(PsramProfileError::ClockMismatch)
        );
    }
}
