//! Issue #138 experimental surfaces. Opt-in feature only; not production API.

mod native_probe;
mod producer;
pub(crate) mod samples;

pub use native_probe::NativePadCounters;

#[doc(hidden)]
pub use producer::{CompactBenchStat, CompactEncoder, CompactProducerError, producer_benchmark};
