//! Structured JSON logging for ferrum services.
//!
//! Produces a fixed JSON schema on every log line:
//!
//! ```json
//! {"ts":"2026-04-04T09:00:00.123Z","level":"INFO","svc":"axon","msg":"...","span_id":"0000000000000001"}
//! ```
//!
//! Field mapping from tracing internals:
//!
//! | Output key | Source |
//! |---|---|
//! | `ts` | `chrono::Utc::now()` (RFC 3339, millisecond precision) |
//! | `level` | `tracing::Level` — always UPPERCASE |
//! | `svc` | `service_name` argument to [`init_logging`] |
//! | `msg` | The `message` field of the tracing event |
//! | `span_id` | Innermost active span id as 16-char lowercase hex (omitted when not in a span) |
//!
//! Additional structured fields emitted by the caller (e.g.
//! `tracing::info!(user_id = %id, "login")`) are inlined as top-level JSON keys.
//!
//! # Usage
//!
//! ```rust,no_run
//! ferrum_core::init_logging("my-service", "info");
//! tracing::info!(request_id = "abc123", "handling request");
//! // → {"ts":"...","level":"INFO","svc":"my-service","msg":"handling request","request_id":"abc123","span_id":"..."}
//! ```

use std::{
    collections::BTreeMap,
    fmt,
    sync::OnceLock,
};

use tracing::{Event, Subscriber};
use tracing_subscriber::{
    fmt::{
        format::Writer,
        FmtContext, FormatEvent, FormatFields, FormattedFields,
    },
    layer::SubscriberExt,
    registry::LookupSpan,
    util::SubscriberInitExt,
    EnvFilter,
};

// ---------------------------------------------------------------------------
// FerrumFormatter — custom FormatEvent
// ---------------------------------------------------------------------------

/// The custom JSON formatter injected into the tracing subscriber.
///
/// Constructed once inside [`init_logging`] (or [`crate::init_telemetry`] when
/// the `otel` feature is enabled) and then referenced for the lifetime of the
/// process.
pub(crate) struct FerrumFormatter {
    service_name: &'static str,
}

impl FerrumFormatter {
    pub(crate) fn new(service_name: &'static str) -> Self {
        Self { service_name }
    }
}

impl<S, N> FormatEvent<S, N> for FerrumFormatter
where
    S: Subscriber + for<'a> LookupSpan<'a>,
    N: for<'a> FormatFields<'a> + 'static,
{
    fn format_event(
        &self,
        ctx: &FmtContext<'_, S, N>,
        mut writer: Writer<'_>,
        event: &Event<'_>,
    ) -> fmt::Result {
        // --- Timestamp ----------------------------------------------------
        let ts = chrono::Utc::now()
            .format("%Y-%m-%dT%H:%M:%S%.3fZ")
            .to_string();

        // --- Level (always uppercase) -------------------------------------
        let level = event.metadata().level().as_str();

        // --- Message + extra fields from the event -----------------------
        let mut visitor = JsonFieldVisitor::default();
        event.record(&mut visitor);
        let msg = visitor.message.unwrap_or_default();

        // --- Span id (innermost active span) -----------------------------
        let span_id: Option<String> = ctx
            .lookup_current()
            .map(|span| format!("{:016x}", span.id().into_u64()));

        // --- Span fields from ancestor spans (merged, root first) --------
        // We collect FormattedFields strings from the span registry and parse
        // individual key=value pairs so they become proper JSON values.
        if let Some(scope) = ctx.event_scope() {
            for span in scope.from_root() {
                let exts = span.extensions();
                if let Some(ff) = exts.get::<FormattedFields<N>>() {
                    // FormattedFields stores a pre-formatted string like
                    // `key1=val1 key2=val2`. We prefer per-span structured
                    // fields; the simpler approach is to parse them into the
                    // visitor's extra map if they are not already present.
                    parse_span_fields(ff.fields.as_str(), &mut visitor.fields);
                }
            }
        }

        // --- Build the JSON object ----------------------------------------
        // Keys are emitted in a fixed order to keep logs predictable.
        let mut obj = serde_json::json!({
            "ts":    ts,
            "level": level,
            "svc":   self.service_name,
            "msg":   msg,
        });

        // Extra structured fields from the event + ancestor spans
        for (k, v) in &visitor.fields {
            obj[k] = v.clone();
        }

        // span_id last (omitted when not in any span)
        if let Some(sid) = span_id {
            obj["span_id"] = serde_json::Value::String(sid);
        }

        write!(writer, "{obj}")?;
        writeln!(writer)
    }
}

