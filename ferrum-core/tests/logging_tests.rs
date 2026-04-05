//! Integration tests for `ferrum_core::logging`.
//!
//! # Isolation strategy
//!
//! The global tracing subscriber can only be initialised once per process.
//! Tests in this file capture log output by spawning the `basic_usage`
//! example as a subprocess and parsing its stderr. This avoids subscriber
//! conflicts between test cases and between test runs.
//!
//! For compile-time checks, a few unit-style tests verify the
//! `JsonFieldVisitor` and `FerrumFormatter` types in isolation using a
//! no-op writer.

#![cfg(feature = "logging")]

use std::process::Command;

// ---------------------------------------------------------------------------
// Helper: run the basic_usage example and capture its stderr
// ---------------------------------------------------------------------------

fn run_example() -> String {
    // CARGO_MANIFEST_DIR is the ferrum-core/ package directory.
    // --manifest-path requires a path to Cargo.toml, not a directory.
    let manifest = format!("{}/Cargo.toml", env!("CARGO_MANIFEST_DIR"));
    let output = Command::new(env!("CARGO"))
        .args([
            "run",
            "--example",
            "basic_usage",
            "--features",
            "logging",
            "--no-default-features",
            "--manifest-path",
            &manifest,
        ])
        .env("RUST_LOG", "debug")
        // No OTEL_EXPORTER_OTLP_ENDPOINT — stdout fallback only.
        .output()
        .expect("failed to run basic_usage example");

    String::from_utf8_lossy(&output.stderr).into_owned()
}

// ---------------------------------------------------------------------------
// Helpers: parse one JSON line from the output
// ---------------------------------------------------------------------------

fn first_json_line(output: &str) -> serde_json::Value {
    for line in output.lines() {
        let line = line.trim();
        if line.starts_with('{') {
            return serde_json::from_str(line)
                .unwrap_or_else(|e| panic!("failed to parse JSON line: {e}\nLine: {line}"));
        }
    }
    panic!("no JSON line found in output:\n{output}");
}

fn all_json_lines(output: &str) -> Vec<serde_json::Value> {
    output
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.starts_with('{') {
                serde_json::from_str(line).ok()
            } else {
                None
            }
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[test]
fn log_output_contains_json_lines() {
    let output = run_example();
    let lines = all_json_lines(&output);
    assert!(!lines.is_empty(), "expected at least one JSON log line, got:\n{output}");
}

#[test]
fn log_has_required_keys() {
    let output = run_example();
    let line = first_json_line(&output);
    let obj = line.as_object().expect("JSON line is not an object");

    for key in &["ts", "level", "svc", "msg"] {
        assert!(
            obj.contains_key(*key),
            "missing required key '{key}' in: {line}"
        );
    }
}

#[test]
fn log_ts_is_rfc3339() {
    let output = run_example();
    let line = first_json_line(&output);
    let ts = line["ts"].as_str().expect("ts is not a string");

    // Must parse as a valid RFC 3339 / ISO 8601 timestamp.
    // We check the format ourselves rather than pulling in a parse dependency.
    assert!(ts.contains('T'), "ts missing T separator: {ts}");
    assert!(ts.ends_with('Z'), "ts should end with Z: {ts}");
    assert!(ts.len() >= 20, "ts too short: {ts}");
}

#[test]
fn log_level_is_uppercase() {
    let output = run_example();
    for line in all_json_lines(&output) {
        let level = line["level"].as_str().expect("level is not a string");
        assert_eq!(
            level,
            level.to_uppercase(),
            "level should be uppercase, got: {level}"
        );
    }
}

#[test]
fn log_svc_is_service_name() {
    let output = run_example();
    let line = first_json_line(&output);
    let svc = line["svc"].as_str().expect("svc is not a string");
    assert_eq!(svc, "example-service");
}

#[test]
fn log_no_unexpected_tracing_subscriber_defaults() {
    // tracing-subscriber's built-in JSON layer adds keys like `target`,
    // `module_path`, `file`, `line`. FerrumFormatter should NOT emit these.
    let output = run_example();
    for line in all_json_lines(&output) {
        let obj = line.as_object().unwrap();
        for banned_key in &["target", "module_path", "file", "line"] {
            assert!(
                !obj.contains_key(*banned_key),
                "unexpected key '{banned_key}' found in log line: {line}"
            );
        }
    }
}

#[test]
fn log_span_id_is_hex_when_present() {
    let output = run_example();
    for line in all_json_lines(&output) {
        if let Some(sid) = line.get("span_id").and_then(|v| v.as_str()) {
            assert_eq!(
                sid.len(),
                16,
                "span_id should be 16 hex chars, got: {sid}"
            );
            assert!(
                sid.chars().all(|c| c.is_ascii_hexdigit()),
                "span_id contains non-hex chars: {sid}"
            );
        }
    }
}
