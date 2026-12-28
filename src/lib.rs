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

#[cfg(all(feature = "compact-native16", target_arch = "xtensa"))]
#[doc(hidden)]
pub use board::Native16Failure;
#[cfg(all(feature = "compact-native16", target_arch = "xtensa"))]
#[doc(hidden)]
pub use board::Native16LogicFailure;

#[cfg(all(feature = "compact-native16", target_arch = "xtensa"))]
#[doc(hidden)]
pub use compact_experiment::{
    NativePadCounters, PsramAttributionError, PsramControl, PsramControlStat,
    psram_attribution_benchmark,
};

#[cfg(feature = "compact-native16")]
#[doc(hidden)]
pub use explicit_frame::cadence::{ReducedFillerReport, ReducedFillerTarget};
#[cfg(all(feature = "compact-native16", target_arch = "xtensa"))]
#[doc(hidden)]
pub use native16::{
    NativeClock, NativeLogicReport, NativeLogicStage, NativeReleaseReport, NativeRowCaseReport,
    NativeRowMode, NativeTimingStat, PadCountValues,
};

#[allow(dead_code)]
mod psram_profile;

#[cfg(all(feature = "esp32", target_arch = "xtensa"))]
pub use psram_profile::{PsramProfile, PsramProfileError, VerifiedPsramProfile};

#[cfg(all(feature = "diagnostics", target_arch = "xtensa"))]
mod pad_counters;

#[cfg(all(feature = "diagnostics", target_arch = "xtensa"))]
pub use pad_counters::{PadCountReport, PadCounters};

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
#[doc(hidden)]
pub use explicit_frame::{PRODUCER_BLOCKS, ProducerProfileSample};

#[cfg(all(feature = "diagnostics", target_arch = "xtensa"))]
pub use power::lifecycle::optical::{
    ExplicitLogicReport, ExplicitPacedReport, ExplicitRefreshReport, PacedPhaseSample,
};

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

#[allow(dead_code)]
mod compact_frame;

#[allow(dead_code)]
mod native16;

#[cfg(all(feature = "compact-native16", target_arch = "xtensa"))]
mod compact_experiment;

#[cfg(all(feature = "compact-native16", target_arch = "xtensa"))]
#[doc(hidden)]
pub use compact_experiment::{
    CompactBenchStat, CompactEncoder, CompactProducerError, producer_benchmark,
};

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

#[cfg(all(test, feature = "defmt"))]
#[test]
fn diagnostic_values_implement_defmt_format() {
    fn assert_format<T: defmt::Format>() {}

    use async_display::*;
    assert_format::<BufferError>();
    assert_format::<OperationId>();
    assert_format::<DisplayPhase>();
    assert_format::<DisplayStatus>();
    assert_format::<DisplayEvent>();
    assert_format::<OperationOutcome>();
    assert_format::<RequestErrorReason>();
    assert_format::<RefreshRequestError>();
    assert_format::<RecoverRequestError>();
    assert_format::<AbortError>();
    assert_format::<WaitError>();
    assert_format::<WaitPhase>();
    assert_format::<WaitRequest>();
    assert_format::<FailureReport>();
    assert_format::<RefreshSummary>();
    assert_format::<Completion>();
    assert_format::<explicit_frame::cadence::CycleReport>();
    assert_format::<psram_profile::PsramProfile>();
    assert_format::<psram_profile::PsramProfileError>();
    assert_format::<psram_profile::VerifiedPsramProfile>();
    assert_format::<power::fixture::PgoodFixtureReport>();
    assert_format::<power::supervision::SupervisionReport>();
    assert_format::<power::lifecycle::optical::ExplicitRefreshReport>();
    assert_format::<power::lifecycle::optical::ExplicitLogicReport>();
    assert_format::<power::lifecycle::refresh::FrameProfile>();
    assert_format::<power::lifecycle::refresh::RefreshProfile>();
    assert_format::<power::lifecycle::refresh::TransactionProfile>();
}
