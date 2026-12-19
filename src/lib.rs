// SPDX-License-Identifier: Apache-2.0
#![no_std]
#![deny(unsafe_code)]

//! Inkplate 5 Gen 2 board support package.
//!
//! The portable image types are available on the host. The target-only board API provides checked
//! initialization and blocking full refresh.

#[cfg(all(feature = "explicit-optical-demo", feature = "explicit-psram-80"))]
compile_error!("explicit-optical-demo requires the 40 MHz PSRAM profile");

#[cfg(feature = "encoded-demo")]
pub mod encoded;
pub mod framebuffer;

#[cfg(feature = "transport-profile")]
mod row_profile;
#[cfg(all(feature = "transport-profile", target_arch = "xtensa"))]
pub use row_profile::{RowBreakdown, TransportBreakdown};

#[cfg(all(feature = "demo", target_arch = "xtensa"))]
pub use board::{BiasCheckFailure, LogicCheckFailure};
#[cfg(all(feature = "explicit-optical-demo", target_arch = "xtensa"))]
pub use board::{ExplicitLogicFailure, ExplicitRefreshFailure};
#[cfg(all(feature = "explicit-input-controls", target_arch = "xtensa"))]
#[doc(hidden)]
pub use explicit_frame::cadence::CycleReport;
#[cfg(all(feature = "demo", target_arch = "xtensa"))]
pub use power::lifecycle::diagnostic::{LogicCheckReport, PadCounts, TimingReport, TimingSample};
#[cfg(all(feature = "explicit-optical-demo", target_arch = "xtensa"))]
pub use power::lifecycle::optical::{ExplicitLogicReport, ExplicitRefreshReport};
#[cfg(all(feature = "demo", target_arch = "xtensa"))]
pub use power::lifecycle::refresh::{FrameProfile, RefreshProfile};
#[cfg(all(feature = "demo", target_arch = "xtensa"))]
pub use transport::probe::{LogicTransportProfile, PadCounters, RowTiming};
#[cfg(all(feature = "demo", target_arch = "xtensa"))]
#[doc(hidden)]
pub use waveform::bench::run as benchmark_rows;
#[cfg(all(feature = "demo", target_arch = "xtensa"))]
#[doc(hidden)]
pub use waveform::lut_bench::{LutReport, run as benchmark_luts, run_dma as benchmark_dma};

#[cfg(all(feature = "esp32", target_arch = "xtensa"))]
pub mod resources;

#[cfg(all(feature = "esp32", target_arch = "xtensa"))]
mod board;

#[cfg(all(feature = "esp32", target_arch = "xtensa"))]
pub use board::{
    BoardInitError, BoardState, Display, Inkplate5V2, RecoveryOutcome, RefreshFailure,
};

#[cfg(all(feature = "esp32", target_arch = "xtensa"))]
pub use resources::{BoardResources, DMA_ROW_BYTES, DmaCapacityError};

pub use framebuffer::{BufferError, FRAME_BYTES, Frame, Framebuffer, HEIGHT, ROW_BYTES, WIDTH};

// Internal pure encoder; hardware integration will consume it in a later PR.
#[allow(dead_code)]
mod waveform;

// Pure scanline packing; the target transport will consume it later.
#[allow(dead_code)]
mod scanline;

// Fixed full-refresh plan, consumed by the future display engine.
#[allow(dead_code)]
mod refresh_plan;

// Internal board power observation, not yet connected to the constructor.
#[allow(dead_code)]
mod power;

// Internal panel timing, consumed by the future scan transport.
#[allow(dead_code)]
mod timing;

// Classic ESP32 scan ownership; no public power or transfer entry point.
#[cfg(all(feature = "esp32", target_arch = "xtensa"))]
#[allow(dead_code)]
mod transport;

// Pure register profile, also verified by host tests.
#[allow(dead_code)]
mod scan_profile;

// Host-testable bounded transfer polling.
#[allow(dead_code)]
mod dma_poll;

// Shared row-attempt sequencing and host fault-injection tests.
#[allow(dead_code)]
mod row_attempt;

// Fixed complete-frame scanner, shared with host tests.
#[allow(dead_code)]
mod frame_scan;

// Experimental pure compiler, intentionally separate from the production path.
#[cfg(any(test, feature = "explicit-frame-demo"))]
#[allow(dead_code)]
mod explicit_frame;

#[cfg(all(feature = "explicit-frame-demo", target_arch = "xtensa"))]
#[doc(hidden)]
pub use board::ExplicitFrameFailure;
#[cfg(all(feature = "explicit-frame-demo", target_arch = "xtensa"))]
#[doc(hidden)]
pub use explicit_frame::{
    COPY_STORAGE_BYTES, EncoderTrial, ExplicitFrameReport, FrameTrial, StreamKind, StreamReport,
    StreamTrial,
};
#[cfg(all(feature = "explicit-frame-demo", target_arch = "xtensa"))]
#[doc(hidden)]
pub use transport::StreamRequest;

#[cfg(all(feature = "explicit-uniform-logic", target_arch = "xtensa"))]
#[doc(hidden)]
pub use board::UniformLogicFailure;
#[cfg(all(feature = "explicit-uniform-logic", target_arch = "xtensa"))]
#[doc(hidden)]
pub use explicit_frame::uniform::UniformCounts;
#[cfg(all(feature = "explicit-uniform-logic", target_arch = "xtensa"))]
#[doc(hidden)]
pub use explicit_frame::uniform::{
    I2sProgress as UniformI2sProgress, PadTally as UniformPadTally, Progress as UniformProgress,
    ProgressSample as UniformProgressSample, UniformExactCounts,
};
#[cfg(all(feature = "explicit-uniform-logic", target_arch = "xtensa"))]
#[doc(hidden)]
pub use power::lifecycle::uniform::{UniformLogicReport, UniformSessionReport};

#[cfg(all(feature = "explicit-input-controls", target_arch = "xtensa"))]
#[doc(hidden)]
pub use explicit_frame::{
    COMPACT_STORAGE_BYTES, ImagePhaseTrial, ImageStreamReport, StreamInput, word::WordKernel,
};

#[cfg(test)]
extern crate self as inkplate5v2;
#[cfg(test)]
#[path = "../examples/demo/pattern.rs"]
mod cycle_pattern;
