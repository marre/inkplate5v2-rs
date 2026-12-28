// SPDX-License-Identifier: Apache-2.0
//! Example-only startup profile selection and full-mapped PSRAM integrity
//! checks. Production applications pass a `PsramProfile` directly before
//! `Psram::new`; this example helper allows an exact source tree to build the
//! explicit 40 MHz rollback ELF with `INKPLATE_PSRAM_40MHZ=1` without adding
//! a Cargo feature. Selection happens once before PSRAM/board initialization.

use inkplate5v2::PsramProfile;

pub fn profile() -> PsramProfile {
    match option_env!("INKPLATE_PSRAM_40MHZ") {
        Some("1") => PsramProfile::Normal40MHz,
        _ => PsramProfile::default(),
    }
}

pub fn hal_request(profile: PsramProfile) -> &'static str {
    match profile {
        PsramProfile::Normal80MHz => "F80mS80m",
        PsramProfile::Normal40MHz => "F80mS40m",
    }
}

/// Full mapped-capacity integrity and address-sensitive stress over the whole
/// caller-owned 4 MiB PSRAM window. The caller supplies the checked mapping.
pub fn probe_full(bytes: &mut [u8]) -> bool {
    for mask in [0x55u8, 0xaa] {
        bytes.fill(mask);
        core::hint::black_box(&*bytes);
        if !bytes.iter().all(|&byte| byte == mask) {
            return false;
        }
    }
    for round in 0..4u32 {
        for (index, chunk) in bytes.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let word = (u32::try_from(index).unwrap_or(u32::MAX)).wrapping_mul(0x9e37_79b1)
                ^ round.wrapping_mul(0xa5a5_5a5a);
            *chunk = word.to_le_bytes();
        }
        core::hint::black_box(&*bytes);
        for (index, chunk) in bytes.as_chunks::<4>().0.iter().enumerate() {
            let word = (u32::try_from(index).unwrap_or(u32::MAX)).wrapping_mul(0x9e37_79b1)
                ^ round.wrapping_mul(0xa5a5_5a5a);
            if chunk[..] != word.to_le_bytes() {
                return false;
            }
        }
    }
    true
}
