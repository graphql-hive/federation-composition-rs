//! The JSONSelection language used by connector declarations.

mod parser;
mod shape;
mod template;
#[cfg(test)]
mod tests;

use serde_json::Value;

pub use super::expand::FieldSet;
use super::ConnectVersion;
pub use parser::ParseError;
pub(crate) use parser::MAX_DEPTH;
pub use shape::{OutputShape, VariablePath};
pub use template::{has_dot_segments, validate_http_origin, Part, StringTemplate, UrlKind, URL_COMPONENT, URL_TEXT};

/// A connector mapping parsed for its declared Connect specification version. The syntax tree
/// is public so that Hive Router can evaluate it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selection(pub Expr);

/// A JSONSelection expression.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Expr {
    /// A JSON literal, such as `'text'`, `1` or `null`.
    Literal(Value),
    /// An array literal, such as `[a, b]`.
    Array(Vec<Expr>),
    /// A selection set that reads from the current value, binds `$` to it, and maps over lists.
    Fields(Vec<Member>),
    /// An object literal, such as `{ id: $.id }`, which does not rebind `$` or map over lists.
    Object(Vec<Member>),
    /// An object literal in the comma-separated syntax of Connect versions before v0.3.
    LegacyObject(Vec<Member>),
    /// A path with its head, steps, and an optional selection set applied to the result.
    Path(Head, Vec<Step>, Option<Vec<Member>>),
    /// Operands joined by one coalescing operator, such as `a ?? b ?? c`.
    Coalesce(Coalesce, Vec<Expr>),
}

/// A member of a selection set or object literal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    /// The output key. `None` for spreads and for an anonymous expression.
    pub name: Option<String>,
    /// Whether the member is written as `...expr`.
    pub explicit_spread: bool,
    /// The expression that produces the value.
    pub value: Expr,
}

/// The start of a path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Head {
    /// A key of `$`, such as `id`.
    Key(String),
    /// `$`, the current selection input.
    Dollar,
    /// `@`, the value the enclosing method is applied to.
    At,
    /// A variable such as `$args`, without its `$` prefix.
    Variable(String),
    /// A parenthesized expression, `$(expr)`.
    Expression(Box<Expr>),
    /// A literal followed by steps, such as `'a'->echo(@)`.
    Literal(Box<Expr>),
}

/// A step of a path after its head.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// A key access, such as `.id`.
    Key(String),
    /// The optional marker `?`, which stops the path on null.
    Optional,
    /// A known arrow method with its arguments, if parenthesized.
    Method(Method, Option<Vec<Expr>>),
    /// An arrow method this implementation doesn't know, which fails when evaluated.
    UnknownMethod(String, Option<Vec<Expr>>),
}

/// A coalescing operator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Coalesce {
    /// `??`, which skips null and missing operands.
    Null,
    /// `?!`, which skips only missing operands.
    Missing,
}

/// A known arrow method, such as `->map`.
#[allow(missing_docs)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, strum::EnumString, strum::IntoStaticStr)]
#[strum(serialize_all = "camelCase")]
pub enum Method {
    As,
    Echo,
    Map,
    Match,
    First,
    Last,
    Slice,
    Size,
    Entries,
    Get,
    JoinNotNull,
    Filter,
    Find,
    Eq,
    Ne,
    Gt,
    Gte,
    Lt,
    Lte,
    Not,
    And,
    Or,
    In,
    Contains,
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    ToString,
    ParseInt,
    JsonParse,
    JsonStringify,
    Encode,
    Decode,
    KeysToCamelCase,
    KeysToCamelCaseDeep,
    Split,
    Trim,
    TrimStart,
    TrimEnd,
    WithError,
    WithWarning,
}
