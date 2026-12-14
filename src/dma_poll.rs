// SPDX-License-Identifier: Apache-2.0

//! Bounded polling shared by the target DMA EOF, idle and park checks.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PollError {
    Descriptor,
    Timeout,
    ClockRegressed,
    DmaUnconfirmed,
}

/// A TX idle indication alone says nothing about DMA ownership.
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

fn deadline(start: u64, now: u64, timeout: u64) -> Result<(), PollError> {
    match now.checked_sub(start) {
        None => Err(PollError::ClockRegressed),
        Some(elapsed) if elapsed >= timeout => Err(PollError::Timeout),
        Some(_) => Ok(()),
    }
}

pub(crate) fn wait(
    timeout_us: u64,
    mut now_us: impl FnMut() -> u64,
    mut sample: impl FnMut() -> Result<bool, PollError>,
) -> Result<(), PollError> {
    let start = now_us();
    for index in 0..POLL_LIMIT {
        if index % CLOCK_INTERVAL == 0 {
            deadline(start, now_us(), timeout_us)?;
        }
        if sample()? {
            return deadline(start, now_us(), timeout_us);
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
            wait(25_000, || values.next().unwrap(), || Ok(false)),
            Err(PollError::ClockRegressed)
        );
    }
}
