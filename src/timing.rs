// SPDX-License-Identifier: Apache-2.0

//! ED052TC4 scan timing requirements. See docs/panel-timing.md.
//! Delays are minimum requested software guards, not measured pad timing.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Step {
    Ckv(bool),
    Spv(bool),
    Sph(bool),
    Le(bool),
    WaitUs(u32),
}

use Step::{Ckv, Le, Sph, Spv, WaitUs};

/// Vertical start: the leading pulse followed by three invisible gate rows.
/// Every falling-to-rising CKV interval has its own explicit guard.
pub(crate) const FRAME_START: &[Step] = &[
    Ckv(true),
    WaitUs(7),
    Spv(false),
    WaitUs(10),
    Ckv(false),
    WaitUs(1),
    Ckv(true),
    WaitUs(8),
    Spv(true),
    WaitUs(10),
    Ckv(false),
    WaitUs(1),
    Ckv(true),
    WaitUs(18),
    Ckv(false),
    WaitUs(1),
    Ckv(true),
    WaitUs(18),
    Ckv(false),
    WaitUs(1),
    Ckv(true),
];

/// Establish start-of-row signals before the first DMA-generated clock.
pub(crate) const ROW_START: &[Step] = &[Sph(false), Ckv(true)];

/// Release source start at DMA EOF, independently of transmitter idle.
pub(crate) const DMA_EOF: &[Step] = &[Sph(true)];

/// Run only after transmitter idle has been verified, never at DMA EOF alone.
pub(crate) const ROW_LATCH: &[Step] = &[
    Ckv(false),
    WaitUs(1),
    Le(true),
    WaitUs(1),
    Le(false),
    WaitUs(1),
];

pub(crate) const FRAME_SETTLE: &[Step] = &[WaitUs(230)];

/// Internal executor. The caller implements bounded GPIO/I2C operations
/// and synchronous microsecond guards. On error, stop advancing the
/// sequence; the owning lifecycle is responsible for containment.
pub(crate) fn apply<E>(
    steps: &[Step],
    mut perform: impl FnMut(Step) -> Result<(), E>,
) -> Result<(), E> {
    for &step in steps {
        perform(step)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vertical_start_has_four_guarded_low_pulses_and_restores_spv() {
        let mut ckv = false;
        let mut low_us = 0;
        let mut pulses = 0;
        let mut spv = true;
        let mut spv_changes = 0;
        let mut elapsed = 0;
        for &step in FRAME_START {
            match step {
                Ckv(true) => {
                    if pulses > 0 {
                        assert!(!ckv);
                        assert_eq!(low_us, 1);
                    }
                    ckv = true;
                }
                Ckv(false) => {
                    assert!(ckv);
                    ckv = false;
                    pulses += 1;
                    low_us = 0;
                }
                Spv(high) => {
                    assert!(ckv);
                    assert_ne!(high, spv);
                    spv = high;
                    spv_changes += 1;
                }
                WaitUs(us) => {
                    elapsed += us;
                    if !ckv {
                        low_us += us;
                    }
                }
                _ => panic!("unexpected vertical control"),
            }
        }
        assert_eq!(pulses, 4);
        assert_eq!(spv_changes, 2);
        assert!(ckv && spv);
        assert_eq!(elapsed, 75);
    }

    #[test]
    fn dma_eof_and_idle_latch_are_distinct_boundaries() {
        assert_eq!(ROW_START, &[Sph(false), Ckv(true)]);
        assert_eq!(DMA_EOF, &[Sph(true)]);
        assert_eq!(
            ROW_LATCH,
            &[
                Ckv(false),
                WaitUs(1),
                Le(true),
                WaitUs(1),
                Le(false),
                WaitUs(1),
            ]
        );
        assert_eq!(FRAME_SETTLE, &[WaitUs(230)]);
    }

    #[test]
    fn executor_propagates_each_failure_without_further_steps() {
        for fail_at in 0..FRAME_START.len() {
            let mut count = 0;
            let result = apply(FRAME_START, |step| {
                assert_eq!(step, FRAME_START[count]);
                count += 1;
                if count == fail_at + 1 {
                    Err(fail_at)
                } else {
                    Ok(())
                }
            });
            assert_eq!(result, Err(fail_at));
            assert_eq!(count, fail_at + 1);
        }
    }

    #[test]
    fn executor_preserves_every_step_in_order() {
        let mut count = 0;
        assert_eq!(
            apply(FRAME_START, |step| {
                assert_eq!(step, FRAME_START[count]);
                count += 1;
                Ok::<(), ()>(())
            }),
            Ok(())
        );
        assert_eq!(count, FRAME_START.len());
    }
}
