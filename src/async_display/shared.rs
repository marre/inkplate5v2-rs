// SPDX-License-Identifier: Apache-2.0

//! Runtime-independent bounded shared state for the async display API.

#![allow(unsafe_code)]

use core::{
    cell::UnsafeCell,
    future::{Future, poll_fn},
    ops::{Deref, DerefMut},
    pin::Pin,
    sync::atomic::{AtomicBool, AtomicU32, Ordering},
    task::{Context, Poll, Waker},
};

use crate::Framebuffer;

pub const EVENT_CAPACITY: usize = 4;
pub const MAX_CONCURRENT_WAITERS: usize = 4;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct OperationId(u32);

impl OperationId {
    pub const fn get(self) -> u32 {
        self.0
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum DisplayPhase {
    Queued = 0,
    PowerUp = 1,
    BiasRamp = 2,
    Scan = 3,
    ScanComplete = 4,
    Shutdown = 5,
    FaultCleanup = 6,
    Recover = 7,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DisplayStatus {
    Idle,
    Busy {
        id: OperationId,
        phase: DisplayPhase,
    },
    Faulted {
        containment_verified: bool,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OperationOutcome {
    Ready,
    Fault { containment_verified: bool },
    Cancelled,
    Recovered { containment_verified: bool },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DisplayEvent {
    ScanComplete {
        id: OperationId,
    },
    Ready {
        id: OperationId,
    },
    Fault {
        id: OperationId,
        containment_verified: bool,
    },
    Cancelled {
        id: OperationId,
    },
    Recovered {
        id: OperationId,
        containment_verified: bool,
    },
}

pub enum RefreshRequestError {
    Busy(Framebuffer<'static>),
    Faulted(Framebuffer<'static>),
}

impl core::fmt::Debug for RefreshRequestError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_tuple("RefreshRequestError")
            .field(&self.reason())
            .finish()
    }
}

impl RefreshRequestError {
    pub fn reason(&self) -> RequestErrorReason {
        match self {
            Self::Busy(_) => RequestErrorReason::Busy,
            Self::Faulted(_) => RequestErrorReason::Faulted,
        }
    }

    pub fn into_frame(self) -> Framebuffer<'static> {
        match self {
            Self::Busy(frame) | Self::Faulted(frame) => frame,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RequestErrorReason {
    Busy,
    Faulted,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RecoverRequestError {
    Busy,
    NotFaulted,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AbortError {
    UnknownOperation,
    AlreadyCompleted,
    UnsupportedPhase(DisplayPhase),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WaitError {
    Expired,
    TooManyWaiters,
    /// This shared instance uses polling, not executor notifications.
    PollingOnly,
}

pub const FAILURE_REPORT_CAPACITY: usize = 2048;

/// Bounded allocation-free diagnostic text captured from a terminal failure
/// or recovery cleanup report. Content is truncated at a UTF-8 boundary and
/// `is_truncated()` reports whether any detail was discarded.
#[derive(Clone, Copy)]
pub struct FailureReport {
    bytes: [u8; FAILURE_REPORT_CAPACITY],
    len: usize,
    truncated: bool,
}

impl FailureReport {
    pub(crate) fn capture<T: core::fmt::Debug>(value: &T) -> Self {
        use core::fmt::Write;
        struct Writer<'a> {
            bytes: &'a mut [u8],
            len: &'a mut usize,
            truncated: &'a mut bool,
        }
        impl Write for Writer<'_> {
            fn write_str(&mut self, value: &str) -> core::fmt::Result {
                for character in value.chars() {
                    let mut encoded = [0u8; 4];
                    let bytes = character.encode_utf8(&mut encoded).as_bytes();
                    if *self.len + bytes.len() > self.bytes.len() {
                        *self.truncated = true;
                        return Err(core::fmt::Error);
                    }
                    self.bytes[*self.len..*self.len + bytes.len()].copy_from_slice(bytes);
                    *self.len += bytes.len();
                }
                Ok(())
            }
        }
        let mut report = Self {
            bytes: [0; FAILURE_REPORT_CAPACITY],
            len: 0,
            truncated: false,
        };
        {
            let mut writer = Writer {
                bytes: &mut report.bytes,
                len: &mut report.len,
                truncated: &mut report.truncated,
            };
            let _ = write!(&mut writer, "{value:?}");
        }
        report
    }

    pub fn as_str(&self) -> &str {
        core::str::from_utf8(&self.bytes[..self.len]).unwrap_or("")
    }

    pub fn is_truncated(&self) -> bool {
        self.truncated
    }
}

impl core::fmt::Display for FailureReport {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl core::fmt::Debug for FailureReport {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("FailureReport")
            .field("text", &self.as_str())
            .field("truncated", &self.truncated)
            .finish()
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct RefreshSummary {
    pub total_us: u64,
    pub power_up_us: u64,
    pub scan_us: u64,
    pub shutdown_us: u64,
    pub cycle_elapsed_us: u64,
    pub frames: usize,
    pub blocks: usize,
    pub max_refill_us: u64,
    pub max_late_us: u64,
    pub min_margin_us: u64,
    pub max_handoff_us: u64,
    pub transactions_total: u32,
    pub transactions_power_up: u32,
    pub transactions_arm: u32,
    pub transactions_arm_us: u64,
    pub transactions_setup: u32,
    pub transactions_spv: u32,
    pub transactions_rows: u32,
    pub transactions_settle: u32,
    pub transactions_rail_after: u32,
    pub transactions_disarm: u32,
    pub transactions_disarm_us: u64,
    pub transactions_shutdown: u32,
}

pub struct Completion {
    id: OperationId,
    outcome: OperationOutcome,
    frame: Option<Framebuffer<'static>>,
    summary: Option<RefreshSummary>,
    diagnostic_report: Option<FailureReport>,
}

impl Completion {
    pub fn id(&self) -> OperationId {
        self.id
    }

    pub fn outcome(&self) -> OperationOutcome {
        self.outcome
    }

    pub fn frame(&self) -> Option<&Framebuffer<'static>> {
        self.frame.as_ref()
    }

    pub fn summary(&self) -> Option<RefreshSummary> {
        self.summary
    }

    pub fn diagnostic_report(&self) -> Option<FailureReport> {
        self.diagnostic_report
    }

    pub fn into_parts(self) -> (OperationId, OperationOutcome, Option<Framebuffer<'static>>) {
        (self.id, self.outcome, self.frame)
    }
}

impl core::fmt::Debug for Completion {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Completion")
            .field("id", &self.id)
            .field("outcome", &self.outcome)
            .field("frame", &self.frame.is_some())
            .field("summary", &self.summary)
            .field("diagnostic_report", &self.diagnostic_report)
            .finish()
    }
}

pub(super) enum Command {
    Refresh {
        id: OperationId,
        frame: Framebuffer<'static>,
    },
    Recover {
        id: OperationId,
    },
}

impl Command {
    pub(super) fn id(&self) -> OperationId {
        match self {
            Self::Refresh { id, .. } | Self::Recover { id } => *id,
        }
    }
}

struct WakeSet {
    worker: Option<Waker>,
    completions: [Option<Waker>; MAX_CONCURRENT_WAITERS],
    events: [Option<Waker>; MAX_CONCURRENT_WAITERS],
}

impl WakeSet {
    const fn none() -> Self {
        Self {
            worker: None,
            completions: [const { None }; MAX_CONCURRENT_WAITERS],
            events: [const { None }; MAX_CONCURRENT_WAITERS],
        }
    }

    fn wake(self) {
        if let Some(waker) = self.worker {
            waker.wake();
        }
        for waker in self.completions.into_iter().flatten() {
            waker.wake();
        }
        for waker in self.events.into_iter().flatten() {
            waker.wake();
        }
    }
}

#[derive(Clone, Copy)]
struct WaiterHandle {
    slot: usize,
    token: u32,
}

struct WaitSlot {
    token: Option<u32>,
    waker: Option<Waker>,
}

struct WaitRegistry {
    slots: [WaitSlot; MAX_CONCURRENT_WAITERS],
    next_token: u32,
}

impl WaitRegistry {
    const fn new() -> Self {
        Self {
            slots: [const {
                WaitSlot {
                    token: None,
                    waker: None,
                }
            }; MAX_CONCURRENT_WAITERS],
            next_token: 0,
        }
    }

    fn register(&mut self, waker: &mut Option<Waker>) -> Option<WaiterHandle> {
        let slot = self.slots.iter().position(|slot| slot.token.is_none())?;
        self.next_token = self.next_token.wrapping_add(1);
        if self.next_token == 0 {
            self.next_token = 1;
        }
        let token = self.next_token;
        self.slots[slot].token = Some(token);
        core::mem::swap(&mut self.slots[slot].waker, waker);
        Some(WaiterHandle { slot, token })
    }

    fn refresh(&mut self, handle: WaiterHandle, waker: &mut Option<Waker>) -> bool {
        let Some(slot) = self.slots.get_mut(handle.slot) else {
            return false;
        };
        if slot.token != Some(handle.token) {
            return false;
        }
        core::mem::swap(&mut slot.waker, waker);
        true
    }

    fn unregister(&mut self, handle: WaiterHandle) -> Option<Waker> {
        if let Some(slot) = self.slots.get_mut(handle.slot)
            && slot.token == Some(handle.token)
        {
            slot.token = None;
            return slot.waker.take();
        }
        None
    }

    fn take_wakers(&mut self) -> [Option<Waker>; MAX_CONCURRENT_WAITERS] {
        let mut wakers = [const { None }; MAX_CONCURRENT_WAITERS];
        for (slot, waker) in self.slots.iter_mut().zip(wakers.iter_mut()) {
            *waker = slot.waker.take();
        }
        wakers
    }
}

struct SharedState {
    command: Option<Command>,
    completion: Option<Completion>,
    events: [Option<DisplayEvent>; EVENT_CAPACITY],
    event_head: usize,
    event_len: usize,
    next_id: u32,
    active: Option<OperationId>,
    sticky_fault: Option<bool>,
    worker_waker: Option<Waker>,
    completion_waiters: WaitRegistry,
    event_waiters: WaitRegistry,
    dropped_events: u32,
    busy_rejects: u32,
}

impl SharedState {
    const fn new() -> Self {
        Self {
            command: None,
            completion: None,
            events: [None; EVENT_CAPACITY],
            event_head: 0,
            event_len: 0,
            next_id: 0,
            active: None,
            sticky_fault: None,
            worker_waker: None,
            completion_waiters: WaitRegistry::new(),
            event_waiters: WaitRegistry::new(),
            dropped_events: 0,
            busy_rejects: 0,
        }
    }

    fn occupied(&self) -> bool {
        self.command.is_some() || self.active.is_some() || self.completion.is_some()
    }

    fn allocate_id(&mut self) -> OperationId {
        self.next_id = self.next_id.wrapping_add(1);
        if self.next_id == 0 {
            self.next_id = 1;
        }
        OperationId(self.next_id)
    }

    fn push_event(&mut self, event: DisplayEvent) {
        if self.event_len == EVENT_CAPACITY {
            self.event_head = (self.event_head + 1) % EVENT_CAPACITY;
            self.event_len -= 1;
            self.dropped_events = self.dropped_events.saturating_add(1);
        }
        let index = (self.event_head + self.event_len) % EVENT_CAPACITY;
        self.events[index] = Some(event);
        self.event_len += 1;
    }

    fn pop_event(&mut self) -> Option<DisplayEvent> {
        if self.event_len == 0 {
            return None;
        }
        let event = self.events[self.event_head].take();
        self.event_head = (self.event_head + 1) % EVENT_CAPACITY;
        self.event_len -= 1;
        event
    }

    fn pending_id(&self, id: OperationId) -> bool {
        self.command.as_ref().is_some_and(|cmd| cmd.id() == id) || self.active == Some(id)
    }
}

/// Short-held spin lock. The lock is never held across a wait point, bus
/// transaction or user callback, and no interrupt handler accesses it.
struct SpinLock<T> {
    locked: AtomicBool,
    value: UnsafeCell<T>,
}

// SAFETY: access to `value` is serialized by `locked`, which is acquired with
// Acquire and released with Release. `T: Send` makes the protected value
// sound to share between threads; no references escape the guard.
unsafe impl<T: Send> Sync for SpinLock<T> {}

impl<T> SpinLock<T> {
    const fn new(value: T) -> Self {
        Self {
            locked: AtomicBool::new(false),
            value: UnsafeCell::new(value),
        }
    }

    fn try_lock(&self) -> Option<SpinGuard<'_, T>> {
        self.locked
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .ok()
            .map(|_| SpinGuard { lock: self })
    }

    fn lock(&self) -> SpinGuard<'_, T> {
        while self
            .locked
            .compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            core::hint::spin_loop();
        }
        SpinGuard { lock: self }
    }
}

struct SpinGuard<'a, T> {
    lock: &'a SpinLock<T>,
}

impl<T> Deref for SpinGuard<'_, T> {
    type Target = T;

    fn deref(&self) -> &T {
        // SAFETY: the guard holds the lock exclusively.
        unsafe { &*self.lock.value.get() }
    }
}

impl<T> DerefMut for SpinGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        // SAFETY: the guard holds the lock exclusively.
        unsafe { &mut *self.lock.value.get() }
    }
}

impl<T> Drop for SpinGuard<'_, T> {
    fn drop(&mut self) {
        self.lock.locked.store(false, Ordering::Release);
    }
}

/// Bounded single-operation command/completion and event storage.
///
/// A caller can have at most one operation queued, active or awaiting
/// completion consumption; new requests receive explicit Busy backpressure
/// and return their framebuffer. The event ring has `EVENT_CAPACITY` entries;
/// when full, the oldest event is dropped (with a counter), never blocking
/// worker progress. Terminal completions and returned frames stay in the
/// completion slot until consumed by a waiter or `take_completion`, so a late
/// consumer still observes the result and no accepted operation can lose its
/// frame.
pub struct DisplayShared {
    inner: SpinLock<SharedState>,
    // Only the exclusive worker publishes phase. Keeping this separate
    // avoids a peer-held lock or executor callback at scan boundaries.
    active_phase: AtomicU32,
    polling_only: bool,
}

impl DisplayShared {
    pub const fn new() -> Self {
        Self::with_polling(false)
    }

