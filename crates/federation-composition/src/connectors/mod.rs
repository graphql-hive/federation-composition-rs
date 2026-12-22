//! Apollo Connectors declarations and JSONSelection mappings for GraphQL federation.
//!
//! Composition and [Hive Router](https://github.com/graphql-hive/router) use this module to
//! validate and expand Apollo Connectors. Hive Router evaluates the parsed JSONSelection
//! mappings itself, walking their syntax tree through the hidden `mapping::__internal` module,
//! which is not a stable API.
//!
//! `Source::compile` and `Connector::compile` take directive arguments as an [`Argument`] object and
//! return typed declarations or a diagnostic with a validation code, message, and argument
//! location when available. The `mapping` module parses selections and URL and header templates.
//!
//! For composition, call `validate(&schema, directives.clone())` with the local `SubgraphSchema`
//! and `validation::Directives` containing the original directive arguments in declaration order.
//! The returned `ValidationResult` contains diagnostics and, unless there are errors, compiled
//! sources and connectors in declaration order. Warnings do not prevent expansion.
//!
//! After validation succeeds, call `validation::check_runtime(&schema, &directives)`. Each
//! returned diagnostic prevents composition. Hive Router and Hive composition with Apollo
//! Connectors support reject URLs that are not valid absolute HTTP(S) URLs after resolution or
//! contain dot segments, reserved headers such as `accept-encoding`, `proxy-connection` and other
//! hop-by-hop headers, a `batch.maxSize` that is not positive, and unknown sources even on
//! requestless connectors. The router checks dynamic origins after rendering.
//!
//! For `Expansion`, insert each source returned by `validate` into `schema.sources` by name and
//! assign the connectors to `schema.connectors` in order, wrapping each model in `Arc`. Report
//! expansion errors before composing the synthetic subgraphs.
//!
//! The module does not require a GraphQL parser or an HTTP client, and supports
//! `wasm32-unknown-unknown`.

mod argument;
mod expand;
pub mod mapping;
mod models;
pub mod schema;
pub mod validation;

pub use argument::Argument;
pub use expand::{Expansion, ExpansionError, SyntheticSubgraph};
pub use models::{
    is_static_header, is_transport_header, Batch, ConnectHttp, Connector, ConnectorHttpMethod, ConnectorPosition,
    Diagnostic, Errors, Header, HeaderValue, Source, SourceHttp, HOP_BY_HOP_HEADERS,
};
pub use schema::SubgraphSchema;
pub use validation::{validate, ValidationResult};

/// The Connect specification version linked by a subgraph. Parse the version suffix,
/// such as `v0.4`, with [`str::parse`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ConnectVersion {
    /// Connect v0.1.
    V0_1,
    /// Connect v0.2.
    V0_2,
    /// Connect v0.3.
    V0_3,
    /// Connect v0.4.
    V0_4,
}

impl std::str::FromStr for ConnectVersion {
    type Err = &'static str;

    fn from_str(version: &str) -> Result<Self, Self::Err> {
        match version {
            "v0.1" => Ok(Self::V0_1),
            "v0.2" => Ok(Self::V0_2),
            "v0.3" => Ok(Self::V0_3),
            "v0.4" => Ok(Self::V0_4),
            _ => Err("unsupported connect version"),
        }
    }
}
