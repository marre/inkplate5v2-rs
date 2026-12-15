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
}
