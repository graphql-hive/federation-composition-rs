//! Apollo Connectors declarations and JSONSelection mappings for GraphQL federation.
//!
//! Composition and [Hive Router](https://github.com/graphql-hive/router) use this module to
//! validate and expand Apollo Connectors. Hive Router evaluates the parsed JSONSelection
//! mappings itself, walking their syntax tree through the hidden `mapping::__internal` module,
//! which is not a stable API.
//!
//! [`Source::compile`] and [`Connector::compile`] take directive arguments as an [`Argument`]
//! object and return typed declarations, or a [`Diagnostic`] with a validation code, message and
//! argument. The [`mapping`] module parses selections and URL and header templates.
//!
//! To expand the connectors of a subgraph, describe it as a [`SubgraphSchema`] with its compiled
//! sources and connectors, and pass it to [`Expansion::expand`]. Report expansion errors before
//! using the synthetic subgraphs.
//!
//! Composition additionally validates each connector subgraph the way Apollo does and rejects
//! what Hive Router cannot load or execute. That validation is not public.
//!
//! The module does not require a GraphQL parser or an HTTP client, and supports
//! `wasm32-unknown-unknown`.

mod argument;
mod expand;
pub mod mapping;
mod models;
pub mod schema;
pub(crate) mod validation;

pub use argument::Argument;
pub use expand::{Expansion, ExpansionError, SyntheticSubgraph};
pub use models::{
    is_static_header, is_transport_header, Batch, ConnectHttp, Connector, ConnectorHttpMethod, ConnectorPosition,
    Diagnostic, Errors, Header, HeaderValue, Source, SourceHttp, HOP_BY_HOP_HEADERS,
};
pub use schema::SubgraphSchema;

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
