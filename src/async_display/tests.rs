// SPDX-License-Identifier: Apache-2.0

use super::shared::DisplayShared;
use super::worker::WorkerCore;
use super::{
    AbortError, DisplayClient, DisplayClock, DisplayEvent, DisplayPhase, DisplayStatus,
    DisplayWait, OperationOutcome, WaitError, WaitPhase, WaitRequest,
};
use crate::power::lifecycle::Controller;
use crate::power::lifecycle::optical::tests::{Fail, MockOptical};
use crate::power::lifecycle::tests::{Bus, Delay};
use crate::{FRAME_BYTES, Framebuffer};
use core::{
    cell::Cell,
    future::Future,
    pin::Pin,
    task::{Context, Poll, Waker},
};
use embedded_hal::delay::DelayNs;
use std::{
    boxed::Box,
    cell::RefCell,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    task::Wake,
    vec,
    vec::Vec,
};

#[derive(Default)]
struct TimeInner {
    now_us: u64,
    waits: Vec<WaitRequest>,
    pending_wait: Option<WaitRequest>,
    resume: bool,
    delays_ms: Vec<u32>,
}

#[derive(Clone)]
struct FakeClock {
    inner: Rc<RefCell<TimeInner>>,
}

impl DisplayClock for FakeClock {
    fn now_ms(&self) -> u64 {
        self.inner.borrow().now_us / 1_000
    }

    fn now_us(&self) -> u64 {
        self.inner.borrow().now_us
    }
}

struct WaitOnce {
    inner: Rc<RefCell<TimeInner>>,
}

impl Future for WaitOnce {
    type Output = ();

    fn poll(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<()> {
        let mut inner = self.inner.borrow_mut();
        if inner.resume {
            inner.resume = false;
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    }
}

struct FakeWait {
    inner: Rc<RefCell<TimeInner>>,
}

impl DelayNs for FakeWait {
    fn delay_ns(&mut self, ns: u32) {
        let mut inner = self.inner.borrow_mut();
        inner.now_us += u64::from(ns) / 1_000;
        let ms = ns / 1_000_000;
        if ms != 0 {
            inner.delays_ms.push(ms);
        }
    }
}

impl DisplayWait for FakeWait {
    async fn wait(&mut self, request: WaitRequest) {
        {
            let mut inner = self.inner.borrow_mut();
            inner.waits.push(request);
            inner.pending_wait = Some(request);
        }
        WaitOnce {
            inner: self.inner.clone(),
        }
        .await;
    }
}

struct CountWake {
    count: Arc<AtomicUsize>,
}

impl Wake for CountWake {
    fn wake(self: Arc<Self>) {
        self.count.fetch_add(1, Ordering::Relaxed);
    }
}

fn test_waker() -> (Waker, Arc<AtomicUsize>) {
    let count = Arc::new(AtomicUsize::new(0));
    let waker = Waker::from(Arc::new(CountWake {
        count: count.clone(),
    }));
    (waker, count)
}

fn framebuffer(fill: u8) -> Framebuffer<'static> {
    let bytes = vec![fill; FRAME_BYTES].into_boxed_slice();
    // SAFETY: test-only leaked boxed storage passed once to Framebuffer and
    // retained/returned exclusively by the worker/completion lifecycle.
    let leaked: &'static mut [u8] = Box::leak(bytes);
    Framebuffer::new(leaked).unwrap()
}

fn new_controller<'a>(
    optical: MockOptical<'a>,
    bus: Bus<'a>,
    time: &Rc<RefCell<TimeInner>>,
) -> Controller<Bus<'a>, MockOptical<'a>> {
    let mut controller = Controller::new(bus, optical);
    let clock = FakeClock {
        inner: time.clone(),
    };
    let mut wait = FakeWait {
        inner: time.clone(),
    };
    controller.initialize(&mut wait, || clock.now_ms()).unwrap();
    controller
}

fn poll_worker_once<F: Future<Output = ()>>(worker: &mut Pin<Box<F>>, waker: &Waker) {
    let mut cx = Context::from_waker(waker);
    match worker.as_mut().poll(&mut cx) {
        Poll::Pending => {}
        Poll::Ready(()) => panic!("worker loop returned"),
    }
}