    /// Construct storage for a manually polled owner and clients.
    ///
    /// Neither the worker nor clients register executor wakers in this
    /// mode. Poll the worker regularly, and use `try_take_completion`,
    /// `try_next_event` and `status` on clients. Awaiting a completion or
    /// event future returns `WaitError::PollingOnly` without consuming it.
    /// This avoids calling another core's scheduler through a waker.
    /// It does not qualify multicore memory, scheduling or hardware timing.
    pub const fn new_polling() -> Self {
        Self::with_polling(true)
    }

    const fn with_polling(polling_only: bool) -> Self {
        Self {
            inner: SpinLock::new(SharedState::new()),
            active_phase: AtomicU32::new(DisplayPhase::Queued as u32),
            polling_only,
        }
    }

    fn wake_all(&self, wakers: WakeSet) {
        wakers.wake();
    }

    fn take_wake(&self, state: &mut SharedState) -> WakeSet {
        WakeSet {
            worker: state.worker_waker.take(),
            completions: state.completion_waiters.take_wakers(),
            events: state.event_waiters.take_wakers(),
        }
    }

    pub(super) fn take_command(&self) -> Option<Command> {
        let mut state = self.inner.lock();
        let command = state.command.take()?;
        let phase = match command {
            Command::Refresh { .. } => DisplayPhase::PowerUp,
            Command::Recover { .. } => DisplayPhase::Recover,
        };
        self.update_phase(phase);
        state.active = Some(command.id());
        Some(command)
    }

