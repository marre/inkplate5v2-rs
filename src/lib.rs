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
#[cfg(all(feature = "transport-profile", target_arch = "xtensa"))]
pub use row_profile::{RowBreakdown, TransportBreakdown};

#[cfg(all(feature = "demo", target_arch = "xtensa"))]
pub use board::{BiasCheckFailure, LogicCheckFailure};
#[cfg(all(feature = "demo", target_arch = "xtensa"))]
pub use power::lifecycle::diagnostic::{LogicCheckReport, PadCounts, TimingReport, TimingSample};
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

/// Fixed logic-only timing trials. Each uses the same four pattern batches.
#[cfg(feature = "uniform-fast-probe")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FastTrial {
    Control,
    Guard1,
    Guard2,
    Guard3,
    LongerDwell,
    Guard2Tail16,
    Guard2Tail8,
    Guard2Tail0,
    Guard2TxFirst8,
    Guard2TxFirst0,
}

#[cfg(all(feature = "uniform-fast-probe", any(test, target_arch = "xtensa")))]
impl FastTrial {
    /// Nominal EOF-to-SPH guard in CL periods and delay before explicit stop.
    pub(crate) const fn timing(self) -> (u32, StopDelay) {
        use StopDelay::{Micros, Periods};
        match self {
            Self::Control => (0, Micros(1)),
            Self::Guard1 => (1, Micros(1)),
            Self::Guard2 => (2, Micros(1)),
            Self::Guard3 => (3, Micros(1)),
            Self::LongerDwell => (0, Micros(2)),
            Self::Guard2Tail16 => (2, Periods(16)),
            Self::Guard2Tail8 => (2, Periods(8)),
            Self::Guard2Tail0 => (2, Periods(0)),
            Self::Guard2TxFirst8 => (2, StopDelay::TxFirstPeriods(8)),
            Self::Guard2TxFirst0 => (2, StopDelay::TxFirstPeriods(0)),
        }
    }
}

#[cfg(all(feature = "uniform-fast-probe", any(test, target_arch = "xtensa")))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StopDelay {
    Micros(u32),
    Periods(u32),
    TxFirstPeriods(u32),
}
