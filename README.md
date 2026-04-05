# ferrum-core

**Shared primitives for the ferrum ecosystem.** One `cargo add` gives every ferrum-compatible Rust crate a unified error type, structured JSON logging with a fixed schema, and OpenTelemetry span export — with no HTTP framework opinion and no unsafe code.

```
cargo add ferrum-core                        # error types + JSON logging (default)
cargo add ferrum-core --features otel        # + OTLP span export
```

---

## Why this exists

Every service in the ferrum stack (`axon`, `ferrum-memory`, `ferrum-mcp`, `giraffe-payment-processor`, …) would otherwise define its own `AppError`, its own `tracing_subscriber` setup, and its own OTel initialization. The cost compounds quickly:

- Error types from two crates cannot compose with `?` unless explicit `From` impls are written
- Every service independently chose different JSON field names (`timestamp` vs `ts`, `target` vs `svc`, etc.) breaking cross-service log correlation
- OTel initialization was copy-pasted with subtle per-crate differences in sampler config, resource attributes, and shutdown logic

`ferrum-core` is Layer 0 — the one crate that stabilises before everything else gets built.

---

## Quickstart

### 1. Logging only (default feature)

```toml
# Cargo.toml
[dependencies]
ferrum-core = "1"
```

```rust
use ferrum_core::{FaError, FaResult, instrument_fa};

fn main() {
    ferrum_core::init_logging("my-service", "info");
    tracing::info!(version = env!("CARGO_PKG_VERSION"), "starting");

    match do_work("user-42") {
        Ok(v)  => tracing::info!(result = %v, "done"),
        Err(e) => tracing::error!(kind = e.kind(), error = %e, "failed"),
    }
}

#[instrument_fa]
fn do_work(id: &str) -> FaResult<String> {
    if id.is_empty() {
        return Err(FaError::Validation("id must not be empty".into()));
    }
    Ok(format!("processed:{id}"))
}
```

Output on stderr:

```json
{"ts":"2026-04-05T09:00:00.012Z","level":"INFO","svc":"my-service","msg":"starting","version":"1.0.0"}
{"ts":"2026-04-05T09:00:00.013Z","level":"INFO","svc":"my-service","msg":"done","result":"processed:user-42","span_id":"0000000000000001"}
```

### 2. With OpenTelemetry span export

```toml
[dependencies]
ferrum-core = { version = "1", features = ["otel"] }
```

```rust
use ferrum_core::{FaError, FaResult, instrument_fa};

#[tokio::main]
async fn main() {
    // Single call — sets up JSON logging AND OTel span export.
    // Reads OTEL_EXPORTER_OTLP_ENDPOINT; falls back to stdout if unset.
    let _provider = ferrum_core::init_telemetry("my-service");

    run_application().await;

    // Flush buffered spans before process exit.
    ferrum_core::shutdown_telemetry(_provider).await;
}
```

```bash
# Send spans to a local OTel Collector or Honeycomb
OTEL_EXPORTER_OTLP_ENDPOINT=http://localhost:4318 cargo run

# Local dev — spans printed to stdout
cargo run
```

### 3. Pure library crate (no logging subscriber)

```toml
[dependencies]
ferrum-core = { version = "1", default-features = false }
```

With `default-features = false` you get only `FaError`, `FaResult`, `IntoFaResult`, and `#[instrument_fa]`. No `tracing-subscriber`, no `serde_json`, no `chrono` in your dependency tree. Correct for domain library crates (`stripe-webhooks`, domain cores, etc.) that must not install a global subscriber.

---

## Architecture

### Workspace layout