    pub(super) fn update_phase(&self, phase: DisplayPhase) {
        // Sole writer: the worker after taking a command. No lock, waker
        // or external memory access at a synchronous scan phase boundary.
        self.active_phase.store(phase as u32, Ordering::Release);
    }

    fn phase(&self) -> DisplayPhase {
        match self.active_phase.load(Ordering::Acquire) {
            0 => DisplayPhase::Queued,
            1 => DisplayPhase::PowerUp,
            2 => DisplayPhase::BiasRamp,
            3 => DisplayPhase::Scan,
            4 => DisplayPhase::ScanComplete,
            5 => DisplayPhase::Shutdown,
            6 => DisplayPhase::FaultCleanup,
            7 => DisplayPhase::Recover,
            // Only update_phase stores to the atomic, using the enum above.
            _ => unreachable!("invalid internal display phase"),
        }
    }

    /// A peer holding the state lock must not delay the owner's cleanup.
    /// On contention, the caller retains this event until terminal publication.
    pub(super) fn publish_scan_complete(&self, id: OperationId) -> bool {
        let wake = {
            let Some(mut state) = self.inner.try_lock() else {
                return false;
            };
            state.push_event(DisplayEvent::ScanComplete { id });
            WakeSet {
                worker: None,
                completions: [const { None }; MAX_CONCURRENT_WAITERS],
                events: state.event_waiters.take_wakers(),
            }
        };
        self.wake_all(wake);
        true
    }

