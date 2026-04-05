//! Integration tests for `ferrum_core::error`.
//!
//! These tests verify the public API surface of `FaError` and `FaResult`
//! without touching logging or telemetry, so they run under all feature
//! combinations including `--no-default-features`.

use ferrum_core::{FaError, FaResult, IntoFaResult};

// ---------------------------------------------------------------------------
// kind()
// ---------------------------------------------------------------------------

#[test]
fn kind_not_found() {
    assert_eq!(FaError::NotFound("x".into()).kind(), "NotFound");
}

#[test]
fn kind_validation() {
    assert_eq!(FaError::Validation("bad input".into()).kind(), "Validation");
}

#[test]
fn kind_external() {
    assert_eq!(FaError::external("stripe", "rate limit").kind(), "External");
}

#[test]
fn kind_internal() {
    assert_eq!(FaError::Internal("db gone".into()).kind(), "Internal");
}

#[test]
fn kind_anyhow() {
    let e: FaError = anyhow::anyhow!("something exploded").into();
    assert_eq!(e.kind(), "Anyhow");
}

// ---------------------------------------------------------------------------
// Display
// ---------------------------------------------------------------------------

#[test]
fn display_not_found() {
    let msg = FaError::NotFound("order-99".into()).to_string();
    assert_eq!(msg, "Not found: order-99");
}

#[test]
fn display_validation() {
    let msg = FaError::Validation("must be positive".into()).to_string();
    assert_eq!(msg, "Validation: must be positive");
}

#[test]
fn display_external() {
    let msg = FaError::external("stripe", "card declined").to_string();
    // em-dash separator
    assert!(msg.contains("stripe"), "missing service name");
    assert!(msg.contains("card declined"), "missing message");
}

#[test]
fn display_internal() {
    let msg = FaError::Internal("oom".into()).to_string();
    assert_eq!(msg, "Internal: oom");
}

// ---------------------------------------------------------------------------
// From impls
// ---------------------------------------------------------------------------

#[test]
fn from_anyhow_gives_anyhow_variant() {
    let e: FaError = anyhow::anyhow!("context chain").into();
    assert_eq!(e.kind(), "Anyhow");
}

#[test]
fn from_anyhow_context_preserves_message() {
    use anyhow::Context;
    let result: anyhow::Result<()> = Err(anyhow::anyhow!("root cause")).context("high level");
    let e: FaError = result.unwrap_err().into();
    assert!(e.to_string().contains("high level"));
}

#[test]
fn from_io_error_gives_internal() {
    let io = std::io::Error::new(std::io::ErrorKind::PermissionDenied, "denied");
    let fa: FaError = io.into();
    assert_eq!(fa.kind(), "Internal");
    assert!(fa.to_string().contains("denied"));
}

#[test]
fn from_parse_int_gives_validation() {
    let e: std::num::ParseIntError = "not-a-number".parse::<i32>().unwrap_err();
    let fa: FaError = e.into();
    assert_eq!(fa.kind(), "Validation");
}

#[test]
fn from_parse_float_gives_validation() {
    let e: std::num::ParseFloatError = "not-a-float".parse::<f64>().unwrap_err();
    let fa: FaError = e.into();
    assert_eq!(fa.kind(), "Validation");
}

// ---------------------------------------------------------------------------
// external() constructor
// ---------------------------------------------------------------------------

#[test]
fn external_constructor_sets_fields() {
    let e = FaError::external("pg", "timeout after 5s");
    let FaError::External { service, message } = e else {
        panic!("expected External variant");
    };
    assert_eq!(service, "pg");
    assert_eq!(message, "timeout after 5s");
}

#[test]
fn external_constructor_accepts_display_for_message() {
    // Ensure Display types work, not just &str
    let e = FaError::external("redis", std::io::Error::new(std::io::ErrorKind::Other, "conn reset"));
    assert_eq!(e.kind(), "External");
}

// ---------------------------------------------------------------------------
// is_client_error()
// ---------------------------------------------------------------------------

#[test]
fn is_client_error_true_not_found() {
    assert!(FaError::NotFound("x".into()).is_client_error());
}

#[test]
fn is_client_error_true_validation() {
    assert!(FaError::Validation("x".into()).is_client_error());
}

#[test]
fn is_client_error_false_external() {
    assert!(!FaError::external("svc", "msg").is_client_error());
}

#[test]
fn is_client_error_false_internal() {
    assert!(!FaError::Internal("x".into()).is_client_error());
}

#[test]
fn is_client_error_false_anyhow() {
    let e: FaError = anyhow::anyhow!("x").into();
    assert!(!e.is_client_error());
}

// ---------------------------------------------------------------------------
// FaResult type alias
// ---------------------------------------------------------------------------

#[test]
fn fa_result_ok_is_ok() {
    let r: FaResult<i32> = Ok(42);
    assert_eq!(r.unwrap(), 42);
}

#[test]
fn fa_result_err_carries_fa_error() {
    let r: FaResult<i32> = Err(FaError::Internal("bad".into()));
    assert_eq!(r.unwrap_err().kind(), "Internal");
}

// ---------------------------------------------------------------------------
// IntoFaResult extension trait
// ---------------------------------------------------------------------------

#[test]
fn into_fa_result_fa_internal_on_err() {
    let r: Result<(), &str> = Err("disk full");
    let fa = r.fa_internal("writing output file");
    let err = fa.unwrap_err();
    assert_eq!(err.kind(), "Internal");
    let msg = err.to_string();
    assert!(msg.contains("writing output file"), "context missing: {msg}");
    assert!(msg.contains("disk full"), "root cause missing: {msg}");
}

#[test]
fn into_fa_result_fa_external_on_err() {
    let r: Result<(), &str> = Err("503 service unavailable");
    let fa = r.fa_external("upstream-api");
    let err = fa.unwrap_err();
    assert_eq!(err.kind(), "External");
    let msg = err.to_string();
    assert!(msg.contains("upstream-api"), "service name missing: {msg}");
    assert!(msg.contains("503"), "error text missing: {msg}");
}

#[test]
fn into_fa_result_ok_passthrough() {
    let r: Result<u32, &str> = Ok(7);
    assert_eq!(r.fa_internal("ctx").unwrap(), 7);
}

#[test]
fn into_fa_result_fa_external_ok_passthrough() {
    let r: Result<u32, &str> = Ok(99);
    assert_eq!(r.fa_external("svc").unwrap(), 99);
}
