//! The JSONSelection language used by connector declarations.

mod parser;
mod shape;
mod syntax;
mod template;
#[cfg(test)]
mod tests;

pub use super::expand::FieldSet;
use super::ConnectVersion;
pub use parser::ParseError;
pub(crate) use parser::MAX_DEPTH;
pub use shape::{OutputShape, ShapeError, VariablePath};
use syntax::{Coalesce, Expr, Head, Literal, Member, Method, Step};
pub(crate) use template::{expression_end, UNTERMINATED};
pub use template::{has_dot_segments, validate_http_origin, StringTemplate, UrlKind, URL_COMPONENT};

/// A connector mapping parsed for its declared Connect specification version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selection(#[doc(hidden)] pub Expr);

/// Internals for Hive Router, which evaluates the parsed mappings. **Not part of the public
/// API**: anything here can change or disappear in any release, so pin an exact version.
#[doc(hidden)]
pub mod __internal {
    pub use super::syntax::{Coalesce, Expr, Head, Literal, Member, Method, Step};
    pub use super::template::{Part, URL_TEXT};
}