```
ferrum-core/                          ← git root + Cargo workspace
│
├── ferrum-core/                      ← published library crate
│   ├── src/
│   │   ├── lib.rs                    public API surface
│   │   ├── error.rs                  FaError, FaResult<T>, IntoFaResult
│   │   ├── logging.rs                FerrumFormatter, init_logging()       [feature=logging]
│   │   ├── telemetry.rs              init_telemetry(), shutdown_telemetry() [feature=otel]
│   │   └── macros.rs                 re-export of instrument_fa
│   ├── tests/
│   │   ├── error_tests.rs            27 integration tests (always compiled)
│   │   ├── logging_tests.rs           7 subprocess JSON-capture tests       [feature=logging]
│   │   └── telemetry_tests.rs         8 tests — provider + macro            [feature=otel]
│   └── examples/
│       └── basic_usage.rs            5-line boilerplate demo
│
└── ferrum-core-macros/               ← published proc-macro crate (internal)
    └── src/lib.rs                    #[instrument_fa] attribute macro
```

The proc-macro crate is a Rust compiler requirement: `proc-macro = true` crates cannot also export regular library items, so the macro lives in its own package. Downstream crates only add `ferrum-core` — the re-export in `macros.rs` makes `ferrum-core-macros` an invisible implementation detail.

### Feature flag dependency graph

```
                         ┌─────────────────────────────────────────┐
                         │           ferrum-core                    │
                         │                                          │
    ─────────────────────┤  always:                                 │
    thiserror = "2"      │    thiserror, anyhow, tracing,           │
    anyhow = "1"         │    ferrum-core-macros                    │
    tracing = "0.1"      │                                          │
    ferrum-core-macros   ├──────────────────────────────────────────┤
                         │  feature = "logging"  (DEFAULT ON)       │
    ─────────────────────┤    tracing-subscriber                    │
    tracing-subscriber   │    serde_json                            │
    serde_json           │    chrono                                │
    chrono               │                                          │
                         ├──────────────────────────────────────────┤
                         │  feature = "otel"  (implies logging)     │
    ─────────────────────┤    opentelemetry                         │
    opentelemetry 0.27   │    opentelemetry_sdk                     │
    opentelemetry_sdk    │    opentelemetry-otlp  (http-proto)      │
    opentelemetry-otlp   │    opentelemetry-stdout                  │
    opentelemetry-stdout │    tracing-opentelemetry                  │
    tracing-opentelemetry│                                          │
                         └─────────────────────────────────────────┘
```

### Logging data flow

Every `tracing::info!(...)` call travels through three layers before reaching the terminal:

```
  Application code
       │
       │  tracing::info!(user_id = "u1", "login")
       ▼
  ┌─────────────────────────────────────────────┐
  │          tracing::Subscriber registry        │
  │  (installed by init_logging / init_telemetry)│
  │                                              │
  │  ┌──────────────┐    ┌─────────────────────┐│
  │  │  EnvFilter   │───▶│  fmt::Layer         ││
  │  │  (RUST_LOG)  │    │  FerrumFormatter    ││
  │  └──────────────┘    └────────┬────────────┘│
  │                               │              │
  │            ┌──────────────────┘              │
  │            │  [feature=otel only]            │
  │            │  ┌──────────────────────────┐   │
  │            └─▶│  tracing-opentelemetry   │   │
  │               │  Layer → OTel SDK spans  │   │
  │               └──────────────────────────┘   │
  └─────────────────────────────────────────────┘
       │                      │
       ▼                      ▼
  stderr (JSON line)    OTel Collector / Honeycomb
                        (via OTLP HTTP/proto)

```

`FerrumFormatter` is a custom `FormatEvent` implementation. It produces this exact schema every time — not tracing-subscriber's default:

```
field         source
─────────     ──────────────────────────────────────────
ts            chrono::Utc::now() — RFC 3339, ms precision
level         tracing::Level — always UPPERCASE
svc           service_name argument to init_logging/init_telemetry
msg           the "message" field of the tracing event
span_id       innermost active span id, 16-char lowercase hex
              (key omitted entirely when not in a span)
<extra keys>  any other structured fields from the event
              e.g. tracing::info!(user_id = "u1") → "user_id":"u1"
```

