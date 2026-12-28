//! Issue #138 experimental surfaces. Opt-in feature only; not production API.

mod native_probe;
mod producer;
#[allow(unsafe_code)]
mod psram;
pub(crate) mod samples;

pub use native_probe::NativePadCounters;
pub use psram::{
    PsramAttributionError, PsramControl, PsramControlStat, psram_attribution_benchmark,
};

#[doc(hidden)]
pub use producer::{CompactBenchStat, CompactEncoder, CompactProducerError, producer_benchmark};
