// SPDX-License-Identifier: Apache-2.0

//! Bounded polling shared by the target DMA EOF, idle and park checks.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PollError {
    Descriptor,
    Timeout,
    ClockRegressed,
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
