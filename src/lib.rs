// SPDX-License-Identifier: Apache-2.0
#![no_std]
#![deny(unsafe_code)]

//! Inkplate 5 Gen 2 board support package.
//!
//! Portable framebuffer types are available on the host. The target-only board
//! API provides checked initialization, blocking grayscale refresh through the
//! explicit 16-bit DMA engine, and containment recovery. Optional diagnostics
//! add profiled refresh and routed logic-only checks for qualification.

pub mod framebuffer;

pub use framebuffer::{BufferError, FRAME_BYTES, Frame, Framebuffer, HEIGHT, ROW_BYTES, WIDTH};

#[cfg(all(feature = "esp32", target_arch = "xtensa"))]
pub mod resources;

#[cfg(all(feature = "esp32", target_arch = "xtensa"))]
mod board;

#[cfg(all(feature = "esp32", target_arch = "xtensa"))]
pub use board::{
    BoardInitError, BoardState, Display, Inkplate5V2, RecoveryOutcome, RefreshFailure,
};

#[cfg(all(feature = "esp32", target_arch = "xtensa"))]
pub use resources::BoardResources;

#[cfg(all(feature = "esp32", target_arch = "xtensa"))]
pub use resources::PgoodInterruptResources;

#[cfg(all(feature = "diagnostics", target_arch = "xtensa"))]
pub use board::{ExplicitLogicFailure, ExplicitPgoodFixtureFailure, ExplicitRefreshFailure};

#[cfg(all(feature = "diagnostics", target_arch = "xtensa"))]
pub use power::fixture::PgoodFixtureReport;

#[cfg(all(feature = "diagnostics", target_arch = "xtensa"))]
#[doc(hidden)]
pub use explicit_frame::cadence::CycleReport;

#[cfg(all(feature = "diagnostics", target_arch = "xtensa"))]
pub use power::lifecycle::optical::{ExplicitLogicReport, ExplicitRefreshReport};

#[cfg(all(feature = "diagnostics", target_arch = "xtensa"))]
pub use power::supervision::SupervisionReport;

#[cfg(all(feature = "diagnostics", target_arch = "xtensa"))]
pub use power::lifecycle::refresh::{FrameProfile, RefreshProfile, TransactionProfile};

#[allow(dead_code)]
mod waveform;

#[allow(dead_code)]
mod scanline;

#[allow(dead_code)]
mod refresh_plan;

#[allow(dead_code)]
mod power;

#[allow(dead_code)]
mod timing;

#[allow(dead_code)]
mod dma_poll;

#[allow(dead_code)]
mod explicit_frame;

#[cfg(all(feature = "esp32", target_arch = "xtensa"))]
mod transport;

#[cfg(any(test, all(feature = "esp32", target_arch = "xtensa")))]
mod async_display;

#[cfg(all(feature = "esp32", target_arch = "xtensa"))]
pub use async_display::{
    AbortError, Completion, CompletionWaiter, DisplayClient, DisplayClock, DisplayEvent,
    DisplayPhase, DisplayShared, DisplayStatus, DisplayWait, DisplayWorker, EVENT_CAPACITY,
    EventWaiter, FAILURE_REPORT_CAPACITY, FailureReport, MAX_CONCURRENT_WAITERS, OperationId,
    OperationOutcome, RecoverRequestError, RefreshRequestError, RefreshSummary, RequestErrorReason,
    SystemClock, WaitError, WaitPhase, WaitRequest, WorkerRejected,
};

#[cfg(test)]
extern crate self as inkplate5v2;

#[cfg(test)]
extern crate std;

#[cfg(test)]
#[path = "../examples/demo/pattern.rs"]
mod cycle_pattern;
