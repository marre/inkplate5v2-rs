// SPDX-License-Identifier: Apache-2.0
#![no_std]
#![deny(unsafe_code)]

//! Inkplate 5 Gen 2 board support package.
//!
//! The portable image types are available on the host. The target-only board API provides checked
//! initialization and blocking full refresh.

#[cfg(feature = "encoded-demo")]
pub mod encoded;
pub mod framebuffer;

#[cfg(feature = "transport-profile")]
mod row_profile;
#[cfg(feature = "transport-profile")]
pub use row_profile::NativeSequenceProfile;
#[cfg(all(feature = "transport-profile", target_arch = "xtensa"))]
pub use row_profile::{RowBreakdown, TransportBreakdown};

#[cfg(all(feature = "demo", target_arch = "xtensa"))]
pub use board::{BiasCheckFailure, LogicCheckFailure};

#[cfg(all(feature = "pgood-experiment", target_arch = "xtensa"))]
#[doc(hidden)]
pub use board::PgoodCheckFailure;
#[cfg(all(feature = "demo", target_arch = "xtensa"))]
pub use power::lifecycle::diagnostic::{LogicCheckReport, PadCounts, TimingReport, TimingSample};
#[cfg(all(feature = "native16-probe", target_arch = "xtensa"))]
#[doc(hidden)]
pub use power::lifecycle::diagnostic::{NativeRowsPlan, NativeRowsReport, NativeRowsStrategy};
#[cfg(all(feature = "pgood-experiment", target_arch = "xtensa"))]
#[doc(hidden)]
pub use power::lifecycle::pgood_probe::{PgoodObservation, PgoodReport};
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

// Experimental fixed timing words. No hardware start or public waveform API.
#[cfg(any(test, feature = "dma-panel-timing"))]
#[allow(dead_code)]
mod dma_timing;

#[cfg(any(test, feature = "dma-panel-timing"))]
#[allow(dead_code)]
mod compact_phase;

#[cfg(all(
    feature = "dma-panel-timing",
    feature = "encoded-demo",
    target_arch = "xtensa"
))]
mod timing_bench;
#[cfg(all(
    feature = "dma-panel-timing",
    feature = "encoded-demo",
    target_arch = "xtensa"
))]
#[doc(hidden)]
pub use timing_bench::{
    DmaTimingReport, TIMING_BLOCK_BYTES, TimingBenchmark, run as benchmark_timing,
};

#[cfg(all(
    feature = "dma-panel-timing",
    feature = "encoded-demo",
    target_arch = "xtensa"
))]
#[doc(hidden)]
pub use board::TimingDmaFailure;

#[cfg(any(test, feature = "dma-panel-timing"))]
#[allow(dead_code)]
mod ping_pong;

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
