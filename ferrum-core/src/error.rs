//! Unified error type for all ferrum-compatible crates.
//!
//! # Design goals
//!
//! - Covers the four universal error categories — not-found, validation,
//!   external-service, internal — so HTTP framework layers (Axum, etc.) can
//!   map them to status codes without coupling ferrum-core to any framework.
//! - Wraps [`anyhow::Error`] transparently so library code using
//!   `anyhow::Context` can propagate errors with `?` without losing context.
//! - Exposes [`FaError::kind`] so [`macro@crate::instrument_fa`] can record
//!   the variant name as a span attribute without runtime allocation.
//!
//! # Quick start
//!
//! ```rust
//! use ferrum_core::{FaError, FaResult, IntoFaResult};
//!
//! fn find_user(id: &str) -> FaResult<String> {
//!     if id.is_empty() {
//!         return Err(FaError::Validation("id must not be empty".into()));
//!     }
//!     // Downstream service error via extension trait
//!     call_db(id).fa_external("postgres")
//! }
//!
//! fn call_db(_id: &str) -> Result<String, std::io::Error> {
//!     Ok("alice".into())
//! }
//! ```

use std::fmt;

/// The canonical error type for all ferrum-compatible crates.
///
/// Variants cover the four universal failure categories. The `Anyhow` variant
/// is an escape hatch for code that already uses [`anyhow::Context`] chains.
///
/// **Note**: `FaError` does not implement `Clone` or `PartialEq` because
/// [`anyhow::Error`] does not. This is intentional for an error type.
#[derive(Debug, thiserror::Error)]
pub enum FaError {
    /// A requested resource could not be found.
    #[error("Not found: {0}")]
    NotFound(String),

    /// Input data failed validation.
    #[error("Validation: {0}")]
    Validation(String),

    /// An upstream external service returned an error.
    #[error("External service: {service} \u{2014} {message}")]
    External {
        /// Short identifier for the service (e.g. `"stripe"`, `"postgres"`).
        service: String,
        /// Human-readable description of what went wrong.
        message: String,
    },

    /// An unexpected internal error. Use when a string message sufficiently
    /// describes the failure and creating a new variant is unwarranted.
    #[error("Internal: {0}")]
    Internal(String),

    /// Transparent wrapper for [`anyhow::Error`].
    ///
    /// Allows `?` propagation from `anyhow::Result<T>` and from any code that
    /// attaches context via [`anyhow::Context`].
    #[error(transparent)]
    Anyhow(#[from] anyhow::Error),
}

impl FaError {
    /// Returns the variant name as a `&'static str`.
    ///
    /// Called by [`macro@crate::instrument_fa`] to record `error.kind` as a
    /// span attribute on `Err` return. Using `&'static str` avoids allocation
    /// on every error path.
    ///
    /// ```rust
    /// use ferrum_core::FaError;
    ///
    /// assert_eq!(FaError::NotFound("x".into()).kind(), "NotFound");
    /// assert_eq!(FaError::Validation("bad".into()).kind(), "Validation");
    /// ```
    pub fn kind(&self) -> &'static str {
        match self {
            Self::NotFound(_)     => "NotFound",
            Self::Validation(_)   => "Validation",
            Self::External { .. } => "External",
            Self::Internal(_)     => "Internal",
            Self::Anyhow(_)       => "Anyhow",
        }
    }

    /// Ergonomic constructor for the [`FaError::External`] variant.
    ///
    /// ```rust
    /// use ferrum_core::FaError;
    ///
    /// let e = FaError::external("stripe", "rate limit exceeded");
    /// assert_eq!(e.kind(), "External");
    /// ```
    pub fn external(service: impl Into<String>, message: impl fmt::Display) -> Self {
        Self::External {
            service: service.into(),
            message: message.to_string(),
        }
    }

    /// Returns `true` for variants that represent a client-side mistake
    /// ([`FaError::NotFound`] and [`FaError::Validation`]).
    ///
    /// Framework layers use this to choose 4xx vs 5xx without knowing about
    /// the specific variant. `ferrum-core` itself has no HTTP dependency.
    ///
    /// ```rust
    /// use ferrum_core::FaError;
    ///
    /// assert!(FaError::NotFound("x".into()).is_client_error());
    /// assert!(FaError::Validation("bad".into()).is_client_error());
    /// assert!(!FaError::Internal("oops".into()).is_client_error());
    /// ```
    pub fn is_client_error(&self) -> bool {
        matches!(self, Self::NotFound(_) | Self::Validation(_))
    }
}

// ---------------------------------------------------------------------------
// From impls for common std error types
// ---------------------------------------------------------------------------

impl From<std::io::Error> for FaError {
    fn from(e: std::io::Error) -> Self {
        Self::Internal(e.to_string())
    }
}

impl From<std::num::ParseIntError> for FaError {
    fn from(e: std::num::ParseIntError) -> Self {
        Self::Validation(e.to_string())
    }
}

impl From<std::num::ParseFloatError> for FaError {
    fn from(e: std::num::ParseFloatError) -> Self {
        Self::Validation(e.to_string())
    }
}

// ---------------------------------------------------------------------------
// Result alias
// ---------------------------------------------------------------------------

/// Canonical result type alias used throughout the ferrum ecosystem.
///
/// ```rust
/// use ferrum_core::{FaError, FaResult};
///
/// fn parse_id(s: &str) -> FaResult<u64> {
///     s.parse::<u64>().map_err(|e| FaError::Validation(e.to_string()))
/// }
/// ```
pub type FaResult<T> = Result<T, FaError>;

