// SPDX-License-Identifier: Apache-2.0

//! Demo-only elapsed-time accounting, independent of hardware registers.

/// Completed row count and summed CPU-observed phase durations, in us.
/// Columns: precheck, reset, descriptor/link setup, FIFO/guard,
/// TX start through SPH release, drain/guard, stop/fence, latch.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct RowBreakdown {
    pub count: usize,
    pub phase_us: [u64; 8],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TransportBreakdown {
    pub staged: RowBreakdown,
    pub repeated: RowBreakdown,
    pub valid: bool,
}

impl Default for TransportBreakdown {
    fn default() -> Self {
        Self {
            staged: RowBreakdown::default(),
            repeated: RowBreakdown::default(),
            valid: true,
        }
    }
}

/// Native multi-row profile. Columns: precheck, reset, descriptor prepare,
/// startup, transmission, stop/fence, latch. I2C verification is accumulated
/// separately so DMA phases never include panel-bus transaction time.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeSequenceProfile {
    pub phase_us: [u64; 7],
    pub i2c_checks: usize,
    pub i2c_us: u64,
    pub valid: bool,
}

impl Default for NativeSequenceProfile {
    fn default() -> Self {
        Self {
            phase_us: [0; 7],
            i2c_checks: 0,
            i2c_us: 0,
            valid: true,
        }
    }
}

impl NativeSequenceProfile {
    pub(crate) fn record_row(&mut self, stamps: [u64; 8]) {
        if stamps.windows(2).any(|w| w[0] > w[1]) {
            self.valid = false;
            return;
        }
        for (sum, times) in self.phase_us.iter_mut().zip(stamps.windows(2)) {
            *sum += times[1] - times[0];
        }
    }

    pub(crate) fn record_i2c(&mut self, duration_us: u64) {
        self.i2c_checks += 1;
        self.i2c_us += duration_us;
    }

    pub(crate) fn invalidate(&mut self) {
        self.valid = false;
    }
}

impl TransportBreakdown {
    pub(crate) fn record(&mut self, repeat: bool, stamps: [u64; 9]) {
        if stamps.windows(2).any(|w| w[0] > w[1]) {
            self.valid = false;
            return;
        }
        let group = if repeat {
            &mut self.repeated
        } else {
            &mut self.staged
        };
        group.count += 1;
        for (sum, times) in group.phase_us.iter_mut().zip(stamps.windows(2)) {
            *sum += times[1] - times[0];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sums_completed_rows_by_kind_and_rejects_regressing_clock() {
        let mut p = TransportBreakdown::default();
        p.record(false, [0, 1, 3, 6, 10, 15, 21, 28, 36]);
        p.record(false, [10, 11, 13, 16, 20, 25, 31, 38, 46]);
        p.record(true, [0, 2, 4, 6, 8, 10, 12, 14, 16]);
        assert_eq!(p.staged.count, 2);
        assert_eq!(p.staged.phase_us, [2, 4, 6, 8, 10, 12, 14, 16]);
        assert_eq!(p.repeated.count, 1);
        assert_eq!(p.repeated.phase_us, [2; 8]);
        assert!(p.valid);
        p.record(true, [1, 0, 3, 4, 5, 6, 7, 8, 9]);
        assert!(!p.valid);
        assert_eq!(p.repeated.count, 1);
        assert_eq!(p.repeated.phase_us, [2; 8]);
    }

    #[test]
    fn native_profile_keeps_dma_phases_and_i2c_separate() {
        let mut p = NativeSequenceProfile::default();
        p.record_row([0, 1, 3, 6, 10, 15, 21, 28]);
        p.record_row([10, 12, 14, 16, 20, 25, 31, 39]);
        p.record_i2c(50);
        p.record_i2c(70);
        assert_eq!(p.phase_us, [3, 4, 5, 8, 10, 12, 15]);
        assert_eq!(p.i2c_checks, 2);
        assert_eq!(p.i2c_us, 120);
        assert!(p.valid);
        p.record_row([1, 0, 3, 4, 5, 6, 7, 8]);
        assert!(!p.valid);
        assert_eq!(p.phase_us, [3, 4, 5, 8, 10, 12, 15]);
        p.invalidate();
        assert!(!p.valid);
    }
}
