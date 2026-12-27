// SPDX-License-Identifier: Apache-2.0

use crate::{HEIGHT, waveform::PHASES};
use core::sync::atomic::{AtomicBool, Ordering};

static BUSY: AtomicBool = AtomicBool::new(false);
static mut SAMPLES: [u32; HEIGHT * PHASES] = [0; HEIGHT * PHASES];

pub(crate) fn begin() -> bool {
    !BUSY.swap(true, Ordering::AcqRel)
}

pub(crate) fn end() {
    BUSY.store(false, Ordering::Release);
}

#[allow(unsafe_code)]
pub(crate) fn samples_mut() -> &'static mut [u32; HEIGHT * PHASES] {
    // SAFETY: callers hold BUSY for the entire benchmark call, so at most one
    // invocation accesses this static storage. The reference does not escape
    // the call and no interrupt handler or other core writes it.
    unsafe { &mut *core::ptr::addr_of_mut!(SAMPLES) }
}
