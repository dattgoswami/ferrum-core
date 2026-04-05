# Changelog

All notable changes to `ferrum-core` are documented here.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).
This project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [1.0.0] — 2026-04-04

### Added

- `FaError` — unified error enum with `NotFound`, `Validation`, `External`, `Internal`, and `Anyhow` variants
- `FaResult<T>` — type alias for `Result<T, FaError>`
- `FaError::kind()` — returns variant name as `&'static str` for span attribute recording
- `FaError::external(service, message)` — ergonomic constructor for `External` variant
- `FaError::is_client_error()` — returns `true` for `NotFound` and `Validation` (maps to HTTP 4xx)
- `IntoFaResult` extension trait — `.fa_internal(ctx)` and `.fa_external(service)` on any `Result<T, E: Display>`
- `From` impls for `std::io::Error`, `ParseIntError`, `ParseFloatError`
- `init_logging(service_name, level)` — structured JSON logging (feature = `logging`, default)
  - Schema: `{"ts":"...","level":"INFO","svc":"...","msg":"...","span_id":"..."}`
  - Custom `FerrumFormatter` — field names differ from tracing-subscriber defaults
  - `OnceLock`-guarded — idempotent, safe to call in tests
- `init_telemetry(service_name)` — OTel + logging in one call (feature = `otel`)
  - OTLP HTTP/protobuf batch exporter when `OTEL_EXPORTER_OTLP_ENDPOINT` is set
  - Stdout span exporter fallback (no runtime required)
  - Returns `TracerProvider` for explicit shutdown
- `shutdown_telemetry(provider)` — async flush before process exit
- `#[instrument_fa]` proc-macro attribute
  - Wraps function with `#[tracing::instrument(err, fields(error.kind = Empty))]`
  - Records `error.kind = <variant name>` on `Err` return for `Result`-returning functions
  - Works on both `fn` and `async fn`
- `tracing` re-export for downstream convenience

### Versioning policy

- `ferrum-core` and `ferrum-core-macros` are always released together with the same version
- Downstream crates pin `ferrum-core = "1"` (minor-compatible)
- Breaking changes require a `2.0.0` bump and a **2-week** deprecation notice in this file

[Unreleased]: https://github.com/dattgoswami/ferrum-core/compare/v1.0.0...HEAD
[1.0.0]: https://github.com/dattgoswami/ferrum-core/releases/tag/v1.0.0