fn next_wait<F: Future<Output = ()>>(
    worker: &mut Pin<Box<F>>,
    waker: &Waker,
    time: &Rc<RefCell<TimeInner>>,
) -> Option<WaitRequest> {
    if let Some(request) = time.borrow_mut().pending_wait.take() {
        return Some(request);
    }
    poll_worker_once(worker, waker);
    time.borrow_mut().pending_wait.take()
}

fn resume_wait(time: &Rc<RefCell<TimeInner>>, delta_us: u64) {
    let mut inner = time.borrow_mut();
    inner.now_us += delta_us;
    inner.resume = true;
}

fn drive_to_idle<F: Future<Output = ()>>(
    worker: &mut Pin<Box<F>>,
    waker: &Waker,
    time: &Rc<RefCell<TimeInner>>,
    mut advance: impl FnMut(WaitRequest) -> u64,
) {
    while let Some(request) = next_wait(worker, waker, time) {
        let delta = advance(request);
        resume_wait(time, delta);
    }
}

fn poll_waiter_once<PendingFuture: Future>(future: PendingFuture) {
    let (waker, _) = test_waker();
    let mut future = Box::pin(future);
    let mut cx = Context::from_waker(&waker);
    assert!(matches!(future.as_mut().poll(&mut cx), Poll::Pending));
}

fn ready<F: Future>(future: F) -> F::Output {
    let (waker, _) = test_waker();
    let mut future = Box::pin(future);
    let mut cx = Context::from_waker(&waker);
    match future.as_mut().poll(&mut cx) {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("future unexpectedly pending"),
    }
}

fn exact(request: WaitRequest) -> u64 {
    u64::from(request.milliseconds) * 1_000
}

#[test]
fn async_worker_matches_blocking_refresh_and_wait_sequence() {
    let blocking_event = Cell::new(None);
    let blocking_time = Cell::new(0u64);
    let mut blocking: Controller<Bus<'_>, MockOptical<'_>> =
        Controller::new(Bus::new(&blocking_event), MockOptical::new(&blocking_event));
    let mut delay = Delay(&blocking_time);
    blocking
        .initialize(&mut delay, || blocking_time.get())
        .unwrap();
    let blocking_frame = framebuffer(0x55);
    blocking
        .refresh_explicit_observed(
            blocking_frame.as_frame(),
            &mut delay,
            || blocking_time.get(),
            || 0,
            |_| {},
        )
        .unwrap();

    let event = Cell::new(None);
    let time = Rc::new(RefCell::new(TimeInner::default()));
    let controller = new_controller(MockOptical::new(&event), Bus::new(&event), &time);
    let shared = DisplayShared::new();
    let client = DisplayClient::new(&shared);
    let mut core = WorkerCore::new(controller, &shared);
    let clock = FakeClock {
        inner: time.clone(),
    };
    let mut wait = FakeWait {
        inner: time.clone(),
    };
    let mut worker = Box::pin(core.run(&mut wait, &clock));
    let (waker, wakes) = test_waker();

    let id = client.submit_refresh(framebuffer(0x55)).expect("accepted");
    assert_ne!(id.get(), 0);
    let mut waiter = Box::pin(client.wait_completion(id));
    let mut waiter_cx = Context::from_waker(&waker);
    assert!(matches!(
        waiter.as_mut().poll(&mut waiter_cx),
        Poll::Pending
    ));
    drive_to_idle(&mut worker, &waker, &time, exact);
    let completion = match waiter.as_mut().poll(&mut waiter_cx) {
        Poll::Ready(result) => result.unwrap(),
        Poll::Pending => panic!("completion waiter not notified"),
    };
    assert_eq!(completion.id(), id);
    assert_eq!(completion.outcome(), OperationOutcome::Ready);
    let summary = completion.summary().expect("ready summary");
    assert_eq!(summary.frames, 58);
    assert_eq!(summary.blocks, 319);
    assert!(summary.transactions_total > 0);
    let (_, _, returned) = completion.into_parts();
    let returned = returned.expect("frame returned");
    assert!(returned.as_bytes().iter().all(|&byte| byte == 0x55));
    assert_eq!(client.status(), DisplayStatus::Idle);
    assert_eq!(
        ready(client.wait_event()).unwrap(),
        DisplayEvent::ScanComplete { id }
    );
    assert_eq!(
        ready(client.wait_event()).unwrap(),
        DisplayEvent::Ready { id }
    );
    assert_eq!(client.try_next_event(), None);

    let expected = vec![
        WaitRequest {
            phase: WaitPhase::RampSettle,
            milliseconds: 1,
        },
        WaitRequest {
            phase: WaitPhase::BiasVerify,
            milliseconds: 1,
        },
        WaitRequest {
            phase: WaitPhase::ContainmentPanelGap,
            milliseconds: 1,
        },
        WaitRequest {
            phase: WaitPhase::ContainmentVcomGap,
            milliseconds: 1,
        },
        WaitRequest {
            phase: WaitPhase::DischargePoll,
            milliseconds: 5,
        },
        WaitRequest {
            phase: WaitPhase::DischargeSettle,
            milliseconds: 500,
        },
        WaitRequest {
            phase: WaitPhase::SleepGuard,
            milliseconds: 50,
        },
    ];
    assert_eq!(time.borrow().waits, expected);
    assert_eq!(
        time.borrow()
            .waits
            .iter()
            .map(|request| u64::from(request.milliseconds))
            .sum::<u64>(),
        559
    );
    assert!(time.borrow().delays_ms.contains(&5));
    assert!(wakes.load(Ordering::Relaxed) > 0);

    // Blocking DelayNs and async waits/delays cover the same elapsed time.
    assert_eq!(blocking_time.get(), time.borrow().now_us / 1_000);
}