// ---------------------------------------------------------------------------
// Extension trait
// ---------------------------------------------------------------------------

/// Converts any `Result<T, E: Display>` into [`FaResult<T>`] without an
/// explicit [`From`] impl.
///
/// This avoids the orphan-rule problem and the ambiguity created by adding a
/// second blanket `From` impl alongside `From<anyhow::Error>`.
///
/// ```rust
/// use ferrum_core::{FaResult, IntoFaResult};
///
/// fn risky() -> Result<String, std::io::Error> { Ok("hi".into()) }
///
/// fn run() -> FaResult<String> {
///     risky().fa_internal("reading config file")
/// }
/// ```
pub trait IntoFaResult<T> {
    /// Wrap the `Err` value as [`FaError::Internal`] with the given context.
    fn fa_internal(self, ctx: impl Into<String>) -> FaResult<T>;

    /// Wrap the `Err` value as [`FaError::External`] for the named service.
    fn fa_external(self, service: impl Into<String>) -> FaResult<T>;
}

impl<T, E: fmt::Display> IntoFaResult<T> for Result<T, E> {
    fn fa_internal(self, ctx: impl Into<String>) -> FaResult<T> {
        self.map_err(|e| FaError::Internal(format!("{}: {e}", ctx.into())))
    }

    fn fa_external(self, service: impl Into<String>) -> FaResult<T> {
        self.map_err(|e| FaError::external(service, e))
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kind_not_found() {
        assert_eq!(FaError::NotFound("x".into()).kind(), "NotFound");
    }

    #[test]
    fn kind_validation() {
        assert_eq!(FaError::Validation("bad".into()).kind(), "Validation");
    }

    #[test]
    fn kind_external() {
        assert_eq!(FaError::external("svc", "msg").kind(), "External");
    }

    #[test]
    fn kind_internal() {
        assert_eq!(FaError::Internal("oops".into()).kind(), "Internal");
    }

    #[test]
    fn kind_anyhow() {
        let e: FaError = anyhow::anyhow!("something").into();
        assert_eq!(e.kind(), "Anyhow");
    }

    #[test]
    fn is_client_error_true_for_not_found() {
        assert!(FaError::NotFound("x".into()).is_client_error());
    }

    #[test]
    fn is_client_error_true_for_validation() {
        assert!(FaError::Validation("bad".into()).is_client_error());
    }

    #[test]
    fn is_client_error_false_for_external() {
        assert!(!FaError::external("svc", "msg").is_client_error());
    }

    #[test]
    fn is_client_error_false_for_internal() {
        assert!(!FaError::Internal("oops".into()).is_client_error());
    }

    #[test]
    fn is_client_error_false_for_anyhow() {
        let e: FaError = anyhow::anyhow!("x").into();
        assert!(!e.is_client_error());
    }

    #[test]
    fn display_not_found() {
        assert_eq!(FaError::NotFound("item-1".into()).to_string(), "Not found: item-1");
    }

    #[test]
    fn display_validation() {
        assert_eq!(FaError::Validation("empty".into()).to_string(), "Validation: empty");
    }

    #[test]
    fn display_external() {
        let e = FaError::external("stripe", "rate limit");
        assert_eq!(e.to_string(), "External service: stripe \u{2014} rate limit");
    }

    #[test]
    fn display_internal() {
        assert_eq!(FaError::Internal("db conn".into()).to_string(), "Internal: db conn");
    }

    #[test]
    fn from_io_error_gives_internal() {
        let io = std::io::Error::new(std::io::ErrorKind::NotFound, "no such file");
        let fa: FaError = io.into();
        assert_eq!(fa.kind(), "Internal");
    }

    #[test]
    fn from_parse_int_error_gives_validation() {
        let e = "notanumber".parse::<i64>().unwrap_err();
        let fa: FaError = e.into();
        assert_eq!(fa.kind(), "Validation");
    }

    #[test]
    fn from_parse_float_error_gives_validation() {
        let e = "notafloat".parse::<f64>().unwrap_err();
        let fa: FaError = e.into();
        assert_eq!(fa.kind(), "Validation");
    }

    #[test]
    fn into_fa_result_fa_internal() {
        let result: Result<(), std::io::Error> =
            Err(std::io::Error::new(std::io::ErrorKind::Other, "disk full"));
        let fa = result.fa_internal("writing log");
        let err = fa.unwrap_err();
        assert_eq!(err.kind(), "Internal");
        assert!(err.to_string().contains("writing log"));
        assert!(err.to_string().contains("disk full"));
    }

    #[test]
    fn into_fa_result_fa_external() {
        let result: Result<(), &str> = Err("connection refused");
        let fa = result.fa_external("redis");
        let err = fa.unwrap_err();
        assert_eq!(err.kind(), "External");
        assert!(err.to_string().contains("redis"));
        assert!(err.to_string().contains("connection refused"));
    }

    #[test]
    fn fa_result_ok_passthrough() {
        let r: Result<i32, &str> = Ok(42);
        assert_eq!(r.fa_internal("ctx").unwrap(), 42);
    }

    #[test]
    fn external_constructor_fields() {
        let FaError::External { service, message } = FaError::external("pg", "timeout") else {
            panic!("expected External variant");
        };
        assert_eq!(service, "pg");
        assert_eq!(message, "timeout");
    }
}
