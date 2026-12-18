// SPDX-License-Identifier: Apache-2.0
//! One-shot PRO -> APP -> PRO handoff before any frames exist.
use super::{memory, required_psram};
use core::sync::atomic::{AtomicPtr, AtomicU32, Ordering};
#[cfg(not(test))]
use esp_hal::time::Instant;
#[cfg(test)]
use std::time::Instant;

static REGION: AtomicPtr<u8> = AtomicPtr::new(core::ptr::null_mut());
static STATE: AtomicU32 = AtomicU32::new(0);
const WAITING: u32 = 1;
const FAILED: u32 = 6;
const PUBLISHING: u32 = 7;

// APP stays in internal code while PRO sets up SPI/cache mapping.
#[cfg_attr(not(test), esp_hal::ram)]
pub(super) fn startup() {
    if STATE
        .compare_exchange(0, WAITING, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    for (request, mask) in [(2, 0x55), (4, 0xaa)] {
        while STATE.load(Ordering::Acquire) != request {
            core::hint::spin_loop();
        }
        // SAFETY: publish transfers the entire static region of the
        // checked length. PRO never reclaims it on timeout. This shared
        // borrow ends before the acknowledgement releases ownership.
        let bytes = unsafe {
            core::slice::from_raw_parts(REGION.load(Ordering::Relaxed), required_psram())
        };
        if memory::verify(bytes, mask).is_err() {
            STATE.store(FAILED, Ordering::Release);
            return;
        }
        STATE.store(request + 1, Ordering::Release);
    }
}

fn wait(expected: u32) -> bool {
    let start = Instant::now();
    for _ in 0..20_000_000 {
        match STATE.load(Ordering::Acquire) {
            FAILED => return false,
            value if value == expected => return true,
            _ if start.elapsed().as_millis() >= 2000 => return false,
            _ => core::hint::spin_loop(),
        }
    }
    false
}

pub(super) fn ready() -> bool {
    wait(WAITING)
}

// Called only by the single PRO startup path, once per generation.
pub(super) fn publish(bytes: &'static mut [u8], mask: u8) -> Option<&'static mut [u8]> {
    let request = match mask {
        0x55 => 2,
        0xaa => 4,
        _ => return None,
    };
    if bytes.len() != required_psram()
        || STATE
            .compare_exchange(request - 1, PUBLISHING, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
    {
        return None;
    }
    let ptr = bytes.as_mut_ptr();
    REGION.store(ptr, Ordering::Relaxed);
    STATE.store(request, Ordering::Release);
    if !wait(request + 1) {
        return None;
    }
    // SAFETY: the matching acquire observes APP's final read. APP cannot
    // use this pointer again without a fresh publication by PRO.
    Some(unsafe { core::slice::from_raw_parts_mut(ptr, required_psram()) })
}