Field names deliberately avoided: `target`, `module_path`, `file`, `line` (tracing-subscriber defaults). Those fields are for human debugging, not machine log parsing.

### OTel span data flow

```
  #[instrument_fa]
  async fn handle_request(…) -> FaResult<Response> {
       │
       │  1. tracing::instrument creates a span
       │
       ▼
  ┌─────────────────────────────────────────────┐
  │  span: handle_request                        │
  │  attributes pre-declared:                    │
  │    error.kind = <empty>                      │
  │                                              │
  │  function body executes                      │
  │                                              │
  │  on Err return:                              │
  │    Span::current().record(                   │
  │      "error.kind", e.kind()  // "NotFound"  │
  │    )                                         │
  └──────────────┬──────────────────────────────┘
                 │
                 ▼
  tracing-opentelemetry translates span → OTel SpanData
                 │
       ┌─────────┴─────────────────────────┐
       │                                   │
  OTEL_EXPORTER_OTLP_ENDPOINT set?        No
       │                                   │
       ▼                                   ▼
  BatchSpanProcessor              SimpleSpanProcessor
  (requires Tokio runtime)        (stdout, no runtime)
       │
       ▼
  HTTP POST /v1/traces
  opentelemetry-proto (protobuf)
  → OTel Collector / Honeycomb / Jaeger / Tempo
```

The key insight: `tracing::instrument(err)` records the error as a **span event** (a log-like entry inside the span). `#[instrument_fa]` additionally records `error.kind` as a span **attribute** — a first-class indexed field. In Honeycomb this means you can `GROUP BY error.kind` across thousands of spans without a full-text search.

---

## Public API reference

### `FaError`

```rust
pub enum FaError {
    NotFound(String),                              // → HTTP 404
    Validation(String),                            // → HTTP 400
    External { service: String, message: String }, // → HTTP 502
    Internal(String),                              // → HTTP 500
    Anyhow(#[from] anyhow::Error),                 // transparent escape hatch
}
```

| Method | Returns | Use for |
|---|---|---|
| `.kind()` | `&'static str` | span attributes, log fields, metrics labels |
| `.external(svc, msg)` | `FaError` | ergonomic External constructor |
| `.is_client_error()` | `bool` | 4xx vs 5xx selection in HTTP layers |

**`FaError` is intentionally not `Clone` or `PartialEq`** — `anyhow::Error` does not implement these traits. Error types should not be compared by value; check `.kind()` instead.

### `FaResult<T>`

```rust
pub type FaResult<T> = Result<T, FaError>;
```

Use this alias everywhere. It signals to readers that the function participates in the ferrum error model.

### `IntoFaResult<T>` extension trait

```rust
use ferrum_core::IntoFaResult;

// Any Result<T, E: Display> → FaResult<T>
reqwest_call().fa_external("stripe")?;
fs::read("config.toml").fa_internal("loading config")?;
```

Use this at integration boundaries where you own the call site but not the error type. It is deliberately not a blanket `From` impl — that would conflict with the `From<anyhow::Error>` impl.

### `#[instrument_fa]`

```rust
#[instrument_fa]
async fn fetch_user(id: &str) -> FaResult<User> { … }

// Expands to approximately:
#[tracing::instrument(err, fields(error.kind = tracing::field::Empty))]
async fn fetch_user(id: &str) -> FaResult<User> {
    let __result: FaResult<User> = async move { … }.await;
    if let Err(ref __e) = __result {
        tracing::Span::current().record("error.kind", __e.kind());
    }
    __result
}
```

Works on both `fn` and `async fn`. Safe to apply to functions returning any `Result` — the `error.kind` recording is silently skipped if the return type is not `Result`/`FaResult`.

**v1 limitation**: does not forward `tracing::instrument` arguments (`skip`, `name`, `level`, `fields`). For fine-grained control, use `#[tracing::instrument(...)]` directly.

### `init_logging(service_name, level)`

