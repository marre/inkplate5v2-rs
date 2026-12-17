// SPDX-License-Identifier: Apache-2.0

//! Finite two-buffer producer/consumer schedule. The target owner must
//! finish a finite DMA transfer before reusing its slot and retain both
//! buffers on any uncertain completion. This is not a circular chain.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Event {
    Fill { block: usize, slot: usize },
    Start { slot: usize },
    Finish { slot: usize },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Schedule {
    Prefilled,
    Sequential,
    Overlap,
}

/// A failed event terminates the schedule without publishing a later start
/// or refill. The caller owns hardware stop and error containment.
pub(crate) fn run<E>(
    blocks: usize,
    schedule: Schedule,
    mut event: impl FnMut(Event) -> Result<(), E>,
) -> Result<(), E> {
    if blocks == 0 {
        return Ok(());
    }
    if schedule != Schedule::Sequential {
        event(Event::Fill { block: 0, slot: 0 })?;
    }
    if schedule == Schedule::Prefilled && blocks > 1 {
        event(Event::Fill { block: 1, slot: 1 })?;
    }
    for block in 0..blocks {
        let slot = block % 2;
        if schedule == Schedule::Sequential {
            event(Event::Fill { block, slot })?;
        }
        event(Event::Start { slot })?;
        if schedule == Schedule::Overlap && block + 1 < blocks {
            event(Event::Fill {
                block: block + 1,
                slot: 1 - slot,
            })?;
        }
        event(Event::Finish { slot })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::cell::Cell;

    #[test]
    fn exact_alternation_never_refills_the_active_slot() {
        for blocks in [0, 1, 2, 3, 720] {
            let mut active = None;
            let mut staged = [None; 2];
            let mut sent = 0;
            let mut overlapped = 0;
            run(blocks, Schedule::Overlap, |event| {
                match event {
                    Event::Fill { block, slot } => {
                        assert_ne!(active, Some(slot));
                        assert!(staged[slot].is_none());
                        staged[slot] = Some(block);
                        if active.is_some() {
                            overlapped += 1;
                        }
                    }
                    Event::Start { slot } => {
                        assert!(active.is_none());
                        assert_eq!(staged[slot], Some(sent));
                        active = Some(slot);
                    }
                    Event::Finish { slot } => {
                        assert_eq!(active, Some(slot));
                        assert_eq!(staged[slot].take(), Some(sent));
                        active = None;
                        sent += 1;
                    }
                }
                Ok::<_, ()>(())
            })
            .unwrap();
            assert_eq!(sent, blocks);
            assert_eq!(overlapped, blocks.saturating_sub(1));
            assert_eq!(active, None);
            assert_eq!(staged, [None; 2]);
        }
    }

    #[test]
    fn baseline_schedules_never_fill_during_dma() {
        for schedule in [Schedule::Prefilled, Schedule::Sequential] {
            for blocks in [0, 1, 2, 3, 720] {
                let mut active = None;
                let mut prepared = [None; 2];
                let mut fills = 0;
                let mut sent = 0;
                run(blocks, schedule, |event| {
                    match event {
                        Event::Fill { block, slot } => {
                            assert!(active.is_none());
                            prepared[slot] = Some(block);
                            fills += 1;
                        }
                        Event::Start { slot } => {
                            assert!(active.is_none());
                            assert_eq!(slot, sent % 2);
                            let expected = if schedule == Schedule::Prefilled {
                                slot
                            } else {
                                sent
                            };
                            assert_eq!(prepared[slot], Some(expected));
                            active = Some(slot);
                        }
                        Event::Finish { slot } => {
                            assert_eq!(active.take(), Some(slot));
                            sent += 1;
                        }
                    }
                    Ok::<_, ()>(())
                })
                .unwrap();
                assert_eq!(sent, blocks);
                assert_eq!(active, None);
                assert_eq!(
                    fills,
                    if schedule == Schedule::Prefilled {
                        blocks.min(2)
                    } else {
                        blocks
                    }
                );
            }
        }
    }

    #[test]
    fn every_failure_prevents_all_later_events() {
        // Four blocks each fill/start/finish once.
        for fail_at in 0..12 {
            let seen = Cell::new(0);
            let result = run(4, Schedule::Overlap, |_| {
                let index = seen.get();
                seen.set(index + 1);
                if index == fail_at { Err(index) } else { Ok(()) }
            });
            assert_eq!(result, Err(fail_at));
            assert_eq!(seen.get(), fail_at + 1);
        }
    }
}
