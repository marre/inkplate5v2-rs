// SPDX-License-Identifier: Apache-2.0

//! Local I2S1 register access. Never writes the shared clock tree.
//! No transfer or GPIO routing is implemented here.

use super::DetachedScan;
use crate::scan_profile::{PROFILE, Register, clock_matches};
use esp_hal::peripherals::I2S1;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ConfigError {
    UnexpectedClock(u32),
    Busy,
    Readback {
        register: Register,
        expected: u32,
        actual: u32,
    },
}

impl DetachedScan<'_> {
    /// Apply the panel's fixed LCD configuration with every pad detached.
    /// This method is deliberately available only on the owning transport.
    /// The HAL has already reset/configured I2S and owns its clock guards.
    /// Refuse a clock mismatch rather than overriding HAL clock bookkeeping.
    pub(crate) fn configure_scan_profile(&mut self) -> Result<(), ConfigError> {
        let regs = I2S1::regs();
        let clock = regs.clkm_conf().read().bits();
        if !clock_matches(clock) {
            return Err(ConfigError::UnexpectedClock(clock));
        }
        let conf = regs.conf().read();
        if conf.tx_start().bit_is_set() || conf.rx_start().bit_is_set() {
            return Err(ConfigError::Busy);
        }

        for (register, value) in PROFILE {
            // SAFETY: this method requires exclusive access to the owner
            // of I2S1 and DMA_I2S1. No DMA transfer exists in this owner;
            // all GPIO routes are detached. These fixed words contain only
            // documented local configuration bits, not start/reset commands.
            // No other I2S instance or system clock register is accessed.
            unsafe {
                match register {
                    Register::Conf => regs.conf().write(|w| w.bits(value)),
                    Register::Conf2 => regs.conf2().write(|w| w.bits(value)),
                    Register::SampleRate => regs.sample_rate_conf().write(|w| w.bits(value)),
                    Register::Fifo => regs.fifo_conf().write(|w| w.bits(value)),
                    Register::Conf1 => regs.conf1().write(|w| w.bits(value)),
                    Register::Channel => regs.conf_chan().write(|w| w.bits(value)),
                    Register::Timing => regs.timing().write(|w| w.bits(value)),
                };
            }
            let actual = match register {
                Register::Conf => regs.conf().read().bits(),
                Register::Conf2 => regs.conf2().read().bits(),
                Register::SampleRate => regs.sample_rate_conf().read().bits(),
                Register::Fifo => regs.fifo_conf().read().bits(),
                Register::Conf1 => regs.conf1().read().bits(),
                Register::Channel => regs.conf_chan().read().bits(),
                Register::Timing => regs.timing().read().bits(),
            };
            if actual != value {
                return Err(ConfigError::Readback {
                    register,
                    expected: value,
                    actual,
                });
            }
        }
        let clock = regs.clkm_conf().read().bits();
        if !clock_matches(clock) {
            return Err(ConfigError::UnexpectedClock(clock));
        }
        Ok(())
    }
}
