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
    #[cfg(feature = "uniform-frame")]
    UniformRows {
        row: &'a [u8; DMA_ROW_BYTES],
        start_ms: u64,
    },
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
pub(crate) const FRAME_TIMEOUT_MS: u64 = 500;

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
    now_ms: impl FnMut() -> u64,
    perform: impl FnMut(Event<'_>) -> Result<(), E>,
) -> Result<(), Error<E>> {
    run_inner(source, now_ms, perform, false)
}

#[cfg(feature = "uniform-frame")]
pub(crate) fn run_batched<E>(
    source: Source<'_>,
    now_ms: impl FnMut() -> u64,
    perform: impl FnMut(Event<'_>) -> Result<(), E>,
) -> Result<(), Error<E>> {
    run_inner(source, now_ms, perform, true)
}

fn run_inner<E>(
    source: Source<'_>,
    mut now_ms: impl FnMut() -> u64,
    mut perform: impl FnMut(Event<'_>) -> Result<(), E>,
    batch_uniform: bool,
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
    #[cfg(feature = "uniform-frame")]
    if batch_uniform && matches!(source, Source::Uniform(_)) {
        check(start, now_ms())?;
        perform(Event::UniformRows {
            row: &packed,
            start_ms: start,
        })
        .map_err(Error::Io)?;
        check(start, now_ms())?;
    } else {
        for y in 0..HEIGHT {
            check(start, now_ms())?;
            perform_row(
                source,
                image,
                phase.as_ref(),
                y,
                &mut packed,
                &mut logical,
                &mut perform,
            )?;
        }
    }
    #[cfg(not(feature = "uniform-frame"))]
    for y in 0..HEIGHT {
        let _ = batch_uniform;
        check(start, now_ms())?;
        perform_row(
            source,
            image,
            phase.as_ref(),
            y,
            &mut packed,
            &mut logical,
            &mut perform,
        )?;
    }
    perform(Event::RowsEnd).map_err(Error::Io)?;
    for &step in FRAME_SETTLE {
        check(start, now_ms())?;
        perform(Event::Timing(step)).map_err(Error::Io)?;
    }
    check(start, now_ms())
}

fn perform_row<E>(
    source: Source<'_>,
    image: Option<Frame<'_>>,
    phase: Option<&GrayPhase>,
    y: usize,
    packed: &mut [u8; DMA_ROW_BYTES],
    logical: &mut [u8; DRIVE_ROW_BYTES],
    perform: &mut impl FnMut(Event<'_>) -> Result<(), E>,
) -> Result<(), Error<E>> {
    if let (Some(frame), Some(phase)) = (image, phase) {
        let row = &frame.as_bytes()[y * ROW_BYTES..(y + 1) * ROW_BYTES];
        let row: &[u8; ROW_BYTES] = row.try_into().expect("checked native frame");
        phase.encode(row, logical);
        pack_gray_row(logical, packed);
    }
    let event = if y != 0 && matches!(source, Source::Uniform(_)) {
        Event::RepeatRow
    } else {
        Event::Row(packed)
    };
    #[cfg(feature = "encoded-demo")]
    let event = match source {
        Source::Encoded { frame, phase } => {
            Event::Row(frame.row(phase, y).ok_or(Error::InvalidPhase)?)
        }
        _ => event,
    };
    perform(event).map_err(Error::Io)
}

/// The target uses the same monotonic epoch as the outer frame scanner.
#[cfg(feature = "uniform-frame")]
#[inline(always)]
pub(crate) fn uniform_loop<E>(
    start_ms: u64,
    mut now_ms: impl FnMut() -> u64,
    mut row: impl FnMut(usize) -> Result<(), E>,
) -> Result<(), Error<E>> {
    for index in 0..HEIGHT {
        check(start_ms, now_ms())?;
        row(index).map_err(Error::Io)?;
    }
    check(start_ms, now_ms())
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
                    #[cfg(feature = "uniform-frame")]
                    Event::UniformRows { .. } => panic!("ordinary path must not batch"),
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

    #[cfg(feature = "uniform-frame")]
    #[test]
    fn uniform_loop_is_bounded_and_stops_on_first_failure() {
        let mut count = 0;
        assert_eq!(
            uniform_loop(5, || 5, |index| {
                assert_eq!(index, count);
                count += 1;
                Ok::<(), ()>(())
            }),
            Ok(())
        );
        assert_eq!(count, 720);

        let mut count = 0;
        assert_eq!(
            uniform_loop(5, || 5, |index| {
                count += 1;
                if index == 17 { Err(17) } else { Ok(()) }
            }),
            Err(Error::Io(17))
        );
        assert_eq!(count, 18);

        let time = Cell::new(5);
        let mut count = 0;
        assert_eq!(
            uniform_loop(5, || time.get(), |_| {
                count += 1;
                time.set(505);
                Ok::<(), ()>(())
            }),
            Err(Error::Timeout)
        );
        assert_eq!(count, 1);
        assert_eq!(
            uniform_loop(5, || 4, |_| panic!("regressed clock must not send")),
            Err::<(), Error<()>>(Error::ClockRegressed)
        );
    }

    #[cfg(feature = "uniform-frame")]
    #[test]
    fn batched_uniform_dispatches_once_after_vertical_start() {
        let mut batches = 0;
        let mut edges = 0;
        let result = run_batched(
            Source::Uniform(0x55),
            || 7,
            |event| {
                match event {
                    Event::UniformRows { row, start_ms } => {
                        assert_eq!(edges, FRAME_START.len());
                        assert_eq!(start_ms, 7);
                        assert_eq!(&row[..320], &[0x55; 320]);
                        assert_eq!(&row[320..], &[0; 16]);
                        batches += 1;
                    }
                    Event::Timing(_) => edges += 1,
                    Event::Row(_) | Event::RepeatRow => panic!("unexpected ordinary row"),
                    Event::RowsStart | Event::RowsEnd => {}
                }
                Ok::<(), ()>(())
            },
        );
        assert_eq!(result, Ok(()));
        assert_eq!(batches, 1);
        assert_eq!(edges, FRAME_START.len() + 1);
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
