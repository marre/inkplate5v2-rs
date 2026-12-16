// SPDX-License-Identifier: Apache-2.0

//! Bounded polling shared by the target DMA EOF and idle checks.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PollError {
    Descriptor,
    Timeout,
    ClockRegressed,
    DmaUnconfirmed,
}

/// A TX idle indication alone says nothing about DMA ownership.
#[cfg_attr(
    all(feature = "iram-transport", target_arch = "xtensa"),
    inline(always)
)]
pub(crate) fn stopped(
    dma_pending: bool,
    tx_started: bool,
    tx_idle: bool,
) -> Result<bool, PollError> {
    if tx_started || !tx_idle {
        Ok(false)
    } else if dma_pending {
        Err(PollError::DmaUnconfirmed)
    } else {
        Ok(true)
    }
}

/// A finite TX descriptor list must finish without descriptor errors,
/// and the transmitter must independently drain.
#[cfg_attr(
    all(feature = "iram-transport", target_arch = "xtensa"),
    inline(always)
)]
pub(crate) fn completed(
    total_eof: bool,
    tx_idle: bool,
    descriptor_error: bool,
) -> Result<bool, PollError> {
    if descriptor_error {
        Err(PollError::Descriptor)
    } else {
        Ok(total_eof && tx_idle)
    }
}

// Check the clock periodically, not between every FIFO status read. The
// finite iteration cap also bounds a wait if the monotonic clock stalls.
const POLL_LIMIT: usize = 1_000_000;
const CLOCK_INTERVAL: usize = 256;

#[cfg_attr(
    all(feature = "iram-transport", target_arch = "xtensa"),
    inline(always)
)]
pub(crate) fn deadline(start: u64, now: u64, timeout: u64) -> Result<(), PollError> {
    match now.checked_sub(start) {
        None => Err(PollError::ClockRegressed),
        Some(elapsed) if elapsed >= timeout => Err(PollError::Timeout),
        Some(_) => Ok(()),
    }
}

#[cfg_attr(
    all(feature = "iram-transport", target_arch = "xtensa"),
    inline(always)
)]
pub(crate) fn wait(
    timeout_us: u64,
    mut now_us: impl FnMut() -> u64,
    sample: impl FnMut() -> Result<bool, PollError>,
) -> Result<(), PollError> {
    let start = now_us();
    wait_from(start, timeout_us, now_us, sample)
}

/// Poll against an existing monotonic start timestamp. Success always
/// requires a fresh clock sample; an expired or regressed clock cannot
/// qualify success. The initial status sample must be read-only. Pending
/// waits check time every CLOCK_INTERVAL polls, as in wait().
#[cfg_attr(
    all(feature = "iram-transport", target_arch = "xtensa"),
    inline(always)
)]
pub(crate) fn wait_from(
    start: u64,
    timeout_us: u64,
    mut now_us: impl FnMut() -> u64,
    mut sample: impl FnMut() -> Result<bool, PollError>,
) -> Result<(), PollError> {
    for index in 0..POLL_LIMIT {
        if cfg!(feature = "lean-transport") && index == 0 {
            // The start timestamp already establishes the initial deadline.
            // Still reject zero timeout, and check fresh time before success.
            deadline(start, start, timeout_us)?;
        } else if index % CLOCK_INTERVAL == 0 {
            deadline(start, now_us(), timeout_us)?;
        }
        if sample()? {
            return deadline(start, now_us(), timeout_us);
        }
    }
    Err(PollError::Timeout)
}