```rust
ferrum_core::init_logging("axon", "info");
// or respect RUST_LOG:
ferrum_core::init_logging("axon", "debug");  // RUST_LOG overrides this
```

- Writes to **stderr**
- Idempotent — safe to call multiple times (second call is a no-op)
- Must NOT be called after `init_telemetry` — both install the global subscriber

### `init_telemetry(service_name)` / `shutdown_telemetry(provider)`

```rust
// Inside an async context (init_telemetry requires Tokio for OTLP batch export)
let provider = ferrum_core::init_telemetry("my-service");

// … application runs …

// Before process exit — flushes buffered spans
ferrum_core::shutdown_telemetry(provider).await;
// or synchronously:
provider.shutdown().ok();
```

- Sets up JSON logging **and** OTel in one call
- Reads `OTEL_EXPORTER_OTLP_ENDPOINT`; falls back to stdout if unset
- Also sets `service.version` resource attribute from `CARGO_PKG_VERSION`
- OTLP transport: **HTTP/protobuf** (port 4318), not gRPC

---

## Design decisions

### Why four error variants instead of domain-specific ones?

Domain errors belong in domain crates (`PaymentError`, `WebhookError`, etc.). `FaError` is the *lingua franca* at service boundaries — the type that HTTP handlers, MCP servers, and gRPC handlers receive and map to status codes.

Four variants cover everything:
- `NotFound` → 404 / gRPC NOT_FOUND
- `Validation` → 400 / INVALID_ARGUMENT
- `External` → 502 / UNAVAILABLE
- `Internal` → 500 / INTERNAL

The HTTP/gRPC mapping lives in the framework layer, not here. `ferrum-core` has no Axum dependency.

### Why `FaError::Anyhow`?

`anyhow::Context` is the idiomatic way to attach human-readable context to errors in Rust. Excluding `anyhow` from `FaError` would force every callsite to write `.map_err(|e| FaError::Internal(e.to_string()))`, discarding the context chain. The `#[from] anyhow::Error` variant preserves the chain while allowing `?` propagation.

Trade-off accepted: `FaError` cannot be `Clone` or `PartialEq`. For an error type, this is correct — you should inspect the kind and message, not compare two errors for equality.

### Why a custom `FormatEvent` instead of `tracing_subscriber`'s built-in JSON?

`tracing_subscriber`'s `.json()` formatter emits fields named `timestamp`, `target`, `module_path`, `file`, and `line`. These names don't match what CloudWatch Logs Insights, Honeycomb, or Grafana Loki expect by default. The custom `FerrumFormatter` emits exactly `{"ts","level","svc","msg","span_id"}` — no surprise fields, no per-service variation.

### Why `init_telemetry` absorbs `init_logging`?

`tracing_subscriber`'s global dispatcher can only be set once per process. If both `init_logging` and `init_telemetry` called `.init()`, the second call would panic. `init_telemetry` composes both layers — the JSON formatter and the OTel bridge — in a single `.init()` call, so there is no ordering problem and no silent loss of either layer.

The rule: **if you call `init_telemetry`, do not also call `init_logging`.**

### Why HTTP/protobuf for OTLP instead of gRPC?

| | HTTP/proto | gRPC |
|---|---|---|
| Extra deps | reqwest (already universal) | tonic + h2 + tower |
| Works through AWS ALB | yes | requires special config |
| Collector compatibility | universal (port 4318) | universal (port 4317) |
| Binary size impact | minimal | ~2 MB |
| Per-span overhead | negligible | negligible |

For the span volumes ferrum services produce, the gRPC throughput advantage is irrelevant. HTTP wins on operational simplicity.

### Why `thiserror = "2"` when the GI crates use `"1"`?

`thiserror` 2.0 merged the companion `thiserror-impl` proc-macro into the main crate, shaving one entry from the dependency tree. Cargo resolves both `1.x` and `2.x` independently — they already coexist in the GI workspace's `Cargo.lock`. Downstream crates consuming `ferrum-core` do not need to upgrade their own `thiserror` version.

