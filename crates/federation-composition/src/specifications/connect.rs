//! Apollo Connectors, linked separately from the federation spec.

use super::federation::FederationVersion;
use super::link::{parse_link_url, Link};
use crate::graphql_core::{parse, Atom, Definition, Directive, Document, GraphQLError, Value};
use crate::subgraph::state::find_string_argument;
use crate::utils::collections::IndexMap;

pub const IDENTITY: &str = "https://specs.apollo.dev/connect";

pub fn link_error(links: &[Link]) -> Option<GraphQLError> {
    let link = links.iter().find(|link| link.identity == IDENTITY)?;
    let version = link.version.as_deref().unwrap_or_default();
    let minimum = match version {
        "v0.1" => FederationVersion::V2_10,
        "v0.2" => FederationVersion::V2_11,
        "v0.3" => FederationVersion::V2_12,
        "v0.4" => FederationVersion::V2_13,
        _ => {
            return Some(GraphQLError::with_code(
                format!("Apollo Connectors ({IDENTITY}/{version}) are not yet supported."),
                "UNSUPPORTED_FEATURE",
            ))
        }
    };
    let federation = links
        .iter()
        .find(|l| l.identity == "https://specs.apollo.dev/federation")
        .and_then(|l| l.version.as_deref())
        .and_then(|v| v.parse::<FederationVersion>().ok())
        .unwrap_or(FederationVersion::V1_0);
    (federation < minimum).then(|| {
        GraphQLError::with_code(
            format!(
                "Connect spec {version} requires federation {} or later, but the subgraph links federation {}.",
                minimum.as_str(),
                federation.as_str()
            ),
            "INVALID_LINK_DIRECTIVE_USAGE",
        )
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct Connect {
    pub schema: Vec<Directive>,
    pub applications: Vec<(Atom, Option<Atom>, Directive)>,
    pub names: IndexMap<&'static str, String>,
}

impl Connect {
    pub fn new(link: &Link, document: &Document) -> Result<Self, GraphQLError> {
        let schema = || {
            document.definitions.iter().flat_map(|def| match def {
                Definition::SchemaDefinition(d) => d.directives.as_slice(),
                Definition::SchemaExtension(d) => d.directives.as_slice(),
                _ => &[],
            })
        };
        let invalid = |message: String| GraphQLError::with_code(message, "INVALID_LINK_DIRECTIVE_USAGE");
        let directive = schema()
            .find(|d| {
                d.name.value == "link"
                    && find_string_argument(d, "url").is_some_and(|url| parse_link_url(url).identity == IDENTITY)
            })
            .ok_or_else(|| invalid("Missing connect link.".into()))?;
        let namespace = find_string_argument(directive, "as").unwrap_or("connect");
        let mut names = IndexMap::default();
        for name in [
            "@connect",
            "@source",
            "URLPathTemplate",
            "JSONSelection",
            "ConnectHTTP",
            "SourceHTTP",
            "HTTPHeaderMapping",
            "ConnectorErrors",
            "ConnectBatch",
        ] {
            let local = match link.imports.iter().find(|i| i.name == name) {
                Some(i) => {
                    let local = i.alias.as_deref().unwrap_or(name);
                    local.strip_prefix('@').unwrap_or(local).to_string()
                }
                None if name == "@connect" => namespace.to_string(),
                None => format!("{namespace}__{}", name.trim_start_matches('@')),
            };
            if local.is_empty()
                || local.as_bytes()[0].is_ascii_digit()
                || !local.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            {
                return Err(invalid(format!("Invalid connect element name \"{local}\".")));
            }
            names.insert(name, local);
        }
        for (index, import) in link.imports.iter().enumerate() {
            if !names.contains_key(import.name.as_str()) {
                return Err(invalid(format!("Cannot import unknown element \"{}\".", import.name)));
            }
            if link.imports[..index].iter().any(|i| i.name == import.name) {
                return Err(invalid(format!("Duplicate import of \"{}\".", import.name)));
            }
        }
        // the feature's own directive also has the short form @connect (or @<as>)
        if !link.imports.iter().any(|i| i.name == "@connect") {
            names.insert("@connect__connect", format!("{namespace}__connect"));
        }
        let mut directive = directive.clone();
        if link.version.as_deref() == Some("v0.1") {
            for arg in &mut directive.arguments {
                if arg.name.value == "url" {
                    arg.value = Value::string(format!("{IDENTITY}/v0.2"));
                }
            }
        }
        let mut directives = vec![directive];
        directives.extend(schema().filter(|d| d.name.value == names["@source"]).cloned());
        Ok(Self {
            names,
            schema: directives,
            applications: vec![],
        })
    }

    // rover 2.14.1 uses the same graphql definitions for all four versions. feature
    // restrictions such as omitting http before v0.4 belong to connector validation.
    pub fn definitions(&self) -> Result<Vec<Definition>, GraphQLError> {
        let names = &self.names;
        let mut definitions = parse(&format!(r#"
            scalar {url}
            scalar {selection}
            input {errors} {{ message: {selection} extensions: {selection} }}
            input {header} {{ name: String! from: String value: String }}
            input {batch} {{ maxSize: Int }}
            input {source_http} {{ baseURL: String! headers: [{header}!] path: {selection} queryParams: {selection} }}
            input {http} {{
                GET: {url} POST: {url} PUT: {url} PATCH: {url} DELETE: {url}
                body: {selection} headers: [{header}!] path: {selection} queryParams: {selection}
            }}
            directive @{source}(name: String! http: {source_http}! errors: {errors} isSuccess: {selection}) repeatable on SCHEMA
            directive @{connect}(
                source: String id: String http: {http} batch: {batch} errors: {errors}
                selection: {selection}! entity: Boolean = false isSuccess: {selection}
            ) repeatable on FIELD_DEFINITION | OBJECT
        "#,
            url = names["URLPathTemplate"],
            selection = names["JSONSelection"],
            errors = names["ConnectorErrors"],
            header = names["HTTPHeaderMapping"],
            batch = names["ConnectBatch"],
            source_http = names["SourceHTTP"],
            http = names["ConnectHTTP"],
            source = names["@source"],
            connect = names["@connect"],
        ))?.definitions;
        if let (Some(qualified), Some(Definition::DirectiveDefinition(connect))) =
            (names.get("@connect__connect"), definitions.last())
        {
            let mut qualified_connect = connect.clone();
            qualified_connect.name.value = qualified.into();
            definitions.push(Definition::DirectiveDefinition(qualified_connect));
        }
        Ok(definitions)
    }
}