#[test]
fn busy_backpressure_and_full_event_queue_do_not_block_progress() {
    let event = Cell::new(None);
    let time = Rc::new(RefCell::new(TimeInner::default()));
    let controller = new_controller(MockOptical::new(&event), Bus::new(&event), &time);
    let shared = DisplayShared::new();
    let client = DisplayClient::new(&shared);
    let mut core = WorkerCore::new(controller, &shared);
    let clock = FakeClock {
        inner: time.clone(),
    };
    let mut wait = FakeWait {
        inner: time.clone(),
    };
    let mut worker = Box::pin(core.run(&mut wait, &clock));
    let (waker, _) = test_waker();

    let first = framebuffer(0x55);
    let id = client.submit_refresh(first).expect("accepted");
    let second = framebuffer(0xaa);
    let rejected = client.submit_refresh(second).unwrap_err();
    assert_eq!(rejected.reason(), super::RequestErrorReason::Busy);
    assert_eq!(client.busy_rejects(), 1);
    let second = rejected.into_frame();

    drive_to_idle(&mut worker, &waker, &time, exact);
    assert_eq!(client.status(), DisplayStatus::Idle);
    // Completion is unconsumed, so a new command receives Busy and returns
    // its frame; no accepted operation is rejected or overwritten.
    let rejected = client.submit_refresh(second).unwrap_err();
    assert_eq!(rejected.reason(), super::RequestErrorReason::Busy);
    assert_eq!(client.busy_rejects(), 2);
    let frame = rejected.into_frame();

    let completion = ready(client.wait_completion(id)).unwrap();
    assert_eq!(completion.outcome(), OperationOutcome::Ready);
    assert_eq!(client.status(), DisplayStatus::Idle);

    // Reuse the returned frame for multiple operations without draining the
    // event queue. The bounded event ring drops oldest events but worker
    // completion and safety progress continue.
    let mut frame = frame;
    for _ in 0..3 {
        let id = client.submit_refresh(frame).expect("free completion");
        drive_to_idle(&mut worker, &waker, &time, exact);
        let completion = ready(client.wait_completion(id)).unwrap();
        let (_, outcome, returned) = completion.into_parts();
        assert_eq!(outcome, OperationOutcome::Ready);
        frame = returned.expect("frame returned");
    }
    assert!(client.dropped_events() >= 2);
    assert_eq!(client.status(), DisplayStatus::Idle);
}

