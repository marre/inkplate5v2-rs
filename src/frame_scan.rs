// SPDX-License-Identifier: Apache-2.0

//! One complete native ED052TC4 frame, with bounded row count and time.

use crate::{
    Frame, HEIGHT, ROW_BYTES,
    refresh_plan::uniform_row,
    scanline::{DMA_ROW_BYTES, pack_gray_row},
    timing::{FRAME_SETTLE, FRAME_START, Step},
    waveform::{DRIVE_ROW_BYTES, GrayPhase},
};

#[derive(Clone, Copy)]
pub(crate) enum Source<'a> {
    Uniform(u8),
    Image {
        frame: Frame<'a>,
        phase: usize,
    },
    #[cfg(feature = "encoded-demo")]
    Encoded {
        frame: crate::encoded::EncodedFrame<'a>,
        phase: usize,
    },
}

pub(crate) enum Event<'a> {
    Timing(Step),
    Row(&'a [u8; DMA_ROW_BYTES]),
    RepeatRow,
    RowsStart,
    RowsEnd,
}

#[derive(Debug, Eq, PartialEq)]
pub(crate) enum Error<E> {
    InvalidPhase,
    Io(E),
    Timeout,
    ClockRegressed,
}

// Conservative bring-up limit, not a performance target. Each individual
// row transfer and I2C transaction must also have its own finite deadline.
const FRAME_TIMEOUT_MS: u64 = 500;

fn check<E>(start: u64, now: u64) -> Result<(), Error<E>> {
    match now.checked_sub(start) {
        None => Err(Error::ClockRegressed),
        Some(ms) if ms >= FRAME_TIMEOUT_MS => Err(Error::Timeout),
        Some(_) => Ok(()),
    }
}

