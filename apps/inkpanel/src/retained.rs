// SPDX-License-Identifier: Apache-2.0
use crate::{Record, empty_record};
use sha2::{Digest, Sha256};

const END: usize = 40 + core::mem::size_of::<Record>();
pub type Slot = [u8; END + 32];

pub fn encode(config: &[u8; 32], image: &Record, failures: u8, armed: bool) -> Slot {
    let mut slot = [0; END + 32];
    slot[..4].copy_from_slice(b"IPR1");
    slot[4] = failures.min(4);
    slot[5] = u8::from(armed);
    slot[8..40].copy_from_slice(config);
    if !armed {
        slot[40..END].copy_from_slice(image);
    }
    let checksum = Sha256::digest(&slot[..END]);
    slot[END..].copy_from_slice(&checksum);
    slot
}

#[derive(Debug, PartialEq, Eq)]
pub struct Interrupted;

/// A valid armed marker takes precedence over config changes and wake cause.
pub fn decode(slot: &Slot, config: &[u8; 32], timer: bool) -> Result<(Record, u8), Interrupted> {
    if &slot[..4] != b"IPR1" || Sha256::digest(&slot[..END])[..] != slot[END..] {
        return Ok((empty_record(), 0));
    }
    if slot[5] != 0 {
        return Err(Interrupted);
    }
    if !timer || slot[8..40] != *config || slot[4] > 4 {
        return Ok((empty_record(), 0));
    }
    let mut record = empty_record();
    record.copy_from_slice(&slot[40..END]);
    Ok((record, slot[4]))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retention_requires_matching_timer_wake() {
        let mut r = empty_record();
        r[0] = 1;
        let slot = encode(&[2; 32], &r, 255, false);
        assert_eq!(decode(&slot, &[2; 32], true), Ok((r, 4)));
        assert_eq!(decode(&slot, &[2; 32], false), Ok((empty_record(), 0)));
        assert_eq!(decode(&slot, &[3; 32], true), Ok((empty_record(), 0)));
        for i in 0..slot.len() {
            let mut torn = slot;
            torn[i] ^= 1;
            assert_eq!(decode(&torn, &[2; 32], true), Ok((empty_record(), 0)));
        }
        let armed = encode(&[2; 32], &r, 0, true);
        assert_eq!(decode(&armed, &[3; 32], false), Err(Interrupted));
        assert_eq!(decode(&armed, &[2; 32], true), Err(Interrupted));
    }
}