### Why `OtelTracerProvider` alias instead of `TracerProvider`?

The `opentelemetry` crate exports a *trait* named `TracerProvider`. The `opentelemetry_sdk` crate exports a *struct* named `TracerProvider`. When both are in scope, Rust sees an ambiguous import. The re-export alias `OtelTracerProvider` makes it unambiguous at the call site and signals clearly that this is a concrete SDK handle, not the abstract trait.

---

## What it can and cannot do

### Can do

- Provide a unified `FaError` / `FaResult<T>` type that composes across every ferrum crate via `?`
- Emit JSON logs with a guaranteed schema (`ts`, `level`, `svc`, `msg`, `span_id`) to stderr
- Export OTel spans over OTLP HTTP/proto to any compliant backend (Honeycomb, Jaeger, Grafana Tempo, OTel Collector)
- Record `error.kind` as an indexed span attribute via `#[instrument_fa]` — enables `GROUP BY error.kind` queries
- Fall back to stdout span export with no collector required (local dev, CI)
- Work in pure library crates with zero runtime overhead when `default-features = false`

### Cannot do

- Map errors to HTTP status codes — that lives in Axum `AppError` (deliberately no `axum` dep)
- Replace domain error types — `PaymentError`, `WebhookError`, etc. still live in their own crates; `ferrum-core` is the *target* of their `From` impls
- Send metrics (only traces + logs)
- Produce distributed trace context propagation headers automatically — that requires Axum middleware or `reqwest` middleware in the calling crate
- Forward custom `tracing::instrument` arguments from `#[instrument_fa]` (v1 limitation)
- Work with `async-std` or `smol` runtimes — OTLP batch export is hardwired to `opentelemetry_sdk::runtime::Tokio`

---

## How to migrate an existing crate

### Step 1 — Add the dependency

```toml
# For a domain library crate (no subscriber)
ferrum-core = { version = "1", default-features = false }

# For an application crate (logging only)
ferrum-core = "1"

# For an application crate with OTel
ferrum-core = { version = "1", features = ["otel"] }
```

### Step 2 — Add `From<YourError> for FaError`

```rust
// your_crate/src/error.rs
impl From<YourError> for ferrum_core::FaError {
    fn from(e: YourError) -> Self {
        match e {
            YourError::NotFound(m)  => ferrum_core::FaError::NotFound(m),
            YourError::BadInput(m)  => ferrum_core::FaError::Validation(m),
            YourError::Upstream(m)  => ferrum_core::FaError::external("upstream-svc", m),
            YourError::Internal(m)  => ferrum_core::FaError::Internal(m),
        }
    }
}
```

Feature-gate this if the crate should remain usable without `ferrum-core`:

```toml
ferrum-core = { version = "1", default-features = false, optional = true }

[features]
ferrum = ["dep:ferrum-core"]
```

### Step 3 — Replace the tracing subscriber setup

```rust
// Before
tracing_subscriber::registry()
    .with(EnvFilter::from_default_env())
    .with(fmt::layer().json())
    .init();

// After (logging only)
ferrum_core::init_logging("my-service", "info");

// After (with OTel)
let _provider = ferrum_core::init_telemetry("my-service");
```

### Step 4 — Add `#[instrument_fa]` to key functions

```rust
use ferrum_core::instrument_fa;

#[instrument_fa]
async fn process_payment(id: &str) -> FaResult<Receipt> { … }
```

---

## How to enhance ferrum-core

### Adding a new `FaError` variant

New variants are **breaking** if they affect match exhaustiveness for downstream code. Always bump the minor version and document in `CHANGELOG.md`. Prefer adding to `External { service }` semantics over new variants for domain-specific cases.

```rust
// In error.rs — add to the enum:
#[error("Conflict: {0}")]
Conflict(String),

// In kind():
Self::Conflict(_) => "Conflict",
```

### Adding `tracing::instrument` argument forwarding to `#[instrument_fa]` (v1.1 roadmap)