/// Parse a tracing-subscriber `FormattedFields` string (`k1=v1 k2=v2 ...`)
/// and merge entries into the given map. Existing keys are NOT overwritten so
/// that event fields take precedence over span fields.
fn parse_span_fields(s: &str, map: &mut BTreeMap<String, serde_json::Value>) {
    // The format produced by tracing_subscriber's default JsonFields is
    // actually a JSON object string: `{"k1":"v1","k2":"v2"}`.
    // Attempt to parse it as JSON first; fall back to `key=value` splitting.
    if let Ok(serde_json::Value::Object(parsed)) = serde_json::from_str::<serde_json::Value>(s) {
        for (k, v) in parsed {
            map.entry(k).or_insert(v);
        }
    }
    // Non-JSON formatted fields (e.g., fmt::layer without .json()) are
    // silently ignored — the span_id is always the primary correlation key.
}

// ---------------------------------------------------------------------------
// JsonFieldVisitor
// ---------------------------------------------------------------------------

/// Collects tracing event fields into a structured map, separating the special
/// `message` field from the rest.
#[derive(Default)]
pub(crate) struct JsonFieldVisitor {
    pub(crate) message: Option<String>,
    pub(crate) fields:  BTreeMap<String, serde_json::Value>,
}

impl tracing::field::Visit for JsonFieldVisitor {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        if field.name() == "message" {
            self.message = Some(value.to_owned());
        } else {
            self.fields.insert(
                field.name().to_owned(),
                serde_json::Value::String(value.to_owned()),
            );
        }
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn fmt::Debug) {
        let s = format!("{value:?}");
        if field.name() == "message" {
            self.message = Some(s);
        } else {
            self.fields.insert(
                field.name().to_owned(),
                serde_json::Value::String(s),
            );
        }
    }

    fn record_i64(&mut self, field: &tracing::field::Field, value: i64) {
        self.fields.insert(
            field.name().to_owned(),
            serde_json::Value::Number(value.into()),
        );
    }

    fn record_u64(&mut self, field: &tracing::field::Field, value: u64) {
        self.fields.insert(
            field.name().to_owned(),
            serde_json::json!(value),
        );
    }

    fn record_f64(&mut self, field: &tracing::field::Field, value: f64) {
        let n = serde_json::Number::from_f64(value)
            .unwrap_or_else(|| serde_json::Number::from(0));
        self.fields.insert(
            field.name().to_owned(),
            serde_json::Value::Number(n),
        );
    }

    fn record_bool(&mut self, field: &tracing::field::Field, value: bool) {
        self.fields.insert(
            field.name().to_owned(),
            serde_json::Value::Bool(value),
        );
    }
}

// ---------------------------------------------------------------------------
// init_logging
// ---------------------------------------------------------------------------

/// Global init guard — prevents a second `.init()` call from panicking when
/// `init_logging` is called more than once (e.g., in unit tests or in code
/// that conditionally initialises logging).
static LOGGING_INIT: OnceLock<()> = OnceLock::new();

/// Initialize structured JSON logging for a ferrum service.
///
/// Sets the global [`tracing`] subscriber to emit one JSON object per log
/// line to **stderr**, formatted as:
///
/// ```json
/// {"ts":"2026-04-04T09:00:00.123Z","level":"INFO","svc":"axon","msg":"...","span_id":"..."}
/// ```
///
/// # Arguments
///
/// - `service_name` — injected as `"svc"` into every line. The value is
///   leaked to obtain a `'static` lifetime; this is a one-shot process-start
///   operation so the allocation is not a concern.
/// - `level` — a [`tracing_subscriber::EnvFilter`] directive string
///   (e.g. `"info"`, `"debug,hyper=warn"`). If `RUST_LOG` is set in the
///   environment, that value **takes precedence**.
///
/// # Idempotency
///
/// Safe to call multiple times. The second and subsequent calls are no-ops.
/// This makes the function test-friendly without requiring `--test-threads=1`.
///
/// # Feature gating
///
/// Compiled only when `feature = "logging"` (enabled by default). When the
/// `otel` feature is enabled, call [`crate::init_telemetry`] instead — it
/// sets up both OTel spans and JSON logging in a single subscriber
/// initialisation.
///
/// # Example
///
/// ```rust,no_run
/// ferrum_core::init_logging("axon", "info");
/// tracing::info!("ready");
/// ```
pub fn init_logging(service_name: &str, level: &str) {
    if LOGGING_INIT.set(()).is_err() {
        // Already initialised — skip silently.
        return;
    }

    // Leak once to get 'static — acceptable for a process-start initialiser.
    let svc: &'static str = Box::leak(service_name.to_owned().into_boxed_str());

    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new(level));

    let fmt_layer = tracing_subscriber::fmt::layer()
        .event_format(FerrumFormatter::new(svc))
        .with_writer(std::io::stderr);

    tracing_subscriber::registry()
        .with(filter)
        .with(fmt_layer)
        .init();
}