#[test]
fn cancel_is_limited_to_queued_operations_and_returns_frame() {
    let event = Cell::new(None);
    let time = Rc::new(RefCell::new(TimeInner::default()));
    let controller = new_controller(MockOptical::new(&event), Bus::new(&event), &time);
    let shared = DisplayShared::new();
    let client = DisplayClient::new(&shared);
    let mut core = WorkerCore::new(controller, &shared);
    let clock = FakeClock {
        inner: time.clone(),
    };
    let mut wait = FakeWait {
        inner: time.clone(),
    };
    let mut worker = Box::pin(core.run(&mut wait, &clock));
    let (waker, _) = test_waker();

    let id = client.submit_refresh(framebuffer(0x55)).expect("accepted");
    assert_eq!(
        client.status(),
        DisplayStatus::Busy {
            id,
            phase: DisplayPhase::Queued,
        }
    );
    let frame = client.cancel(id).unwrap().expect("frame returned");
    assert!(frame.as_bytes().iter().all(|&byte| byte == 0x55));
    assert_eq!(
        client.try_next_event(),
        Some(DisplayEvent::Cancelled { id })
    );
    let completion = ready(client.wait_completion(id)).unwrap();
    assert_eq!(completion.outcome(), OperationOutcome::Cancelled);
    assert!(completion.frame().is_none());
    assert!(matches!(
        client.cancel(id),
        Err(AbortError::UnknownOperation)
    ));

    // Cancelled completion consumed; frame can be resubmitted and completed.
    let id2 = client.submit_refresh(frame).expect("accepted again");
    drive_to_idle(&mut worker, &waker, &time, exact);
    let completion = ready(client.wait_completion(id2)).unwrap();
    assert_eq!(completion.outcome(), OperationOutcome::Ready);

    // The queued-cancel branch is covered above; a completed id is rejected.
    assert!(matches!(
        client.cancel(id2),
        Err(AbortError::UnknownOperation)
    ));
}

#[test]
fn active_cancel_rejected_and_dropped_waiter_never_cancels_phases() {
    let event = Cell::new(None);
    let time = Rc::new(RefCell::new(TimeInner::default()));
    let controller = new_controller(MockOptical::new(&event), Bus::new(&event), &time);
    let shared = DisplayShared::new();
    let client = DisplayClient::new(&shared);
    let mut core = WorkerCore::new(controller, &shared);
    let clock = FakeClock {
        inner: time.clone(),
    };
    let mut wait = FakeWait {
        inner: time.clone(),
    };
    let mut worker = Box::pin(core.run(&mut wait, &clock));
    let (waker, _) = test_waker();

    let id = client.submit_refresh(framebuffer(0x55)).expect("accepted");
    // Drop a waiter before the worker accepts/starts the queued command.
    poll_waiter_once(client.wait_completion(id));

    let expected = [
        (WaitPhase::RampSettle, DisplayPhase::BiasRamp),
        (WaitPhase::BiasVerify, DisplayPhase::BiasRamp),
        (WaitPhase::ContainmentPanelGap, DisplayPhase::Shutdown),
        (WaitPhase::ContainmentVcomGap, DisplayPhase::Shutdown),
        (WaitPhase::DischargePoll, DisplayPhase::Shutdown),
        (WaitPhase::DischargeSettle, DisplayPhase::Shutdown),
        (WaitPhase::SleepGuard, DisplayPhase::Shutdown),
    ];
    for (wait_phase, display_phase) in expected {
        let request = loop {
            let request = next_wait(&mut worker, &waker, &time).expect("wait or completion");
            if request.phase == wait_phase {
                break request;
            }
            resume_wait(&time, exact(request));
        };
        assert_eq!(
            client.status(),
            DisplayStatus::Busy {
                id,
                phase: display_phase,
            }
        );
        assert!(matches!(
            client.cancel(id),
            Err(AbortError::UnsupportedPhase(phase)) if phase == display_phase
        ));
        poll_waiter_once(client.wait_completion(id));
        resume_wait(&time, exact(request));
    }
    // After the last wait the worker completes cleanup; next wait is None.
    assert!(next_wait(&mut worker, &waker, &time).is_none());
    let completion = ready(client.wait_completion(id)).unwrap();
    assert_eq!(completion.outcome(), OperationOutcome::Ready);
    assert!(completion.frame().is_some());
}

