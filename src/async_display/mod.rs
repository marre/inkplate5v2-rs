// SPDX-License-Identifier: Apache-2.0

//! Runtime-independent async display API and worker.
//!
//! The default BSP remains runtime-independent and blocking. This opt-in
//! layer uses only `core` futures/wakers and `embedded-hal` delay traits; an
//! application or Embassy adapter supplies the executor and timer driver.
//! The worker owns hardware and the accepted framebuffer; waiters only observe
//! bounded completion/event storage and can be dropped without cancelling
//! cleanup or releasing ownership early.

mod shared;
mod worker;

#[cfg(test)]
mod tests;

#[allow(unused_imports)]
pub use crate::power::resume::{WaitPhase, WaitRequest};
#[allow(unused_imports)]
pub use shared::{
    AbortError, Completion, CompletionWaiter, DisplayClient, DisplayEvent, DisplayPhase,
    DisplayShared, DisplayStatus, EVENT_CAPACITY, EventWaiter, FAILURE_REPORT_CAPACITY,
    FailureReport, MAX_CONCURRENT_WAITERS, OperationId, OperationOutcome, RecoverRequestError,
    RefreshRequestError, RefreshSummary, RequestErrorReason, WaitError,
};
#[allow(unused_imports)]
pub(crate) use worker::WorkerCore;
#[cfg(all(feature = "esp32", target_arch = "xtensa"))]
pub use worker::{DisplayWorker, SystemClock, WorkerRejected};

/// Monotonic clock used by the async worker's deadline and profile logic.
/// Implementations must be monotonic in microseconds/milliseconds; regression
/// is detected by the shared lifecycle machines and fails closed.
pub trait DisplayClock {
    fn now_ms(&self) -> u64;
    fn now_us(&self) -> u64;
}

/// Runtime-independent wait driver for the async worker.
///
/// `DelayNs` covers the short synchronous logic-enable waits (at least the
/// requested time). `wait` must suspend for at least `request.milliseconds`
/// before resuming; returning early is a driver contract violation, while a
/// late resume is handled fail-closed by the lifecycle deadline checks.
#[allow(async_fn_in_trait)]
pub trait DisplayWait: embedded_hal::delay::DelayNs {
    async fn wait(&mut self, request: WaitRequest);
}