    pub(super) fn finish_refresh(
        &self,
        id: OperationId,
        outcome: OperationOutcome,
        frame: Framebuffer<'static>,
        summary: Option<RefreshSummary>,
        diagnostic_report: Option<FailureReport>,
        scan_complete_deferred: bool,
    ) {
        let wake = {
            let mut state = self.inner.lock();
            state.active = None;
            if scan_complete_deferred {
                state.push_event(DisplayEvent::ScanComplete { id });
            }
            let event = match outcome {
                OperationOutcome::Ready => DisplayEvent::Ready { id },
                OperationOutcome::Fault {
                    containment_verified,
                } => {
                    state.sticky_fault = Some(containment_verified);
                    DisplayEvent::Fault {
                        id,
                        containment_verified,
                    }
                }
                OperationOutcome::Cancelled | OperationOutcome::Recovered { .. } => {
                    DisplayEvent::Ready { id }
                }
            };
            state.push_event(event);
            state.completion = Some(Completion {
                id,
                outcome,
                frame: Some(frame),
                summary,
                diagnostic_report,
            });
            self.take_wake(&mut state)
        };
        self.wake_all(wake);
    }

    pub(super) fn finish_recover(
        &self,
        id: OperationId,
        containment_verified: bool,
        diagnostic_report: FailureReport,
    ) {
        let wake = {
            let mut state = self.inner.lock();
            state.active = None;
            state.sticky_fault = Some(containment_verified);
            state.push_event(DisplayEvent::Recovered {
                id,
                containment_verified,
            });
            state.completion = Some(Completion {
                id,
                outcome: OperationOutcome::Recovered {
                    containment_verified,
                },
                frame: None,
                summary: None,
                diagnostic_report: Some(diagnostic_report),
            });
            self.take_wake(&mut state)
        };
        self.wake_all(wake);
    }

    fn poll_work(&self, waker: &Waker) -> Poll<()> {
        // Clone before locking; the swapped-out waker drops after the guard.
        let mut replacement = (!self.polling_only).then(|| waker.clone());
        let mut state = self.inner.lock();
        if state.command.is_some() {
            Poll::Ready(())
        } else {
            core::mem::swap(&mut state.worker_waker, &mut replacement);
            Poll::Pending
        }
    }

    pub(super) async fn wait_for_work(&self) {
        poll_fn(|cx| self.poll_work(cx.waker())).await;
    }