#[test]
fn overlapping_waiters_keep_independent_wakers_and_dropped_waiter_does_not_steal_wake() {
    let event = Cell::new(None);
    let optical = MockOptical::new(&event);
    let bus = Bus::new(&event);
    let time = Rc::new(RefCell::new(TimeInner::default()));
    let controller = new_controller(optical, bus, &time);
    let shared = DisplayShared::new();
    let client = DisplayClient::new(&shared);
    let mut core = WorkerCore::new(controller, &shared);
    let clock = FakeClock {
        inner: time.clone(),
    };
    let mut wait = FakeWait {
        inner: time.clone(),
    };
    let mut worker = Box::pin(core.run(&mut wait, &clock));
    let (waker, _) = test_waker();
    let (waker_a, wake_a) = test_waker();
    let (waker_b, wake_b) = test_waker();

    let id = client.submit_refresh(framebuffer(0x55)).expect("accepted");
    let mut waiter_a = Box::pin(client.wait_completion(id));
    let mut waiter_b = Box::pin(client.wait_completion(id));
    let mut cx_a = Context::from_waker(&waker_a);
    let mut cx_b = Context::from_waker(&waker_b);
    assert!(matches!(waiter_a.as_mut().poll(&mut cx_a), Poll::Pending));
    assert!(matches!(waiter_b.as_mut().poll(&mut cx_b), Poll::Pending));
    drop(waiter_b);
    drive_to_idle(&mut worker, &waker, &time, exact);
    assert!(wake_a.load(Ordering::Relaxed) > 0);
    assert_eq!(wake_b.load(Ordering::Relaxed), 0);
    let completion = match waiter_a.as_mut().poll(&mut cx_a) {
        Poll::Ready(result) => result.unwrap(),
        Poll::Pending => panic!("surviving waiter must be notified"),
    };
    assert_eq!(completion.outcome(), OperationOutcome::Ready);

    // Fifth concurrent waiter saturates explicitly instead of hanging.
    let id = client.submit_refresh(framebuffer(0xaa)).expect("accepted");
    let mut waiters = Vec::new();
    let (slot_waker, _) = test_waker();
    let mut slot_cx = Context::from_waker(&slot_waker);
    for _ in 0..super::shared::MAX_CONCURRENT_WAITERS {
        let mut waiter = Box::pin(client.wait_completion(id));
        assert!(matches!(waiter.as_mut().poll(&mut slot_cx), Poll::Pending));
        waiters.push(waiter);
    }
    let (extra_waker, _) = test_waker();
    let mut extra = Box::pin(client.wait_completion(id));
    let mut extra_cx = Context::from_waker(&extra_waker);
    assert!(matches!(
        extra.as_mut().poll(&mut extra_cx),
        Poll::Ready(Err(WaitError::TooManyWaiters))
    ));
}

#[test]
fn waiter_dropped_after_completion_is_late_serviceable() {
    let event = Cell::new(None);
    let time = Rc::new(RefCell::new(TimeInner::default()));
    let controller = new_controller(MockOptical::new(&event), Bus::new(&event), &time);
    let shared = DisplayShared::new();
    let client = DisplayClient::new(&shared);
    let mut core = WorkerCore::new(controller, &shared);
    let clock = FakeClock {
        inner: time.clone(),
    };
    let mut wait = FakeWait {
        inner: time.clone(),
    };
    let mut worker = Box::pin(core.run(&mut wait, &clock));
    let (waker, _) = test_waker();

    let id = client.submit_refresh(framebuffer(0x55)).expect("accepted");
    drive_to_idle(&mut worker, &waker, &time, exact);
    // No waiter at all while scan/cleanup ran. Late waiter still observes
    // the retained completion and frame; no event drain was needed.
    let completion = client.try_take_completion(id).expect("retained completion");
    assert_eq!(completion.outcome(), OperationOutcome::Ready);
    assert!(completion.frame().is_some());
    assert!(matches!(
        ready(client.wait_completion(id)),
        Err(WaitError::Expired)
    ));
}