/// Poll a time-sensitive completion from a timestamp sampled before the
/// hardware start. Do not read the timer between observing completion and
/// releasing the signal. The edge must be a safe deassertion even if the
/// deadline has expired; the final deadline check still rejects late success.
#[inline(always)]
pub(crate) fn wait_edge(
    start: u64,
    timeout_us: u64,
    mut now_us: impl FnMut() -> u64,
    mut sample: impl FnMut() -> Result<bool, PollError>,
    mut release: impl FnMut(),
) -> Result<(), PollError> {
    for index in 1..=POLL_LIMIT {
        if sample()? {
            release();
            return deadline(start, now_us(), timeout_us);
        }
        if index % CLOCK_INTERVAL == 0 {
            deadline(start, now_us(), timeout_us)?;
        }
    }
    Err(PollError::Timeout)
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::cell::Cell;

    #[test]
    fn idle_without_a_started_dma_is_valid_but_not_after_an_uncertain_transfer() {
        for started in [false, true] {
            for idle in [false, true] {
                assert_eq!(stopped(false, started, idle), Ok(!started && idle));
                assert_eq!(
                    stopped(true, started, idle),
                    if !started && idle {
                        Err(PollError::DmaUnconfirmed)
                    } else {
                        Ok(false)
                    }
                );
            }
        }
    }

    #[test]
    fn completion_requires_both_eof_and_idle_and_rejects_descriptor_error() {
        for eof in [false, true] {
            for idle in [false, true] {
                assert_eq!(completed(eof, idle, false), Ok(eof && idle));
                assert_eq!(completed(eof, idle, true), Err(PollError::Descriptor));
            }
        }
    }

    #[test]
    fn completion_and_descriptor_error_are_distinct() {
        let mut count = 0;
        assert_eq!(
            wait(
                25_000,
                || 0,
                || {
                    count += 1;
                    Ok(count == 3)
                }
            ),
            Ok(())
        );
        assert_eq!(count, 3);
        assert_eq!(
            wait(25_000, || 0, || Err(PollError::Descriptor)),
            Err(PollError::Descriptor)
        );
    }

    #[test]
    fn edge_precedes_timer_read_and_late_completion_is_rejected() {
        for elapsed in [1, 25_000] {
            let released = Cell::new(false);
            let samples = Cell::new(0);
            let result = wait_edge(
                0,
                25_000,
                || {
                    assert!(released.get());
                    elapsed
                },
                || {
                    samples.set(samples.get() + 1);
                    Ok(samples.get() == 3)
                },
                || released.set(true),
            );
            assert_eq!(samples.get(), 3);
            assert!(released.get());
            assert_eq!(
                result,
                if elapsed == 25_000 {
                    Err(PollError::Timeout)
                } else {
                    Ok(())
                }
            );
        }
    }

    #[test]
    fn edge_wait_does_not_release_on_error_or_missing_completion() {
        assert_eq!(
            wait_edge(
                0,
                25_000,
                || 0,
                || Err(PollError::Descriptor),
                || panic!("descriptor failure must not signal completion"),
            ),
            Err(PollError::Descriptor)
        );
        let samples = Cell::new(0);
        assert_eq!(
            wait_edge(
                0,
                25_000,
                || 25_000,
                || {
                    samples.set(samples.get() + 1);
                    Ok(false)
                },
                || panic!("missing completion must not release"),
            ),
            Err(PollError::Timeout)
        );
        assert_eq!(samples.get(), CLOCK_INTERVAL);
        assert_eq!(
            wait_edge(
                0,
                25_000,
                || 0,
                || Ok(false),
                || panic!("stalled clock must not release"),
            ),
            Err(PollError::Timeout)
        );
    }

    #[test]
    fn expired_completion_is_not_success() {
        let time = Cell::new(0);
        assert_eq!(
            wait(
                25_000,
                || time.get(),
                || {
                    time.set(25_000);
                    Ok(true)
                }
            ),
            Err(PollError::Timeout)
        );
    }

    #[test]
    fn immediate_success_retains_fresh_deadline_check() {
        let reads = Cell::new(0);
        let samples = Cell::new(0);
        assert_eq!(
            wait(
                25_000,
                || {
                    reads.set(reads.get() + 1);
                    10
                },
                || {
                    samples.set(samples.get() + 1);
                    Ok(true)
                },
            ),
            Ok(())
        );
        assert_eq!(samples.get(), 1);
        assert_eq!(
            reads.get(),
            if cfg!(feature = "lean-transport") {
                2
            } else {
                3
            }
        );
    }

    #[test]
    fn pending_wait_checks_deadline_within_one_poll_interval() {
        let samples = Cell::new(0);
        assert_eq!(
            wait(
                25_000,
                || {
                    if samples.get() == CLOCK_INTERVAL {
                        25_000
                    } else {
                        0
                    }
                },
                || {
                    samples.set(samples.get() + 1);
                    Ok(false)
                },
            ),
            Err(PollError::Timeout)
        );
        assert_eq!(samples.get(), CLOCK_INTERVAL);
    }

    #[test]
    fn shared_budget_rejects_late_success_across_stages() {
        let clock = Cell::new(0);
        let start = clock.get();
        clock.set(12_000);
        assert_eq!(
            wait_from(start, 25_000, || clock.get(), || Ok(true)),
            Ok(())
        );
        clock.set(24_999);
        assert_eq!(deadline(start, clock.get(), 25_000), Ok(()));
        clock.set(25_000);
        assert_eq!(
            wait_from(start, 25_000, || clock.get(), || Ok(true)),
            Err(PollError::Timeout)
        );
        // A stop attempt has its own new budget after transfer expiry.
        assert_eq!(wait(25_000, || clock.get(), || Ok(true)), Ok(()));
    }

    #[test]
    fn shared_budget_rejects_regression_and_pending_timeout() {
        assert_eq!(
            wait_from(100, 25_000, || 99, || Ok(true)),
            Err(PollError::ClockRegressed)
        );
        let samples = Cell::new(0);
        assert_eq!(
            wait_from(
                100,
                25_000,
                || if samples.get() == CLOCK_INTERVAL {
                    25_100
                } else {
                    100
                },
                || {
                    samples.set(samples.get() + 1);
                    Ok(false)
                },
            ),
            Err(PollError::Timeout)
        );
        assert_eq!(samples.get(), CLOCK_INTERVAL);
    }

    #[test]
    fn zero_timeout_does_not_sample() {
        assert_eq!(
            wait(0, || 0, || panic!("expired wait must not sample")),
            Err(PollError::Timeout)
        );
    }

    #[test]
    fn stalled_clock_has_finite_limit() {
        let mut count = 0;
        assert_eq!(
            wait(
                25_000,
                || 0,
                || {
                    count += 1;
                    Ok(false)
                }
            ),
            Err(PollError::Timeout)
        );
        assert_eq!(count, POLL_LIMIT);
    }

    #[test]
    fn regressing_clock_is_not_success() {
        let mut values = [10, 9].into_iter();
        assert_eq!(
            wait(25_000, || values.next().unwrap(), || Ok(true)),
            Err(PollError::ClockRegressed)
        );
    }
}