    fn poll_completion(
        &self,
        id: OperationId,
        registration: &mut Option<WaiterHandle>,
        waker: &Waker,
    ) -> Poll<Result<Completion, WaitError>> {
        if self.polling_only {
            return Poll::Ready(Err(WaitError::PollingOnly));
        }
        let mut replacement = Some(waker.clone());
        let mut state = self.inner.lock();
        if state.completion.as_ref().is_some_and(|c| c.id == id) {
            let retired = registration
                .take()
                .and_then(|handle| state.completion_waiters.unregister(handle));
            let completion = state.completion.take();
            drop(state);
            drop(retired);
            return Poll::Ready(match completion {
                Some(completion) => Ok(completion),
                None => Err(WaitError::Expired),
            });
        }
        if state.pending_id(id) {
            let registered = match *registration {
                Some(handle) => state.completion_waiters.refresh(handle, &mut replacement),
                None => match state.completion_waiters.register(&mut replacement) {
                    Some(handle) => {
                        *registration = Some(handle);
                        true
                    }
                    None => return Poll::Ready(Err(WaitError::TooManyWaiters)),
                },
            };
            if !registered {
                return Poll::Ready(Err(WaitError::TooManyWaiters));
            }
            Poll::Pending
        } else {
            let retired = registration
                .take()
                .and_then(|handle| state.completion_waiters.unregister(handle));
            drop(state);
            drop(retired);
            Poll::Ready(Err(WaitError::Expired))
        }
    }

    fn poll_event(
        &self,
        registration: &mut Option<WaiterHandle>,
        waker: &Waker,
    ) -> Poll<Result<DisplayEvent, WaitError>> {
        if self.polling_only {
            return Poll::Ready(Err(WaitError::PollingOnly));
        }
        let mut replacement = Some(waker.clone());
        let mut state = self.inner.lock();
        if let Some(event) = state.pop_event() {
            let retired = registration
                .take()
                .and_then(|handle| state.event_waiters.unregister(handle));
            drop(state);
            drop(retired);
            return Poll::Ready(Ok(event));
        }
        let registered = match *registration {
            Some(handle) => state.event_waiters.refresh(handle, &mut replacement),
            None => match state.event_waiters.register(&mut replacement) {
                Some(handle) => {
                    *registration = Some(handle);
                    true
                }
                None => return Poll::Ready(Err(WaitError::TooManyWaiters)),
            },
        };
        if !registered {
            return Poll::Ready(Err(WaitError::TooManyWaiters));
        }
        Poll::Pending
    }

    fn unregister_completion(&self, handle: WaiterHandle) {
        let retired = self.inner.lock().completion_waiters.unregister(handle);
        drop(retired);
    }

    fn unregister_event(&self, handle: WaiterHandle) {
        let retired = self.inner.lock().event_waiters.unregister(handle);
        drop(retired);
    }
}

impl Default for DisplayShared {
    fn default() -> Self {
        Self::new()
    }
}

/// Client handle for submitting, cancelling and observing operations.
/// Does not own hardware; dropping it never cancels an accepted operation.
pub struct DisplayClient<'s> {
    shared: &'s DisplayShared,
}

impl<'s> DisplayClient<'s> {
    pub fn new(shared: &'s DisplayShared) -> Self {
        Self { shared }
    }

    pub fn submit_refresh(
        &self,
        frame: Framebuffer<'static>,
    ) -> Result<OperationId, RefreshRequestError> {
        let (result, wake) = {
            let mut state = self.shared.inner.lock();
            if state.sticky_fault.is_some() {
                (Err(RefreshRequestError::Faulted(frame)), WakeSet::none())
            } else if state.occupied() {
                state.busy_rejects = state.busy_rejects.saturating_add(1);
                (Err(RefreshRequestError::Busy(frame)), WakeSet::none())
            } else {
                let id = state.allocate_id();
                state.command = Some(Command::Refresh { id, frame });
                let wake = WakeSet {
                    worker: state.worker_waker.take(),
                    ..WakeSet::none()
                };
                (Ok(id), wake)
            }
        };
        self.shared.wake_all(wake);
        result
    }

    pub fn submit_recover(&self) -> Result<OperationId, RecoverRequestError> {
        let (result, wake) = {
            let mut state = self.shared.inner.lock();
            if state.sticky_fault.is_none() {
                (Err(RecoverRequestError::NotFaulted), WakeSet::none())
            } else if state.occupied() {
                state.busy_rejects = state.busy_rejects.saturating_add(1);
                (Err(RecoverRequestError::Busy), WakeSet::none())
            } else {
                let id = state.allocate_id();
                state.command = Some(Command::Recover { id });
                let wake = WakeSet {
                    worker: state.worker_waker.take(),
                    ..WakeSet::none()
                };
                (Ok(id), wake)
            }
        };
        self.shared.wake_all(wake);
        result
    }

