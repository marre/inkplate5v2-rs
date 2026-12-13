// SPDX-License-Identifier: Apache-2.0
#[path = "../src/waveform/inkplate5v2.rs"]
mod data;

#[test]
fn waveform_matches_pinned_source() {
    // FNV-1a over the 72 bytes in source phase-major order.
    let mut hash = 2_166_136_261_u32;
    for phase in data::GRAYSCALE_WAVEFORM {
        for code in phase {
            assert!(code <= 2);
            hash = (hash ^ u32::from(code)).wrapping_mul(16_777_619);
        }
    }
    assert_eq!(hash, 0xb75c76cb);
}