#[test]
fn late_discharge_wait_faults_closed_and_completes_cleanup() {
    let event = Cell::new(None);
    let time = Rc::new(RefCell::new(TimeInner::default()));
    let controller = new_controller(MockOptical::new(&event), Bus::new(&event), &time);
    let shared = DisplayShared::new();
    let client = DisplayClient::new(&shared);
    let mut core = WorkerCore::new(controller, &shared);
    let clock = FakeClock {
        inner: time.clone(),
    };
    let mut wait = FakeWait {
        inner: time.clone(),
    };
    let mut worker = Box::pin(core.run(&mut wait, &clock));
    let (waker, _) = test_waker();

    let id = client.submit_refresh(framebuffer(0x55)).expect("accepted");
    drive_to_idle(&mut worker, &waker, &time, |request| {
        if request.phase == WaitPhase::DischargePoll {
            u64::from(request.milliseconds) * 1_000 + 2_500_000
        } else {
            exact(request)
        }
    });
    let completion = ready(client.wait_completion(id)).unwrap();
    assert_eq!(
        completion.outcome(),
        OperationOutcome::Fault {
            containment_verified: false
        }
    );
    assert!(completion.frame().is_some());
    let report = completion
        .diagnostic_report()
        .expect("timeout report retained");
    assert!(report.as_str().contains("Timeout"), "{report}");
    let _truncated = report.is_truncated();
    assert_eq!(
        client.status(),
        DisplayStatus::Faulted {
            containment_verified: false
        }
    );
    assert_eq!(
        client.try_next_event(),
        Some(DisplayEvent::ScanComplete { id })
    );
    assert_eq!(
        client.try_next_event(),
        Some(DisplayEvent::Fault {
            id,
            containment_verified: false
        })
    );
    assert_eq!(client.try_next_event(), None);
    let rejected = client.submit_refresh(framebuffer(0xaa)).unwrap_err();
    assert_eq!(rejected.reason(), super::RequestErrorReason::Faulted);
}