    pub fn cancel(&self, id: OperationId) -> Result<Option<Framebuffer<'static>>, AbortError> {
        let (result, wake) = {
            let mut state = self.shared.inner.lock();
            if state.completion.as_ref().is_some_and(|c| c.id == id) {
                (Err(AbortError::AlreadyCompleted), WakeSet::none())
            } else if let Some(active) = state.active {
                if active == id {
                    (
                        Err(AbortError::UnsupportedPhase(self.shared.phase())),
                        WakeSet::none(),
                    )
                } else {
                    (Err(AbortError::UnknownOperation), WakeSet::none())
                }
            } else if let Some(command) = state.command.take() {
                if command.id() != id {
                    state.command = Some(command);
                    (Err(AbortError::UnknownOperation), WakeSet::none())
                } else {
                    let frame = match command {
                        Command::Refresh { frame, .. } => Some(frame),
                        Command::Recover { .. } => None,
                    };
                    state.push_event(DisplayEvent::Cancelled { id });
                    state.completion = Some(Completion {
                        id,
                        outcome: OperationOutcome::Cancelled,
                        frame: None,
                        summary: None,
                        diagnostic_report: None,
                    });
                    let wake = WakeSet {
                        worker: None,
                        completions: state.completion_waiters.take_wakers(),
                        events: state.event_waiters.take_wakers(),
                    };
                    (Ok(frame), wake)
                }
            } else {
                (Err(AbortError::UnknownOperation), WakeSet::none())
            }
        };
        self.shared.wake_all(wake);
        result
    }

    pub fn status(&self) -> DisplayStatus {
        let state = self.shared.inner.lock();
        if let Some(id) = state.active {
            DisplayStatus::Busy {
                id,
                phase: self.shared.phase(),
            }
        } else if let Some(command) = &state.command {
            DisplayStatus::Busy {
                id: command.id(),
                phase: DisplayPhase::Queued,
            }
        } else if let Some(containment_verified) = state.sticky_fault {
            DisplayStatus::Faulted {
                containment_verified,
            }
        } else {
            DisplayStatus::Idle
        }
    }

    pub fn try_next_event(&self) -> Option<DisplayEvent> {
        self.shared.inner.lock().pop_event()
    }

    pub fn try_take_completion(&self, id: OperationId) -> Option<Completion> {
        let mut state = self.shared.inner.lock();
        if state.completion.as_ref().is_some_and(|c| c.id == id) {
            state.completion.take()
        } else {
            None
        }
    }

    pub fn wait_completion(&self, id: OperationId) -> CompletionWaiter<'_> {
        CompletionWaiter {
            shared: self.shared,
            id,
            registration: None,
        }
    }

    pub fn wait_event(&self) -> EventWaiter<'_> {
        EventWaiter {
            shared: self.shared,
            registration: None,
        }
    }

    pub fn dropped_events(&self) -> u32 {
        self.shared.inner.lock().dropped_events
    }

    pub fn busy_rejects(&self) -> u32 {
        self.shared.inner.lock().busy_rejects
    }
}

/// Future returned by `DisplayClient::wait_completion`; consumes the retained
/// completion/frame on first waiter and unregisters on drop.
pub struct CompletionWaiter<'a> {
    shared: &'a DisplayShared,
    id: OperationId,
    registration: Option<WaiterHandle>,
}

impl Future for CompletionWaiter<'_> {
    type Output = Result<Completion, WaitError>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = &mut *self;
        let mut registration = this.registration;
        let result = this
            .shared
            .poll_completion(this.id, &mut registration, cx.waker());
        this.registration = registration;
        result
    }
}

impl Drop for CompletionWaiter<'_> {
    fn drop(&mut self) {
        if let Some(handle) = self.registration.take() {
            self.shared.unregister_completion(handle);
        }
    }
}

/// Future returned by `DisplayClient::wait_event`; unregisters on drop.
pub struct EventWaiter<'a> {
    shared: &'a DisplayShared,
    registration: Option<WaiterHandle>,
}

impl Future for EventWaiter<'_> {
    type Output = Result<DisplayEvent, WaitError>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = &mut *self;
        let mut registration = this.registration;
        let result = this.shared.poll_event(&mut registration, cx.waker());
        this.registration = registration;
        result
    }
}

impl Drop for EventWaiter<'_> {
    fn drop(&mut self) {
        if let Some(handle) = self.registration.take() {
            self.shared.unregister_event(handle);
        }
    }
}

#[cfg(test)]
mod cross_core_tests {
    use super::*;
    use crate::FRAME_BYTES;
    use core::task::{RawWaker, RawWakerVTable};
    use std::{boxed::Box, sync::mpsc, thread, time::Duration, vec};

    static SHARED: DisplayShared = DisplayShared::new();

    fn check_unlocked(data: *const ()) {
        assert_eq!(data, (&raw const SHARED).cast());
        assert!(!SHARED.inner.locked.load(Ordering::Relaxed));
    }

    unsafe fn clone_waker(data: *const ()) -> RawWaker {
        check_unlocked(data);
        RawWaker::new(data, &VTABLE)
    }

    unsafe fn callback(data: *const ()) {
        check_unlocked(data);
    }

    static VTABLE: RawWakerVTable = RawWakerVTable::new(clone_waker, callback, callback, callback);

