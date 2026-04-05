//! # ferrum-core
//!
//! Shared primitives for the ferrum ecosystem: a unified error type,
//! structured JSON logging, and OpenTelemetry telemetry.
//!
//! ## Quick start
//!
//! ```toml
//! # Cargo.toml
//! [dependencies]
//! ferrum-core = "1"
//!
//! # With OTel OTLP export:
//! ferrum-core = { version = "1", features = ["otel"] }
//! ```
//!
//! ```rust
//! use ferrum_core::{FaError, FaResult, instrument_fa};
//!
//! #[instrument_fa]
//! fn parse(s: &str) -> FaResult<u64> {
//!     s.parse::<u64>().map_err(|e| FaError::Validation(e.to_string()))
//! }
//!
//! assert_eq!(parse("42").unwrap(), 42);
//! assert_eq!(parse("bad").unwrap_err().kind(), "Validation");
//! ```
//!
//! ## Features
//!
//! | Feature | Default | Description |
//! |---|---|---|
//! | `logging` | ✓ | [`init_logging`] + [`FerrumFormatter`] |
//! | `otel` | | [`init_telemetry`] + OTLP/stdout span export |
//!
//! Disabling `default-features` gives you only the error types and the
//! `#[instrument_fa]` macro — useful for pure library crates.

#![forbid(unsafe_code)]
#![warn(
    missing_docs,
    missing_debug_implementations,
    rust_2018_idioms,
    unused_import_braces,
    unused_qualifications
)]

// ---------------------------------------------------------------------------
// Error types — always present, no feature gate
// ---------------------------------------------------------------------------

pub mod error;
pub use error::{FaError, FaResult, IntoFaResult};

// ---------------------------------------------------------------------------
// Structured logging — feature = "logging" (default)
// ---------------------------------------------------------------------------

#[cfg(feature = "logging")]
pub mod logging;

/// Initialize structured JSON logging for a ferrum service.
///
/// See [`logging::init_logging`] for full documentation.
///
/// When the `otel` feature is enabled, call [`init_telemetry`] instead — it
/// sets up both OTel and logging in a single subscriber initialisation.
#[cfg(feature = "logging")]
pub use logging::init_logging;

// ---------------------------------------------------------------------------
// OTel telemetry — feature = "otel"
// ---------------------------------------------------------------------------

#[cfg(feature = "otel")]
pub mod telemetry;

/// Initialize OTel tracing **and** structured JSON logging.
///
/// See [`telemetry::init_telemetry`] for full documentation.
#[cfg(feature = "otel")]
pub use telemetry::init_telemetry;

/// Flush pending OTel spans and shut down the exporter.
///
/// See [`telemetry::shutdown_telemetry`] for full documentation.
#[cfg(feature = "otel")]
pub use telemetry::shutdown_telemetry;

/// The OTel [`TracerProvider`](opentelemetry_sdk::trace::TracerProvider) handle
/// returned by [`init_telemetry`]. Hold until process exit, then call
/// `.shutdown()` or [`shutdown_telemetry`].
#[cfg(feature = "otel")]
pub use telemetry::OtelTracerProvider;

// ---------------------------------------------------------------------------
// Proc-macro re-export
// ---------------------------------------------------------------------------

pub mod macros;

/// Instrument a function with a tracing span and automatic `FaError` kind
/// recording.
///
/// See [`ferrum_core_macros::instrument_fa`] for full documentation.
pub use macros::instrument_fa;

// ---------------------------------------------------------------------------
// tracing re-export
// ---------------------------------------------------------------------------

/// Re-export of the [`tracing`] crate.
///
/// Downstream crates can write `ferrum_core::tracing::info!(...)` without
/// adding a separate `tracing` dependency. All re-exported instances share
/// the global subscriber installed by [`init_logging`] or [`init_telemetry`].
pub use tracing;