#[test]
fn fault_cleanup_runs_without_consumer_and_explicit_recovery_is_contained() {
    let event = Cell::new(None);
    let fail_read = Cell::new(false);
    let time = Rc::new(RefCell::new(TimeInner::default()));
    let mut bus = Bus::new(&event);
    bus.fail_read_when(&fail_read);
    let mut optical = MockOptical::new(&event);
    optical.fail = Some(Fail::Rows);
    let controller = new_controller(optical, bus, &time);
    let shared = DisplayShared::new();
    let client = DisplayClient::new(&shared);
    let mut core = WorkerCore::new(controller, &shared);
    let clock = FakeClock {
        inner: time.clone(),
    };
    let mut wait = FakeWait {
        inner: time.clone(),
    };
    let mut worker = Box::pin(core.run(&mut wait, &clock));
    let (waker, _) = test_waker();

    let id = client.submit_refresh(framebuffer(0x55)).expect("accepted");
    let mut set_fail = false;
    drive_to_idle(&mut worker, &waker, &time, |request| {
        if request.phase == WaitPhase::ContainmentPanelGap && !set_fail {
            fail_read.set(true);
            set_fail = true;
        }
        exact(request)
    });
    // No waiter existed; cleanup nevertheless ran to Fault with unverified
    // containment and retained the frame in the completion slot.
    let completion = ready(client.wait_completion(id)).unwrap();
    assert_eq!(
        completion.outcome(),
        OperationOutcome::Fault {
            containment_verified: false
        }
    );
    let report = completion
        .diagnostic_report()
        .expect("fault report retained");
    assert!(report.as_str().contains("Cleanup"));
    let (_, _, frame) = completion.into_parts();
    let mut frame = frame.expect("frame returned on fault");
    assert_eq!(
        client.status(),
        DisplayStatus::Faulted {
            containment_verified: false
        }
    );
    let rejected = client.submit_refresh(frame).unwrap_err();
    assert_eq!(rejected.reason(), super::RequestErrorReason::Faulted);
    frame = rejected.into_frame();

    // Recovery is only accepted while Faulted and needs a free completion.
    fail_read.set(false);
    let recover_id = client.submit_recover().expect("faulted recover");
    drive_to_idle(&mut worker, &waker, &time, exact);
    let completion = ready(client.wait_completion(recover_id)).unwrap();
    assert_eq!(
        completion.outcome(),
        OperationOutcome::Recovered {
            containment_verified: true
        }
    );
    assert!(completion.frame().is_none());
    assert!(completion.diagnostic_report().is_some());
    assert_eq!(
        client.status(),
        DisplayStatus::Faulted {
            containment_verified: true
        }
    );
    // A later failed recovery must replace stale containment evidence while
    // keeping the fault latch sticky.
    fail_read.set(true);
    let recover2 = client.submit_recover().expect("fault latch remains");
    drive_to_idle(&mut worker, &waker, &time, exact);
    let completion = ready(client.wait_completion(recover2)).unwrap();
    assert_eq!(
        completion.outcome(),
        OperationOutcome::Recovered {
            containment_verified: false
        }
    );
    assert!(completion.diagnostic_report().is_some());
    assert_eq!(
        client.status(),
        DisplayStatus::Faulted {
            containment_verified: false
        }
    );
    // Failure remains latched: no automatic rearm or refresh acceptance.
    let rejected = client.submit_refresh(frame).unwrap_err();
    assert_eq!(rejected.reason(), super::RequestErrorReason::Faulted);
}

#[test]
fn phase_is_visible_during_synchronous_scan() {
    struct ObservingClock<'a> {
        clock: FakeClock,
        client: DisplayClient<'a>,
        observed_scan: Cell<bool>,
    }

    impl DisplayClock for ObservingClock<'_> {
        fn now_ms(&self) -> u64 {
            if matches!(
                self.client.status(),
                DisplayStatus::Busy {
                    phase: DisplayPhase::Scan,
                    ..
                }
            ) {
                self.observed_scan.set(true);
            }
            self.clock.now_ms()
        }

        fn now_us(&self) -> u64 {
            self.clock.now_us()
        }
    }

    let event = Cell::new(None);
    let time = Rc::new(RefCell::new(TimeInner::default()));
    let controller = new_controller(MockOptical::new(&event), Bus::new(&event), &time);
    let shared = DisplayShared::new();
    let client = DisplayClient::new(&shared);
    let clock = ObservingClock {
        clock: FakeClock {
            inner: time.clone(),
        },
        client: DisplayClient::new(&shared),
        observed_scan: Cell::new(false),
    };
    let mut core = WorkerCore::new(controller, &shared);
    let mut wait = FakeWait {
        inner: time.clone(),
    };
    let mut worker = Box::pin(core.run(&mut wait, &clock));
    let (waker, _) = test_waker();
    let id = client.submit_refresh(framebuffer(0x55)).unwrap();
    drive_to_idle(&mut worker, &waker, &time, exact);
    assert!(clock.observed_scan.get());
    assert_eq!(
        ready(client.wait_completion(id)).unwrap().outcome(),
        OperationOutcome::Ready
    );
}

