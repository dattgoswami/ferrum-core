//! Proc-macro crate for `ferrum-core`.
//!
//! Provides the `#[instrument_fa]` attribute macro. Do not depend on this
//! crate directly — use `ferrum-core` instead, which re-exports the macro.

use proc_macro::TokenStream;
use proc_macro2::TokenStream as TokenStream2;
use quote::quote;
use syn::{
    parse_macro_input, GenericArgument, ItemFn, PathArguments, ReturnType, Type,
};

/// A tracing instrument wrapper tuned for [`ferrum_core::FaError`].
///
/// Applying `#[instrument_fa]` to a function:
///
/// 1. Wraps it with `#[tracing::instrument(err, fields(error.kind = Empty))]`
///    so a new span is created for every call and errors are recorded as span
///    events automatically.
/// 2. For functions that return `Result<_, FaError>` (or the `FaResult<_>`
///    alias), injects a post-call inspection that records
///    `error.kind = <variant name>` as a span **attribute**. This is distinct
///    from the `err` event logged by `tracing::instrument` — the attribute
///    makes the error kind filterable in OTel backends.
///
/// # Limitations (v1)
///
/// - Does not forward custom `tracing::instrument` arguments (`skip`, `name`,
///   `level`, `fields`). Use `#[tracing::instrument(...)]` directly when you
///   need fine-grained control.
/// - Return-type detection is syntactic: the macro looks for path segments
///   named `Result` or `FaResult`. If you alias the type under a different
///   name, the `error.kind` recording is silently skipped (the span is still
///   created).
///
/// # Examples
///
/// ```rust,ignore
/// use ferrum_core::{FaError, FaResult, instrument_fa};
///
/// #[instrument_fa]
/// async fn fetch(id: &str) -> FaResult<String> {
///     if id.is_empty() {
///         return Err(FaError::Validation("id empty".into()));
///     }
///     Ok(format!("found:{id}"))
/// }
///
/// #[instrument_fa]
/// fn parse_count(s: &str) -> FaResult<usize> {
///     s.parse::<usize>().map_err(|e| FaError::Validation(e.to_string()))
/// }
/// ```
#[proc_macro_attribute]
pub fn instrument_fa(_attr: TokenStream, item: TokenStream) -> TokenStream {
    let input = parse_macro_input!(item as ItemFn);
    expand_instrument_fa(input)
        .unwrap_or_else(|e| e.into_compile_error())
        .into()
}

fn expand_instrument_fa(input: ItemFn) -> Result<TokenStream2, syn::Error> {
    let attrs  = &input.attrs;
    let vis    = &input.vis;
    let sig    = &input.sig;
    let body   = &input.block;
    let is_async = sig.asyncness.is_some();
    let returns_result = return_type_is_result(&sig.output);

    // Extract the return type token stream for explicit annotation.
    // This resolves type-inference failures that occur when the function body
    // is wrapped in a block without a known return type (e.g., `Ok(x)` can't
    // infer `E` without it).
    let ret_ty: TokenStream2 = match &sig.output {
        ReturnType::Default => quote! { () },
        ReturnType::Type(_, ty) => quote! { #ty },
    };

    // Build the (optionally error-inspecting) function body.
    let new_body: TokenStream2 = if returns_result {
        if is_async {
            quote! {
                {
                    let __fa_result: #ret_ty = (async move { #body }).await;
                    if let Err(ref __fa_err) = __fa_result {
                        ::tracing::Span::current()
                            .record("error.kind", __fa_err.kind());
                    }
                    __fa_result
                }
            }
        } else {
            quote! {
                {
                    let __fa_result: #ret_ty = { #body };
                    if let Err(ref __fa_err) = __fa_result {
                        ::tracing::Span::current()
                            .record("error.kind", __fa_err.kind());
                    }
                    __fa_result
                }
            }
        }
    } else {
        // Not a Result — just wrap the body unchanged.
        quote! { #body }
    };

    // Declare `error.kind` as an empty field so `.record()` works at runtime.
    // `tracing::instrument` requires fields to be pre-declared in the span
    // metadata; recording an undeclared field is a silent no-op.
    let instrument_attr = if returns_result {
        quote! {
            #[::tracing::instrument(err, fields(error.kind = ::tracing::field::Empty))]
        }
    } else {
        quote! {
            #[::tracing::instrument]
        }
    };

    Ok(quote! {
        #(#attrs)*
        #instrument_attr
        #vis #sig {
            #new_body
        }
    })
}

/// Returns `true` if the return type looks like `Result<_, _>` or `FaResult<_>`.
///
/// Detection is purely syntactic — we walk the outermost path segments.
fn return_type_is_result(output: &ReturnType) -> bool {
    match output {
        ReturnType::Default => false,
        ReturnType::Type(_, ty) => type_is_result(ty),
    }
}

fn type_is_result(ty: &Type) -> bool {
    match ty {
        Type::Path(tp) => {
            // Accept any path whose last segment is "Result" or "FaResult".
            if let Some(seg) = tp.path.segments.last() {
                let name = seg.ident.to_string();
                if name == "Result" || name == "FaResult" {
                    return true;
                }
                // Handle `std::result::Result` via full path.
                if name == "Result" {
                    return true;
                }
            }

            // Walk generic arguments: handle `Pin<Box<dyn Future<Output = FaResult<T>>>>`
            // (rare, but correct to handle).
            if let Some(seg) = tp.path.segments.last() {
                if let PathArguments::AngleBracketed(ab) = &seg.arguments {
                    return ab.args.iter().any(|arg| {
                        if let GenericArgument::Type(inner) = arg {
                            type_is_result(inner)
                        } else {
                            false
                        }
                    });
                }
            }
            false
        }
        Type::Paren(tp) => type_is_result(&tp.elem),
        _ => false,
    }
}
