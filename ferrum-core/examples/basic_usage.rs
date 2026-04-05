//! Demonstrates the full ferrum-core setup in ~5 lines of boilerplate.
//!
//! # Run (logging only — default)
//!
//! ```shell
//! cargo run --example basic_usage
//! ```
//!
//! # Run with OTel (stdout span exporter)
//!
//! ```shell
//! cargo run --example basic_usage --features otel
//! ```
//!
//! # Run with OTLP export (requires a running collector on port 4318)
//!
//! ```shell
//! OTEL_EXPORTER_OTLP_ENDPOINT=http://localhost:4318 \
//!   cargo run --example basic_usage --features otel
//! ```

use ferrum_core::{FaError, FaResult, instrument_fa};

fn main() {
    // ── Line 1: initialise ──────────────────────────────────────────────────
    // Use init_telemetry when the `otel` feature is enabled; it sets up both
    // OTel span export and structured JSON logging in one call.
    // Without `otel`, init_logging handles logging alone.
    #[cfg(feature = "otel")]
    let _provider = ferrum_core::init_telemetry("example-service");

    #[cfg(all(feature = "logging", not(feature = "otel")))]
    ferrum_core::init_logging("example-service", "info");

    // ── Line 2: structured log with extra fields ────────────────────────────
    tracing::info!(version = env!("CARGO_PKG_VERSION"), "service starting");

    // ── Line 3: call instrumented business logic ────────────────────────────
    demonstrate_success();
    demonstrate_error();
    demonstrate_extension_trait();

    // ── Line 4: graceful OTel shutdown (flushes buffered spans) ────────────
    #[cfg(feature = "otel")]
    _provider.shutdown().ok();

    tracing::info!("example complete");
}

// ---------------------------------------------------------------------------
// Instrumented functions
// ---------------------------------------------------------------------------

/// A successful operation — span completes without `error.kind`.
#[instrument_fa]
fn do_work(user_id: &str) -> FaResult<String> {
    if user_id.is_empty() {
        return Err(FaError::Validation("user_id must not be empty".into()));
    }
    tracing::debug!(user_id, "processing user");
    Ok(format!("processed:{user_id}"))
}

/// Demonstrates an external service error.
#[instrument_fa]
fn call_external(service: &str, fail: bool) -> FaResult<String> {
    if fail {
        return Err(FaError::external(service, "connection timed out"));
    }
    Ok("ok".into())
}

/// Async variant — instrument_fa works on async fn too.
#[instrument_fa]
async fn fetch_async(id: u64) -> FaResult<u64> {
    if id == 0 {
        return Err(FaError::NotFound(format!("resource {id}")));
    }
    Ok(id * 2)
}

// ---------------------------------------------------------------------------
// Demo helpers (called from main)
// ---------------------------------------------------------------------------

fn demonstrate_success() {
    match do_work("user-42") {
        Ok(v)  => tracing::info!(result = %v, "do_work succeeded"),
        Err(e) => tracing::error!(kind = e.kind(), error = %e, "do_work failed"),
    }
}

fn demonstrate_error() {
    // Validation error — span will have error.kind = "Validation"
    match do_work("") {
        Ok(_)  => {}
        Err(e) => tracing::warn!(kind = e.kind(), error = %e, "expected validation error"),
    }

    // External service error — span will have error.kind = "External"
    match call_external("stripe", true) {
        Ok(_)  => {}
        Err(e) => tracing::warn!(kind = e.kind(), error = %e, "expected external error"),
    }
}

fn demonstrate_extension_trait() {
    use ferrum_core::IntoFaResult;

    // Any Result<T, E: Display> can become FaResult<T> via .fa_internal()
    let result: FaResult<String> = std::fs::read_to_string("/nonexistent/path")
        .fa_internal("reading config");

    match result {
        Ok(_)  => {}
        Err(e) => tracing::debug!(kind = e.kind(), "extension trait fa_internal: {e}"),
    }

    // Or .fa_external() for upstream service errors
    let result: FaResult<String> =
        Err::<String, &str>("timeout").fa_external("postgres");
    match result {
        Ok(_)  => {}
        Err(e) => tracing::debug!(kind = e.kind(), "extension trait fa_external: {e}"),
    }
}
