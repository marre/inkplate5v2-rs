// SPDX-License-Identifier: Apache-2.0
#![no_std]
#![forbid(unsafe_code)]

//! Compile-only application-side feature-unification probe. No executable,
//! logger, log calls, DMA/PSRAM access, device initialization or runtime work.

#[cfg(not(target_arch = "xtensa"))]
compile_error!("This probe checks classic ESP32 target diagnostics only");

pub fn assert_device_format_traits() {
    fn assert_format<T: defmt::Format>() {}

    assert_format::<esp_hal::psram::PsramConfig>();
    assert_format::<esp_hal::psram::PsramVaddrMode>();
    assert_format::<esp_hal::dma::DmaError>();
    assert_format::<esp_hal::i2c::master::Error>();
    assert_format::<inkplate5v2::BoardState>();
    assert_format::<inkplate5v2::BoardInitError>();
    assert_format::<inkplate5v2::RefreshFailure>();
    assert_format::<inkplate5v2::RecoveryOutcome>();
    assert_format::<inkplate5v2::FailureReport>();
}
