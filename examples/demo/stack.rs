// SPDX-License-Identifier: Apache-2.0

//! Main-stack high-water diagnostic for the detached demo.

/// Marker byte painted into the unused portion of the main stack.
pub const MARKER: u8 = 0xA5;

#[cfg(not(target_arch = "xtensa"))]
pub fn paint_region(region: &mut [u8]) {
    region.fill(MARKER);
}

/// Return `(used, free)` bytes measured from the stack top and base.
pub fn high_water(region: &[u8]) -> (usize, usize) {
    match region.iter().position(|&b| b != MARKER) {
        Some(first_used) => (region.len() - first_used, first_used),
        None => (0, region.len()),
    }
}

#[cfg(target_arch = "xtensa")]
unsafe extern "C" {
    static _stack_end_cpu0: u8;
    static _stack_start_cpu0: u8;
}

#[cfg(target_arch = "xtensa")]
fn bounds() -> (usize, usize) {
    (
        (&raw const _stack_end_cpu0) as usize,
        (&raw const _stack_start_cpu0) as usize,
    )
}

#[cfg(target_arch = "xtensa")]
pub fn paint() {
    let (bottom, top) = bounds();
    esp_hal::xtensa_lx::interrupt::free(|| {
        let sp = esp_hal::xtensa_lx::get_stack_pointer() as usize;
        let end = sp.min(top);
        let mut address = bottom;
        // SAFETY: Xtensa stack grows downward; every byte in
        // [bottom, current sp) is unused while interrupts are masked.
        // Volatile stores keep this loop free of calls that would use stack.
        while address < end {
            unsafe { (address as *mut u8).write_volatile(MARKER) };
            address += 1;
        }
    });
}

#[cfg(target_arch = "xtensa")]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Watermark {
    pub total: usize,
    pub used: usize,
    pub free: usize,
}

#[cfg(target_arch = "xtensa")]
pub fn measure() -> Watermark {
    let (bottom, top) = bounds();
    let total = top.saturating_sub(bottom);
    // SAFETY: linker-provided stack range is readable for the boot lifetime.
    let region = unsafe { core::slice::from_raw_parts(bottom as *const u8, total) };
    let (used, free) = high_water(region);
    Watermark { total, used, free }
}
