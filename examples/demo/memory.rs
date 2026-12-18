// SPDX-License-Identifier: Apache-2.0

// Each four-byte group identifies its position. Invert every bit on
// the second pass so a stale group cannot satisfy both generations.
fn expected(offset: usize, mask: u8) -> u8 {
    let group = (offset / 4) as u32;
    group.to_le_bytes()[offset % 4] ^ mask
}

pub fn verify(bytes: &[u8], mask: u8) -> Result<(), (usize, u8, u8)> {
    for (offset, &actual) in bytes.iter().enumerate() {
        let wanted = expected(offset, mask);
        if actual != wanted {
            return Err((offset, wanted, actual));
        }
    }
    Ok(())
}

pub fn fill(bytes: &mut [u8], mask: u8) {
    for (offset, byte) in bytes.iter_mut().enumerate() {
        *byte = expected(offset, mask);
    }
}
