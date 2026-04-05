//! OpenTelemetry setup for ferrum services.
//!
//! [`init_telemetry`] is the **single entry point** for services that need
//! both structured JSON logging and OTel span export. It composes both the
//! JSON [`crate::logging::FerrumFormatter`] layer and the
//! `tracing-opentelemetry` layer in a single [`tracing_subscriber`] `.init()`
//! call, so the subscriber is initialised exactly once.
//!
//! > **Do not call [`crate::init_logging`] after calling [`init_telemetry`].**
//! > Both functions install the global tracing subscriber; calling them in
//! > sequence will panic.
//!
//! # Exporter selection
//!
//! | Condition | Exporter |
//! |---|---|
//! | `OTEL_EXPORTER_OTLP_ENDPOINT` is set | OTLP HTTP/protobuf batch (requires Tokio) |
//! | `OTEL_EXPORTER_OTLP_ENDPOINT` unset | stdout span exporter (safe without runtime) |
//!
//! # Tokio runtime requirement
//!
//! The OTLP batch exporter uses `opentelemetry_sdk::runtime::Tokio`.
//! Call `init_telemetry` from within an async context (`#[tokio::main]`) or
//! after constructing a `tokio::Runtime`. The stdout fallback is safe without
//! a runtime and is suitable for tests and local dev.
//!
//! # Shutdown
//!
//! Hold the returned [`OtelTracerProvider`] until process exit, then flush
//! buffered spans:
//!
//! ```rust,no_run
//! # #[cfg(feature = "otel")]
//! # {
//! let provider = ferrum_core::init_telemetry("my-service");
//! // … run application …
//! provider.shutdown().expect("OTel shutdown failed");
//! // or async: ferrum_core::shutdown_telemetry(provider).await;
//! # }
//! ```

// The opentelemetry crate exports a *trait* named TracerProvider, and the SDK
// exports a *struct* named TracerProvider. We alias the trait to avoid the
// ambiguous-import error when both are needed in the same file.
use opentelemetry::trace::TracerProvider as TracerProviderTrait;
use opentelemetry::KeyValue;
use opentelemetry_otlp::WithExportConfig;
use opentelemetry_sdk::{
    runtime::Tokio,
    trace::{RandomIdGenerator, Sampler},
    Resource,
};
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt, EnvFilter};

use crate::logging::FerrumFormatter;

/// The OTel [`TracerProvider`](opentelemetry_sdk::trace::TracerProvider) handle
/// returned by [`init_telemetry`].
///
/// Re-exported here so downstream crates do not need a direct
/// `opentelemetry_sdk` dependency.
pub use opentelemetry_sdk::trace::TracerProvider as OtelTracerProvider;

/// Initialize OpenTelemetry tracing **and** structured JSON logging.
///
/// See the [module documentation](self) for details on exporter selection,
/// the Tokio runtime requirement, and shutdown.
///
/// # Panics
///
/// Panics if the global tracing subscriber has already been initialised (e.g.,
/// by a previous call to this function or to [`crate::init_logging`]).
pub fn init_telemetry(service_name: &str) -> OtelTracerProvider {
    // Leak once — acceptable for a process-start initialiser.
    let svc: &'static str = Box::leak(service_name.to_owned().into_boxed_str());

    let resource = Resource::new(vec![
        KeyValue::new("service.name", service_name.to_owned()),
        KeyValue::new("service.version", env!("CARGO_PKG_VERSION")),
    ]);

    let provider = build_provider(resource);

    // Call `.tracer()` via the trait — requires TracerProviderTrait in scope.
    let tracer = provider.tracer(service_name.to_owned());
    opentelemetry::global::set_tracer_provider(provider.clone());

    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("info"));

    let fmt_layer = tracing_subscriber::fmt::layer()
        .event_format(FerrumFormatter::new(svc))
        .with_writer(std::io::stderr);

    let otel_layer = tracing_opentelemetry::layer().with_tracer(tracer);

    tracing_subscriber::registry()
        .with(filter)
        .with(otel_layer)
        .with(fmt_layer)
        .init();

    provider
}

fn build_provider(resource: Resource) -> OtelTracerProvider {
    match std::env::var("OTEL_EXPORTER_OTLP_ENDPOINT") {
        Ok(endpoint) => {
            let exporter = opentelemetry_otlp::SpanExporter::builder()
                .with_http()
                .with_endpoint(endpoint)
                .build()
                .expect("failed to build OTLP HTTP span exporter");

            OtelTracerProvider::builder()
                .with_batch_exporter(exporter, Tokio)
                .with_sampler(Sampler::AlwaysOn)
                .with_id_generator(RandomIdGenerator::default())
                .with_resource(resource)
                .build()
        }
        Err(_) => {
            // Stdout fallback: safe without a Tokio runtime; ideal for local
            // dev and tests.
            let exporter = opentelemetry_stdout::SpanExporter::default();

            OtelTracerProvider::builder()
                .with_simple_exporter(exporter)
                .with_sampler(Sampler::AlwaysOn)
                .with_id_generator(RandomIdGenerator::default())
                .with_resource(resource)
                .build()
        }
    }
}

/// Flush pending spans and shut down the OTel exporter.
///
/// Call this before process exit to avoid losing buffered spans. For async
/// services, prefer this function over the synchronous
/// `provider.shutdown()` call.
///
/// ```rust,no_run
/// # #[cfg(feature = "otel")]
/// # async fn example() {
/// let provider = ferrum_core::init_telemetry("my-service");
/// // … run application …
/// ferrum_core::shutdown_telemetry(provider).await;
/// # }
/// ```
pub async fn shutdown_telemetry(provider: OtelTracerProvider) {
    if let Err(e) = provider.shutdown() {
        tracing::warn!(error = %e, "OTel shutdown error — some spans may have been lost");
    }
}
