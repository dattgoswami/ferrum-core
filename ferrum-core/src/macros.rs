//! Re-exports the `#[instrument_fa]` proc-macro attribute.
//!
//! Downstream crates depend on `ferrum-core` only — not on the companion
//! `ferrum-core-macros` crate directly.

pub use ferrum_core_macros::instrument_fa;
