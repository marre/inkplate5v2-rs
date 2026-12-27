//! Issue #138 experimental surfaces. Opt-in feature only; not production API.

mod producer;

#[doc(hidden)]
pub use producer::{CompactBenchStat, CompactEncoder, CompactProducerError, producer_benchmark};