The macro in `ferrum-core-macros/src/lib.rs` currently ignores `_attr`. To support `#[instrument_fa(skip(self), name = "my_span")]`:

1. Parse `_attr` as a `syn::AttributeArgs` (or a custom struct with `syn::parse`)
2. Pass the parsed arguments through to the inner `#[tracing::instrument(...)]` emission in `expand_instrument_fa`
3. Merge user-supplied `fields(...)` with the auto-injected `error.kind = Empty`

### Adding a new structured log field

`FerrumFormatter::format_event` in `logging.rs` builds the JSON object. Add new always-present fields there:

```rust
let mut obj = serde_json::json!({
    "ts":    ts,
    "level": level,
    "svc":   self.service_name,
    "msg":   msg,
    // Add here, e.g.:
    "host":  hostname(),
});
```

If the field should only appear when a value is present, insert it after the base object using the `if let` pattern used for `span_id`.

### Supporting a different OTel exporter (e.g. gRPC / Jaeger)

`build_provider()` in `telemetry.rs` is the only place that constructs the exporter. Add a feature flag and an additional match arm:

```toml
# ferrum-core/Cargo.toml
otel-grpc = [
    "otel",
    "opentelemetry-otlp/grpc-tonic",
    "dep:tonic",
]
```

```rust
// telemetry.rs build_provider()
#[cfg(feature = "otel-grpc")]
Ok(endpoint) => {
    let exporter = opentelemetry_otlp::SpanExporter::builder()
        .with_tonic()
        .with_endpoint(endpoint)
        .build()?;
    OtelTracerProvider::builder()
        .with_batch_exporter(exporter, Tokio)
        // …
        .build()
}
```

### Adding metrics (OpenTelemetry)

`ferrum-core` currently only handles traces + logs. Adding metrics follows the same pattern as telemetry:

1. Add `opentelemetry-sdk`'s `metrics` feature + `opentelemetry-otlp`'s metrics feature behind a `metrics` feature flag
2. Create a `metrics.rs` module with `init_metrics(service_name) -> MeterProvider`
3. Return a guard type that calls `provider.shutdown()` on `Drop`
4. Document that `init_metrics` should be called alongside `init_telemetry`, not instead

---

## Testing

```bash
# Error types only (fastest, no OTel deps)
cargo test --no-default-features

# Logging + error types (default)
cargo test --features logging

# Full stack including OTel and proc-macro tests
cargo test --features otel

# Run the example (prints structured JSON to stderr)
cargo run --example basic_usage --features logging

# Run with OTel stdout exporter
cargo run --example basic_usage --features otel
```

### Test isolation note

The global `tracing` subscriber can only be initialised once per process. Tests in `logging_tests.rs` avoid this by spawning `basic_usage` as a subprocess and capturing its stderr. This is the canonical approach for testing subscriber output — do not try to share a subscriber across `#[test]` functions.

---

## Versioning

`ferrum-core` and `ferrum-core-macros` share a version and are always released together.

| Change type | Version bump | Notice required |
|---|---|---|
| New public item (additive) | minor (`1.x → 1.x+1`) | none |
| Bug fix / doc improvement | patch (`1.x.y → 1.x.y+1`) | none |
| Rename / remove public item | **major** (`1.x → 2.0.0`) | **2 weeks in CHANGELOG** |
| JSON log schema field change | **major** | **2 weeks in CHANGELOG** |

Downstream crates pin:

```toml
ferrum-core = "1"   # minor-compatible — gets new features automatically
```

### Publishing order

`ferrum-core-macros` must be published **first** — the library depends on it and crates.io resolves dependencies at publish time.

```bash
cargo publish --package ferrum-core-macros
sleep 90   # wait for crates.io indexing
cargo publish --package ferrum-core
git tag -s v1.0.0 -m "ferrum-core 1.0.0"
```

---

## License

MIT — see [LICENSE-MIT](LICENSE-MIT).