#[test]
fn polling_worker_executes_real_lifecycle_while_other_thread_renders() {
    use super::OperationId;
    use std::{sync::mpsc, thread, time::Duration};

    // The real WorkerCore runs its real RefreshMachine against the existing
    // mock bus/scan. Pause at the first scan-time clock read, not before
    // command acceptance or after completion, to deterministically exercise
    // concurrent client activity during synchronous scan.
    struct ScanBarrierClock<'a> {
        clock: FakeClock,
        client: DisplayClient<'a>,
        last: Cell<Option<OperationId>>,
        entered: mpsc::Sender<OperationId>,
        proceed: mpsc::Receiver<()>,
    }

    impl DisplayClock for ScanBarrierClock<'_> {
        fn now_ms(&self) -> u64 {
            if let DisplayStatus::Busy {
                id,
                phase: DisplayPhase::Scan,
            } = self.client.status()
                && self.last.get() != Some(id)
            {
                self.last.set(Some(id));
                self.entered.send(id).unwrap();
                self.proceed.recv_timeout(Duration::from_secs(5)).unwrap();
            }
            self.clock.now_ms()
        }

        fn now_us(&self) -> u64 {
            self.clock.now_us()
        }
    }

    for fail_scan in [false, true] {
        let shared = DisplayShared::new_polling();
        let client = DisplayClient::new(&shared);
        let (start, started) = mpsc::channel::<()>();
        let (entered, scan) = mpsc::channel::<OperationId>();
        let (proceed, release) = mpsc::channel::<()>();
        let (finished, finish) = mpsc::channel::<()>();
        let timeout = Duration::from_secs(5);
        let rounds = if fail_scan { 1 } else { 2 };

        thread::scope(|scope| {
            let shared = &shared;
            scope.spawn(move || {
                let event = Cell::new(None);
                let time = Rc::new(RefCell::new(TimeInner::default()));
                let mut optical = MockOptical::new(&event);
                if fail_scan {
                    optical.fail = Some(Fail::Rows);
                }
                let controller = new_controller(optical, Bus::new(&event), &time);
                let clock = ScanBarrierClock {
                    clock: FakeClock {
                        inner: time.clone(),
                    },
                    client: DisplayClient::new(shared),
                    last: Cell::new(None),
                    entered,
                    proceed: release,
                };
                let mut core = WorkerCore::new(controller, shared);
                let mut wait = FakeWait {
                    inner: time.clone(),
                };
                let mut worker = Box::pin(core.run(&mut wait, &clock));
                poll_worker_once(&mut worker, Waker::noop());
                for _ in 0..rounds {
                    started.recv_timeout(timeout).unwrap();
                    drive_to_idle(&mut worker, Waker::noop(), &time, exact);
                    finished.send(()).unwrap();
                }
            });

            let mut first = framebuffer(0x55);
            let mut second = framebuffer(0xaa);
            for round in 0..rounds {
                let value = 0x55 + round as u8;
                first.as_bytes_mut().fill(value);
                let address = first.as_bytes().as_ptr() as usize;
                let id = client.submit_refresh(first).unwrap();
                start.send(()).unwrap();
                assert_eq!(scan.recv_timeout(timeout).unwrap(), id);
                assert!(matches!(
                    client.cancel(id),
                    Err(AbortError::UnsupportedPhase(DisplayPhase::Scan))
                ));
                assert!(client.try_take_completion(id).is_none());
                second.as_bytes_mut().fill(!value);
                let rejected = client.submit_refresh(second).unwrap_err();
                assert_eq!(rejected.reason(), super::RequestErrorReason::Busy);
                second = rejected.into_frame();
                release.send(()).unwrap();
                finish.recv_timeout(timeout).unwrap();

                let completion = client.try_take_completion(id).unwrap();
                if fail_scan {
                    assert!(matches!(
                        completion.outcome(),
                        OperationOutcome::Fault { .. }
                    ));
                    assert!(completion.diagnostic_report().is_some());
                    assert!(matches!(client.status(), DisplayStatus::Faulted { .. }));
                } else {
                    assert_eq!(completion.outcome(), OperationOutcome::Ready);
                    let summary = completion.summary().unwrap();
                    assert_eq!(summary.frames, 58);
                    assert_eq!(summary.blocks, 319);
                    assert_eq!(client.status(), DisplayStatus::Idle);
                }
                first = completion.into_parts().2.unwrap();
                assert_eq!(first.as_bytes().as_ptr() as usize, address);
                assert!(first.as_bytes().iter().all(|&byte| byte == value));
                assert!(second.as_bytes().iter().all(|&byte| byte == !value));
                core::mem::swap(&mut first, &mut second);
            }
        });
    }
}