    #[test]
    fn waker_callbacks_are_outside_shared_lock() {
        // SAFETY: data points to a static object; all vtable callbacks are
        // thread-safe, own no resources and validate the same pointer.
        let waker = unsafe { Waker::from_raw(RawWaker::new((&raw const SHARED).cast(), &VTABLE)) };
        let client = DisplayClient::new(&SHARED);
        let mut event = core::pin::pin!(client.wait_event());
        let mut cx = Context::from_waker(&waker);
        assert!(event.as_mut().poll(&mut cx).is_pending());
        assert!(event.as_mut().poll(&mut cx).is_pending());
        assert!(SHARED.poll_work(&waker).is_pending());
        assert!(SHARED.poll_work(&waker).is_pending());
        let frame = Framebuffer::new(Box::leak(vec![0; FRAME_BYTES].into_boxed_slice())).unwrap();
        let id = client.submit_refresh(frame).unwrap();
        let mut completion = core::pin::pin!(client.wait_completion(id));
        assert!(completion.as_mut().poll(&mut cx).is_pending());
        assert!(completion.as_mut().poll(&mut cx).is_pending());
        assert!(client.cancel(id).unwrap().is_some());
        assert!(completion.as_mut().poll(&mut cx).is_ready());
        assert!(event.as_mut().poll(&mut cx).is_ready());
        {
            let mut waiter = core::pin::pin!(client.wait_event());
            assert!(waiter.as_mut().poll(&mut cx).is_pending());
        }
    }

    #[test]
    fn two_threads_exchange_two_frames_without_copying() {
        let shared = DisplayShared::new();
        let client = DisplayClient::new(&shared);
        let mut first =
            Framebuffer::new(Box::leak(vec![0; FRAME_BYTES].into_boxed_slice())).unwrap();
        let mut second =
            Framebuffer::new(Box::leak(vec![0; FRAME_BYTES].into_boxed_slice())).unwrap();
        let (send, receive) = mpsc::channel::<(OperationId, usize, u8)>();
        let (scanned, scan_done) = mpsc::channel::<()>();
        let (release, released) = mpsc::channel::<()>();
        let (finished, finish) = mpsc::channel::<()>();
        let timeout = Duration::from_secs(5);

        thread::scope(|scope| {
            let shared = &shared;
            scope.spawn(move || {
                for _ in 0..16 {
                    let (id, address, value) = receive.recv_timeout(timeout).unwrap();
                    let Some(Command::Refresh { id: actual, frame }) = shared.take_command() else {
                        panic!("expected refresh command");
                    };
                    assert_eq!(actual, id);
                    assert_eq!(frame.as_bytes().as_ptr() as usize, address);
                    shared.update_phase(DisplayPhase::Scan);
                    assert!(frame.as_bytes().iter().all(|&byte| byte == value));
                    scanned.send(()).unwrap();
                    released.recv_timeout(timeout).unwrap();
                    assert!(frame.as_bytes().iter().all(|&byte| byte == value));
                    assert!(shared.publish_scan_complete(id));
                    shared.finish_refresh(id, OperationOutcome::Ready, frame, None, None, false);
                    finished.send(()).unwrap();
                }
            });

            for value in 0..16u8 {
                first.as_bytes_mut().fill(value);
                let address = first.as_bytes().as_ptr() as usize;
                let id = client.submit_refresh(first).unwrap();
                send.send((id, address, value)).unwrap();
                scan_done.recv_timeout(timeout).unwrap();
                assert_eq!(
                    client.status(),
                    DisplayStatus::Busy {
                        id,
                        phase: DisplayPhase::Scan,
                    }
                );
                assert!(matches!(
                    client.cancel(id),
                    Err(AbortError::UnsupportedPhase(DisplayPhase::Scan))
                ));
                assert!(client.try_take_completion(id).is_none());
                second.as_bytes_mut().fill(!value);
                let rejected = client.submit_refresh(second).unwrap_err();
                assert_eq!(rejected.reason(), RequestErrorReason::Busy);
                second = rejected.into_frame();
                release.send(()).unwrap();
                finish.recv_timeout(timeout).unwrap();
                let completion = client.try_take_completion(id).unwrap();
                assert_eq!(completion.outcome(), OperationOutcome::Ready);
                first = completion.into_parts().2.unwrap();
                assert_eq!(first.as_bytes().as_ptr() as usize, address);
                assert!(first.as_bytes().iter().all(|&byte| byte == value));
                core::mem::swap(&mut first, &mut second);
            }
        });
    }
}

#[cfg(test)]
mod phase_tests {
    use super::*;
    use std::{sync::mpsc, thread, time::Duration};