/// No allocation and no previous framebuffer. Uniform rows are encoded
/// once, image rows are encoded from native top-to-bottom storage.
pub(crate) fn run<E>(
    source: Source<'_>,
    mut now_ms: impl FnMut() -> u64,
    mut perform: impl FnMut(Event<'_>) -> Result<(), E>,
) -> Result<(), Error<E>> {
    let (image, phase) = match source {
        Source::Uniform(_) => (None, None),
        #[cfg(feature = "encoded-demo")]
        Source::Encoded { .. } => (None, None),
        Source::Image { frame, phase } => (
            Some(frame),
            Some(GrayPhase::new(phase).ok_or(Error::InvalidPhase)?),
        ),
    };
    let mut packed = [0; DMA_ROW_BYTES];
    if let Source::Uniform(value) = source {
        uniform_row(value, &mut packed);
    }
    let mut logical = [0; DRIVE_ROW_BYTES];
    let start = now_ms();
    for &step in FRAME_START {
        check(start, now_ms())?;
        perform(Event::Timing(step)).map_err(Error::Io)?;
    }
    perform(Event::RowsStart).map_err(Error::Io)?;
    for y in 0..HEIGHT {
        check(start, now_ms())?;
        if let (Some(frame), Some(phase)) = (image, phase.as_ref()) {
            let row = &frame.as_bytes()[y * ROW_BYTES..(y + 1) * ROW_BYTES];
            let row: &[u8; ROW_BYTES] = row.try_into().expect("checked native frame");
            phase.encode(row, &mut logical);
            pack_gray_row(&logical, &mut packed);
        }
        let event = if y != 0 && matches!(source, Source::Uniform(_)) {
            Event::RepeatRow
        } else {
            Event::Row(&packed)
        };
        #[cfg(feature = "encoded-demo")]
        let event = match source {
            Source::Encoded { frame, phase } => {
                Event::Row(frame.row(phase, y).ok_or(Error::InvalidPhase)?)
            }
            _ => event,
        };
        perform(event).map_err(Error::Io)?;
    }
    perform(Event::RowsEnd).map_err(Error::Io)?;
    for &step in FRAME_SETTLE {
        check(start, now_ms())?;
        perform(Event::Timing(step)).map_err(Error::Io)?;
    }
    check(start, now_ms())
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::cell::Cell;

    #[test]
    fn uniform_frame_has_exact_vertical_start_rows_and_settle() {
        let mut edges = 0;
        let mut rows = 0;
        let mut in_rows = false;
        let result = run(
            Source::Uniform(0xaa),
            || 0,
            |event| {
                match event {
                    Event::Timing(step) if rows == 0 => {
                        assert_eq!(step, FRAME_START[edges]);
                        edges += 1;
                    }
                    Event::Timing(step) => {
                        assert_eq!(rows, HEIGHT);
                        assert_eq!(step, Step::WaitUs(230));
                        edges += 1;
                    }
                    Event::RowsStart => {
                        assert_eq!(edges, FRAME_START.len());
                        assert_eq!(rows, 0);
                        assert!(!in_rows);
                        in_rows = true;
                    }
                    Event::RowsEnd => {
                        assert_eq!(rows, HEIGHT);
                        assert!(in_rows);
                        in_rows = false;
                    }
                    Event::Row(row) => {
                        assert!(in_rows);
                        assert_eq!(edges, FRAME_START.len());
                        assert!(row[..DRIVE_ROW_BYTES].iter().all(|&b| b == 0xaa));
                        assert!(row[DRIVE_ROW_BYTES..].iter().all(|&b| b == 0));
                        assert_eq!(rows, 0);
                        rows += 1;
                    }
                    Event::RepeatRow => {
                        assert!(in_rows);
                        assert_eq!(edges, FRAME_START.len());
                        assert!(rows > 0);
                        rows += 1;
                    }
                }
                Ok::<(), ()>(())
            },
        );
        assert_eq!(result, Ok(()));
        assert_eq!(rows, 720);
        assert_eq!(edges, FRAME_START.len() + 1);
        assert!(!in_rows);
    }

    #[test]
    fn image_rows_follow_native_storage_order() {
        let mut image = [0; crate::FRAME_BYTES];
        image[(HEIGHT - 1) * ROW_BYTES..].fill(0xff);
        let frame = Frame::from_bytes(&image).unwrap();
        let phase = GrayPhase::new(2).unwrap();
        let mut logical = [0; DRIVE_ROW_BYTES];
        let mut expected = [0; DMA_ROW_BYTES];
        let mut rows = 0;
        let result = run(
            Source::Image { frame, phase: 2 },
            || 0,
            |event| {
                assert!(!matches!(event, Event::RepeatRow));
                if let Event::Row(row) = event {
                    let input = if rows == HEIGHT - 1 {
                        [0xff; ROW_BYTES]
                    } else {
                        [0; ROW_BYTES]
                    };
                    phase.encode(&input, &mut logical);
                    pack_gray_row(&logical, &mut expected);
                    assert_eq!(row, &expected);
                    rows += 1;
                }
                Ok::<(), ()>(())
            },
        );
        assert_eq!(result, Ok(()));
        assert_eq!(rows, HEIGHT);
    }

    #[test]
    fn failure_aborts_without_later_rows_or_settle() {
        let mut count = 0;
        let result = run(
            Source::Uniform(0),
            || 0,
            |event| {
                if matches!(event, Event::Row(_) | Event::RepeatRow) {
                    count += 1;
                    if count == 17 {
                        return Err(17);
                    }
                }
                Ok(())
            },
        );
        assert_eq!(result, Err(Error::Io(17)));
        assert_eq!(count, 17);
    }

    #[test]
    fn late_row_is_not_reported_as_success() {
        let time = Cell::new(0);
        let mut rows = 0;
        let result = run(
            Source::Uniform(0),
            || time.get(),
            |event| {
                if matches!(event, Event::Row(_) | Event::RepeatRow) {
                    rows += 1;
                    time.set(FRAME_TIMEOUT_MS);
                }
                Ok::<(), ()>(())
            },
        );
        assert_eq!(result, Err(Error::Timeout));
        assert_eq!(rows, 1);
    }
}
