//! Port of `src/types.ts`.

use crate::graphql_core::Document;

use crate::utils::js::{JsError, JsResult};

/// A subgraph to compose or validate: upstream's `ServiceDefinition` (`{ typeDefs, name, url? }`),
/// with the type definitions as SDL. Composition parses it, and drops each subgraph's document
/// as soon as the subgraph's state is built.
#[derive(Clone, Debug, PartialEq)]
pub struct ServiceDefinition {
    /// The subgraph's schema (`typeDefs`), as SDL.
    pub sdl: String,
    /// The subgraph's name, unique among the subgraphs composed together.
    pub name: String,
    /// The subgraph's routing URL, written to the supergraph's `join__Graph` enum.
    pub url: Option<String>,
}

impl ServiceDefinition {
    /// A subgraph without a URL.
    pub fn new(name: impl Into<String>, sdl: impl Into<String>) -> Self {
        ServiceDefinition {
            sdl: sdl.into(),
            name: name.into(),
            url: None,
        }
    }

    /// The subgraph with its routing URL set.
    pub fn with_url(mut self, url: impl Into<String>) -> Self {
        self.url = Some(url.into());
        self
    }

    /// Parses the SDL. A syntax error (or a document nested deeper than the parser allows) is
    /// thrown as a `GraphQLError`.
    pub(crate) fn parse(&self) -> JsResult<ParsedService> {
        Ok(ParsedService {
            type_defs: crate::graphql_core::parse(&self.sdl).map_err(JsError::GraphQL)?,
            name: self.name.clone(),
            url: self.url.clone(),
        })
    }
}

/// A [`ServiceDefinition`] with its SDL parsed: what upstream's functions take. Composition
/// takes these by value, so it can drop each document once it is no longer read.
#[derive(Clone, Debug, PartialEq)]
pub struct ParsedService {
    /// The subgraph's schema (`typeDefs`).
    pub type_defs: Document,
    /// See [`ServiceDefinition::name`].
    pub name: String,
    /// See [`ServiceDefinition::url`].
    pub url: Option<String>,
}

/// Parses every subgraph's SDL, see [`ServiceDefinition::parse`].
pub(crate) fn parse_services(services: &[ServiceDefinition]) -> JsResult<Vec<ParsedService>> {
    services.iter().map(ServiceDefinition::parse).collect()
}

/// A subgraph's type definitions as composition reads them: SDL, parsed each time it is read
/// and dropped right after, so the subgraphs' documents are not all in memory at once, or a
/// document given already parsed. Owned SDL is dropped once it is parsed the last time.
#[derive(Debug)]
pub(crate) enum TypeDefs<'a> {
    Sdl(&'a str),
    OwnedSdl(String),
    Document(Document),
}

/// A subgraph to compose or validate, see [`TypeDefs`].
#[derive(Debug)]
pub(crate) struct SubgraphSource<'a> {
    pub name: String,
    pub url: Option<String>,
    pub type_defs: TypeDefs<'a>,
}

impl From<ParsedService> for SubgraphSource<'static> {
    fn from(s: ParsedService) -> Self {
        SubgraphSource {
            name: s.name,
            url: s.url,
            type_defs: TypeDefs::Document(s.type_defs),
        }
    }
}

impl<'a> From<&'a ServiceDefinition> for SubgraphSource<'a> {
    fn from(s: &'a ServiceDefinition) -> Self {
        SubgraphSource {
            name: s.name.clone(),
            url: s.url.clone(),
            type_defs: TypeDefs::Sdl(&s.sdl),
        }
    }
}

impl From<ServiceDefinition> for SubgraphSource<'static> {
    fn from(s: ServiceDefinition) -> Self {
        SubgraphSource {
            name: s.name,
            url: s.url,
            type_defs: TypeDefs::OwnedSdl(s.sdl),
        }
    }
}

/// The sources of `services`.
pub(crate) fn sources(services: &[ServiceDefinition]) -> Vec<SubgraphSource<'_>> {
    services.iter().map(SubgraphSource::from).collect()
}