    #[test]
    fn worker_can_publish_phase_while_peer_holds_state_lock() {
        let shared = DisplayShared::new();
        thread::scope(|scope| {
            let held = shared.inner.lock();
            let (send, receive) = mpsc::channel();
            let shared = &shared;
            scope.spawn(move || {
                shared.update_phase(DisplayPhase::Scan);
                send.send(()).unwrap();
            });
            let completed = receive.recv_timeout(Duration::from_secs(5)).is_ok();
            // Always release the guard before joining, even on regression.
            drop(held);
            assert!(completed, "phase publication waited on the peer lock");
        });
        assert_eq!(shared.phase(), DisplayPhase::Scan);
    }
}

#[cfg(test)]
mod deferred_event_tests {
    use super::*;
    use crate::FRAME_BYTES;
    use std::{boxed::Box, sync::mpsc, thread, time::Duration, vec};

    #[test]
    fn contended_scan_event_is_deferred_without_blocking_cleanup() {
        let shared = DisplayShared::new();
        let client = DisplayClient::new(&shared);
        let frame = Framebuffer::new(Box::leak(vec![0; FRAME_BYTES].into_boxed_slice())).unwrap();
        let id = client.submit_refresh(frame).unwrap();
        let Some(Command::Refresh { frame, .. }) = shared.take_command() else {
            panic!("expected active frame");
        };
        thread::scope(|scope| {
            let held = shared.inner.lock();
            let (send, receive) = mpsc::channel();
            let shared = &shared;
            scope.spawn(move || {
                send.send(shared.publish_scan_complete(id)).unwrap();
            });
            let result = receive.recv_timeout(Duration::from_secs(5));
            drop(held);
            assert!(!result.unwrap());
        });
        assert!(client.try_next_event().is_none());
        shared.finish_refresh(id, OperationOutcome::Ready, frame, None, None, true);
        assert_eq!(
            client.try_next_event(),
            Some(DisplayEvent::ScanComplete { id })
        );
        assert_eq!(client.try_next_event(), Some(DisplayEvent::Ready { id }));
        assert!(client.try_next_event().is_none());
        assert_eq!(
            client.try_take_completion(id).unwrap().outcome(),
            OperationOutcome::Ready
        );
    }
}

#[cfg(test)]
mod polling_tests {
    use super::*;
    use crate::FRAME_BYTES;
    use core::task::{RawWaker, RawWakerVTable};
    use std::{boxed::Box, vec};

    // The test fails if polling mode touches an executor callback, even
    // while no command or completion is ready.
    unsafe fn clone_forbidden(_: *const ()) -> RawWaker {
        panic!("polling mode cloned a waker");
    }

    unsafe fn wake_forbidden(_: *const ()) {
        panic!("polling mode invoked a waker");
    }

    unsafe fn drop_noop(_: *const ()) {}

    static VTABLE: RawWakerVTable = RawWakerVTable::new(
        clone_forbidden,
        wake_forbidden,
        wake_forbidden,
        drop_noop,
    );

    #[test]
    fn polling_mode_never_registers_wakers_or_consumes_on_wait_error() {
        let shared = DisplayShared::new_polling();
        let client = DisplayClient::new(&shared);
        // SAFETY: the raw waker owns no resources; callbacks are thread-safe
        // and intentionally panic if the test invokes clone or wake.
        let waker = unsafe { Waker::from_raw(RawWaker::new(core::ptr::null(), &VTABLE)) };
        let mut cx = Context::from_waker(&waker);
        assert!(shared.poll_work(&waker).is_pending());
        assert!(shared.inner.lock().worker_waker.is_none());
        let frame = Framebuffer::new(Box::leak(vec![0; FRAME_BYTES].into_boxed_slice())).unwrap();
        let id = client.submit_refresh(frame).unwrap();
        assert!(shared.poll_work(&waker).is_ready());
        {
            let mut waiter = core::pin::pin!(client.wait_completion(id));
            assert!(matches!(
                waiter.as_mut().poll(&mut cx),
                Poll::Ready(Err(WaitError::PollingOnly))
            ));
            let mut event = core::pin::pin!(client.wait_event());
            assert!(matches!(
                event.as_mut().poll(&mut cx),
                Poll::Ready(Err(WaitError::PollingOnly))
            ));
        }
        let Some(Command::Refresh { frame, .. }) = shared.take_command() else {
            panic!("expected active frame");
        };
        assert!(shared.publish_scan_complete(id));
        shared.finish_refresh(id, OperationOutcome::Ready, frame, None, None, false);
        let mut waiter = core::pin::pin!(client.wait_completion(id));
        assert!(matches!(
            waiter.as_mut().poll(&mut cx),
            Poll::Ready(Err(WaitError::PollingOnly))
        ));
        let mut event = core::pin::pin!(client.wait_event());
        assert!(matches!(
            event.as_mut().poll(&mut cx),
            Poll::Ready(Err(WaitError::PollingOnly))
        ));
        assert_eq!(
            client.try_take_completion(id).unwrap().outcome(),
            OperationOutcome::Ready
        );
        assert_eq!(
            client.try_next_event(),
            Some(DisplayEvent::ScanComplete { id })
        );
        assert_eq!(client.try_next_event(), Some(DisplayEvent::Ready { id }));
        assert!(shared.poll_work(&waker).is_pending());
    }
}
