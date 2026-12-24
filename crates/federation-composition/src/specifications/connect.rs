//! Apollo Connectors, linked separately from the federation spec.

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::connectors::validation::{self, Directives, Location, Severity};
use crate::connectors::{Argument, ConnectVersion, Connector, ConnectorPosition, Source};
use serde_json::Value as Json;

use super::federation::{known_spec_schema, FederationVersion};
use super::link::{Link, LinkImport, LinkImportKind};
use crate::graphql_core::{
    is_specified_directive, is_specified_scalar_type, is_type_definition_node, is_type_extension_node, parse, Atom,
    Definition, Directive, Document, GraphQLError, InputValueDefinition, Type, Value,
};
use crate::subgraph::helpers::named_type_from_type_node;
use crate::subgraph::state::find_string_argument;
use crate::subgraph::validation::validation_context::SubgraphValidationContext;
use crate::supergraph::validation::rules::satisfiablity::connectors::connector_schema;
use crate::utils::collections::IndexMap;

/// The feature identity shared by all versions of Apollo Connectors.
pub const IDENTITY: &str = "https://specs.apollo.dev/connect";

fn invalid_link(message: impl Into<String>) -> GraphQLError {
    GraphQLError::with_code(message, "INVALID_LINK_DIRECTIVE_USAGE")
}

/// Checks the original URL and reads import values without round-tripping GraphQL strings through JSON5.
pub fn imports(directive: &Directive, url: &str, version: Option<&str>) -> Result<Vec<LinkImport>, GraphQLError> {
    if !version.is_some_and(|v| url == format!("{IDENTITY}/{v}")) {
        return Err(GraphQLError::with_code(
            format!("Invalid connect @link url '{url}': expected '{IDENTITY}/vX.Y'."),
            "INVALID_LINK_IDENTIFIER",
        ));
    }
    let imports = match directive
        .arguments
        .iter()
        .find(|arg| arg.name.value == "import")
        .map(|a| &a.value)
    {
        None | Some(Value::Null(_)) => return Ok(vec![]),
        Some(Value::List(list)) => &list.values,
        _ => return Err(invalid_link("Connect @link imports must be a list.")),
    };
    let mut result = Vec::new();
    for import in imports {
        let (name, alias) = match import {
            Value::String(s) => (&s.value, None),
            Value::Object(object) => {
                for field in &object.fields {
                    if !matches!(field.name.value.as_str(), "name" | "as") {
                        return Err(invalid_link(format!(
                            "Unknown connect import field \"{}\".",
                            field.name.value
                        )));
                    }
                }
                let field = |name: &str| object.fields.iter().find(|f| f.name.value == name).map(|f| &f.value);
                let Some(Value::String(name)) = field("name") else {
                    return Err(invalid_link("Expected a string name for the connect import."));
                };
                let alias = match field("as") {
                    Some(Value::String(alias)) => Some(alias.value.clone()),
                    None => None,
                    _ => return Err(invalid_link("Expected a string alias for the connect import.")),
                };
                (&name.value, alias)
            }
            _ => return Err(invalid_link("Expected a string or object for the connect import.")),
        };
        if alias
            .as_ref()
            .is_some_and(|a| a.starts_with('@') != name.starts_with('@'))
        {
            return Err(invalid_link(format!(
                "The alias for \"{name}\" must be of the same kind."
            )));
        }
        result.push(LinkImport {
            name: name.clone(),
            alias,
            kind: if name.starts_with('@') {
                LinkImportKind::Directive
            } else {
                LinkImportKind::Type
            },
        });
    }
    Ok(result)
}

fn versions(version: &str) -> Result<(ConnectVersion, FederationVersion), GraphQLError> {
    let unsupported = || {
        GraphQLError::with_code(
            format!("Apollo Connectors ({IDENTITY}/{version}) are not yet supported."),
            "UNSUPPORTED_FEATURE",
        )
    };
    let declared = version.parse::<ConnectVersion>().map_err(|_| unsupported())?;
    let minimum = match declared {
        ConnectVersion::V0_1 => FederationVersion::V2_10,
        ConnectVersion::V0_2 => FederationVersion::V2_11,
        ConnectVersion::V0_3 => FederationVersion::V2_12,
        ConnectVersion::V0_4 => FederationVersion::V2_13,
    };
    Ok((declared, minimum))
}

/// Checks the connect version and its minimum declared federation version, regardless of link order.
pub fn link_error(links: &[Link]) -> Option<GraphQLError> {
    let link = links.iter().find(|link| link.identity == IDENTITY)?;
    let version = link.version.as_deref()?;
    let minimum = match versions(version) {
        Ok((_, minimum)) => minimum,
        Err(error) => return Some(error),
    };
    let federation = links
        .iter()
        .find(|l| l.identity == "https://specs.apollo.dev/federation")
        .and_then(|l| l.version.as_deref())
        .and_then(|v| v.parse::<FederationVersion>().ok());
    let reason = match federation {
        Some(v) if v >= minimum => return None,
        Some(v) => format!("links federation {}", v.as_str()),
        None => "does not link federation".to_string(),
    };
    Some(invalid_link(format!(
        "Connect spec {version} requires federation {} or later, but the subgraph {reason}.",
        minimum.as_str()
    )))
}

/// The local connector directive name and the applications to encode for one subgraph.
#[derive(Clone, Debug)]
pub struct Connect {
    /// The version declared by the subgraph, independent of the execution link.
    pub version: ConnectVersion,
    /// The local name of `@connect`, without the `@` prefix.
    pub name: String,
    /// The local name of `@source`, without the `@` prefix.
    pub source_name: String,
    source_imported: bool,
    /// The subgraph's Connect link followed by its source directives in declaration order.
    pub schema: Vec<Directive>,
    /// Each connector's parent type, optional field name and directive application.
    pub applications: Vec<(Atom, Option<Atom>, Directive)>,
    /// Compiled sources by name, shared with the satisfiability projection.
    pub sources: BTreeMap<String, Arc<Source>>,
    /// Compiled connectors in application order.
    pub connectors: Vec<Arc<Connector>>,
}

impl Connect {
    /// Resolves imports and separates the spec definitions from the subgraph's API types.
    pub fn from_link(
        link: &Link,
        document: &mut Document,
        federation_imports: &[LinkImport],
    ) -> Result<(Self, Vec<Definition>), GraphQLError> {
        let schema = || {
            document.definitions.iter().flat_map(|def| match def {
                Definition::SchemaDefinition(d) => d.directives.as_slice(),
                Definition::SchemaExtension(d) => d.directives.as_slice(),
                _ => &[],
            })
        };
        let version = link.version.as_deref().expect("validated connect version");
        let (declared_version, _) = versions(version)?;
        let url = format!("{IDENTITY}/{version}");
        let directive = schema()
            .find(|d| d.name.value == "link" && find_string_argument(d, "url") == Some(url.as_str()))
            .ok_or_else(|| invalid_link("Missing connect link."))?;
        let valid_name = |name: &str| {
            !name.is_empty()
                && !name.as_bytes()[0].is_ascii_digit()
                && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        };
        let namespace = match directive
            .arguments
            .iter()
            .find(|a| a.name.value == "as")
            .map(|a| &a.value)
        {
            None | Some(Value::Null(_)) => "connect",
            Some(Value::String(s)) if valid_name(&s.value) && !s.value.contains("__") && !s.value.ends_with('_') => {
                &s.value
            }
            _ => return Err(invalid_link("Invalid connect @link namespace.")),
        };
        // rover imports these federation directives into the synthetic subgraphs
        let reserved = known_spec_schema("v2.3").expect("known federation version");
        let mut names: IndexMap<&str, String> = IndexMap::default();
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
                // the feature's own directive has the short form @connect (or @<as>)
                None if name == "@connect" => namespace.to_string(),
                None => format!("{namespace}__{}", name.trim_start_matches('@')),
            };
            if !valid_name(&local) {
                return Err(invalid_link(format!("Invalid connect element name \"{local}\".")));
            }
            if local.starts_with("__") {
                return Err(GraphQLError::with_code(
                    format!("Name \"{local}\" must not begin with \"__\", which is reserved by GraphQL introspection."),
                    "INVALID_GRAPHQL",
                ));
            }
            let directive = name.starts_with('@');
            if directive
                && local != "oneOf"
                && (is_specified_directive(&local) || matches!(local.as_str(), "defer" | "stream"))
            {
                return Err(GraphQLError::with_code(
                    format!("Invalid definition for directive \"@{local}\": incompatible with the connect spec."),
                    "DIRECTIVE_DEFINITION_INVALID",
                ));
            }
            let binding = if directive { format!("@{local}") } else { local.clone() };
            if matches!(binding.as_str(), "@link" | "@federation")
                || (directive && reserved.directives.iter().any(|d| d.name.value == local))
                || local.starts_with("federation__")
                || local.starts_with("link__")
                || (name == "@source" && local == namespace)
                || names
                    .iter()
                    .any(|(n, l)| n.starts_with('@') == directive && l == &local)
                || federation_imports
                    .iter()
                    .any(|i| i.alias.as_ref().unwrap_or(&i.name) == &binding)
            {
                return Err(invalid_link(format!("Conflicting connect binding \"{binding}\".")));
            }
            names.insert(name, local);
        }
        for (index, import) in link.imports.iter().enumerate() {
            if !names.contains_key(import.name.as_str()) {
                return Err(invalid_link(format!(
                    "Cannot import unknown element \"{}\".",
                    import.name
                )));
            }
            if link.imports[..index].iter().any(|i| i.name == import.name) {
                return Err(invalid_link(format!("Duplicate import of \"{}\".", import.name)));
            }
        }
        let mut directive = directive.clone();
        let version = if version == "v0.1" { "v0.2" } else { version };
        for arg in &mut directive.arguments {
            if arg.name.value == "url" {
                arg.value = Value::string(format!("{IDENTITY}/{version}"));
            }
        }
        let mut directives = vec![directive];
        directives.extend(schema().filter(|d| d.name.value == names["@source"]).cloned());
        let spec = Self {
            version: declared_version,
            name: names["@connect"].clone(),
            source_name: names["@source"].clone(),
            source_imported: find_string_argument(&directives[0], "as").is_some()
                || link.imports.iter().any(|i| i.name == "@source"),
            schema: directives,
            applications: vec![],
            sources: BTreeMap::new(),
            connectors: Vec::new(),
        };

        // rover 2.14.1 uses the same graphql definitions for all four versions. feature
        // restrictions such as omitting http before v0.4 belong to connector validation.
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

        replace_definitions(document, &mut definitions, &names["JSONSelection"])?;
        Ok((spec, definitions))
    }

    /// Compiles the directives collected by the subgraph visitor, reporting each failure separately.
    /// Validates the original applications against the local schema before GraphQL defaults are applied.
    pub fn validate(&mut self, cx: &SubgraphValidationContext<'_>, definitions: &[Definition]) -> Vec<GraphQLError> {
        let state = &cx.state_builder.state;
        let roots = &cx.state_builder.root_type_names;
        let original = |name: &str| match name {
            "Query" => roots.query.clone(),
            "Mutation" => roots.mutation.clone(),
            "Subscription" => roots.subscription.clone(),
            _ => name.to_owned(),
        };
        let mut directives = Directives {
            source_imported: self.source_imported,
            federation_imports: state.federation.imports.iter().map(|i| i.name.clone()).collect(),
            ..Directives::default()
        };
        for (name, ty) in cx.get_subgraph_object_or_interface_types() {
            let keys: Vec<_> = ty
                .directives
                .iter()
                .filter(|d| cx.is_available_federation_directive("key", &d.name.value))
                .map(|d| d.name.value.to_string())
                .collect();
            if keys.iter().any(|k| k != "key") {
                directives
                    .key_names
                    .insert(roots.rename_object_type(name).to_owned(), keys);
            }
        }
        let mut errors = Vec::new();
        for directive in self.schema.iter().skip(1) {
            match arguments(directive, definitions) {
                Ok(args) => directives.sources.push(args),
                Err(mut error) => {
                    error.message = format!("`@{}` on schema: {}", directive.name.value, error.message);
                    errors.push(error);
                }
            }
        }
        for (ty, field, directive) in &self.applications {
            let position = ConnectorPosition {
                type_name: ty.to_string(),
                field_name: field.as_ref().map(ToString::to_string),
            };
            match arguments(directive, definitions) {
                Ok(args) => directives.connectors.push((position, args)),
                Err(mut error) => {
                    let coordinate = field
                        .as_ref()
                        .map_or_else(|| original(ty), |f| format!("{}.{f}", original(ty)));
                    error.message = format!("`@{}` on `{coordinate}`: {}", directive.name.value, error.message);
                    errors.push(error);
                }
            }
        }
        if !errors.is_empty() {
            return errors;
        }
        let schema = match connector_schema(state, self) {
            Ok(schema) => schema,
            Err(error) => return vec![error],
        };
        let mut result = validation::validate(&schema, directives.clone());
        if !result.diagnostics.iter().any(|d| d.severity() == Severity::Error) {
            result
                .diagnostics
                .extend(validation::check_runtime(&schema, &directives));
        }
        for source in result.sources {
            self.sources.insert(source.name.clone(), Arc::new(source));
        }
        self.connectors = result.connectors.into_iter().map(Arc::new).collect();
        for diagnostic in result.diagnostics {
            if diagnostic.severity() != Severity::Error {
                continue;
            }
            let coordinate = match diagnostic.location.as_deref() {
                Some(Location::Connector(_, position)) => {
                    let mut name = original(&position.type_name);
                    if let Some(field) = &position.field_name {
                        name.push('.');
                        name.push_str(field);
                    }
                    format!("`@{}` on `{name}`", self.name)
                }
                Some(Location::Source(index)) => {
                    let source = &self.schema[index + 1];
                    let name = find_string_argument(source, "name").unwrap_or_default();
                    format!("`@{}(name: {name:?})` on schema", source.name.value)
                }
                Some(Location::Field(ty, field)) => format!("`{}.{field}`", original(ty)),
                Some(Location::Type(ty)) => format!("`{}`", original(ty)),
                Some(Location::Key(ty, _)) => format!("`@key` on `{}`", original(ty)),
                _ => {
                    errors.push(GraphQLError::with_code(diagnostic.message, diagnostic.code));
                    continue;
                }
            };
            let reason = diagnostic
                .message
                .split_once(": ")
                .map_or(diagnostic.message.as_str(), |(_, s)| s);
            let argument = diagnostic.argument.map_or(String::new(), |a| format!("{a}: "));
            errors.push(GraphQLError::with_code(
                format!("{coordinate}: {argument}{reason}"),
                diagnostic.code,
            ));
        }
        errors
    }
}

fn arguments(directive: &Directive, definitions: &[Definition]) -> Result<Argument, GraphQLError> {
    fn json(value: &Value, code: &'static str) -> Result<Json, GraphQLError> {
        let invalid = || GraphQLError::with_code("Invalid connector argument.", code);
        Ok(match value {
            Value::String(s) => s.value.clone().into(),
            Value::Boolean(b) => b.value.into(),
            Value::Int(i) => Json::Number(i.value.parse().map_err(|_| invalid())?),
            Value::Float(f) => Json::Number(f.value.parse().map_err(|_| invalid())?),
            Value::List(list) => Json::Array(list.values.iter().map(|v| json(v, code)).collect::<Result<_, _>>()?),
            Value::Object(obj) => Json::Object(
                obj.fields
                    .iter()
                    .map(|f| {
                        let code = if f.name.value == "headers" {
                            "INVALID_HEADER"
                        } else {
                            code
                        };
                        Ok((f.name.value.to_string(), json(&f.value, code)?))
                    })
                    .collect::<Result<_, GraphQLError>>()?,
            ),
            Value::Null(_) => Json::Null,
            // let header validation report the index instead of aborting the directive
            Value::Enum(_) | Value::Variable(_) if code == "INVALID_HEADER" => Json::Null,
            Value::Enum(_) | Value::Variable(_) => return Err(invalid()),
        })
    }
    // unknown arguments belong to graphql validation, after connector validation
    let definition = definitions.iter().find_map(|d| match d {
        Definition::DirectiveDefinition(def) if def.name == directive.name => Some(def),
        _ => None,
    });
    directive
        .arguments
        .iter()
        .filter(|a| definition.is_none_or(|def| def.arguments.iter().any(|arg| arg.name == a.name)))
        .map(|a| {
            let code = match a.name.value.as_str() {
                "name" => "INVALID_SOURCE_NAME",
                "entity" => "INVALID_GRAPHQL",
                _ => "GRAPHQL_ERROR",
            };
            Ok((a.name.value.to_string(), json(&a.value, code)?))
        })
        .collect::<Result<_, _>>()
        .map(|fields| Argument(Json::Object(fields)))
}

// move local definitions alongside injected ones before KnownTypeNamesRule runs.
// api fields can't then resolve to spec types that disappear during composition.
fn replace_definitions(
    document: &mut Document,
    definitions: &mut [Definition],
    selection: &str,
) -> Result<(), GraphQLError> {
    let mut replaced = Vec::new();
    for pos in (0..document.definitions.len()).rev() {
        let local = &document.definitions[pos];
        let directive = matches!(local, Definition::DirectiveDefinition(_));
        if !directive && !is_type_definition_node(local.as_node_ref()) && !is_type_extension_node(local.as_node_ref()) {
            continue;
        }
        let Some(index) = definitions
            .iter()
            .position(|d| d.name() == local.name() && matches!(d, Definition::DirectiveDefinition(_)) == directive)
        else {
            continue;
        };
        let expected = &definitions[index];
        let inputs: &[InputValueDefinition] = match local {
            Definition::InputObjectTypeDefinition(input) => {
                if input.fields.is_empty() {
                    return Err(GraphQLError::with_code(
                        format!("Input Object type {} must define one or more fields.", input.name.value),
                        "INVALID_GRAPHQL",
                    ));
                }
                &input.fields
            }
            Definition::DirectiveDefinition(d) => &d.arguments,
            _ => &[],
        };
        let input_type = |name: &str| {
            definitions.iter().chain(&document.definitions).find(|d| {
                matches!(
                    d,
                    Definition::ScalarTypeDefinition(_)
                        | Definition::EnumTypeDefinition(_)
                        | Definition::InputObjectTypeDefinition(_)
                ) && d.name().is_some_and(|n| n.value == name)
            })
        };
        for input in inputs {
            let name = &named_type_from_type_node(&input.ty).name;
            if !is_specified_scalar_type(&name.value) && input_type(&name.value).is_none() {
                return Err(GraphQLError::with_code(
                    format!("Unknown input type {}.", name.value),
                    "INVALID_GRAPHQL",
                ));
            }
        }
        let valid = !replaced.contains(&index)
            && match (expected, local) {
                (Definition::ScalarTypeDefinition(_), Definition::ScalarTypeDefinition(_)) => true,
                (Definition::InputObjectTypeDefinition(a), Definition::InputObjectTypeDefinition(_)) => {
                    // rover checks required spec fields before local input fields are populated
                    !a.fields
                        .iter()
                        .any(|f| matches!(f.ty, Type::NonNull(_)) && f.default_value.is_none())
                }
                (Definition::DirectiveDefinition(a), Definition::DirectiveDefinition(b)) => {
                    b.locations.iter().all(|loc| a.locations.contains(loc))
                        && compatible_arguments(&a.arguments, &b.arguments, selection, |name| {
                            !is_specified_scalar_type(name)
                                && matches!(input_type(name), Some(Definition::ScalarTypeDefinition(_)))
                        })
                }
                _ => false,
            };
        if !valid {
            let name = &expected.name().expect("named spec definition").value;
            return Err(if directive {
                GraphQLError::with_code(
                    format!("Invalid definition for directive \"@{name}\": incompatible with the connect spec."),
                    "DIRECTIVE_DEFINITION_INVALID",
                )
            } else {
                GraphQLError::with_code(
                    format!("Invalid definition for type \"{name}\": incompatible with the connect spec."),
                    "TYPE_DEFINITION_INVALID",
                )
            });
        }
        replaced.push(index);
        definitions[index] = document.definitions.remove(pos);
    }
    Ok(())
}

fn compatible_arguments(
    expected: &[InputValueDefinition],
    local: &[InputValueDefinition],
    selection: &str,
    custom_scalar: impl Fn(&str) -> bool,
) -> bool {
    let required = expected
        .iter()
        .filter(|arg| matches!(arg.ty, Type::NonNull(_)) && arg.default_value.is_none());
    for arg in required {
        if !local.iter().any(|l| l.name == arg.name) {
            return false;
        }
    }
    local.iter().all(|provided| {
        let Some(original) = expected.iter().find(|arg| arg.name == provided.name) else {
            return false;
        };
        let (expected, actual) = match (&original.ty, &provided.ty) {
            (Type::NonNull(a), Type::NonNull(b)) => (a.ty.as_ref(), b.ty.as_ref()),
            (Type::NonNull(_), _) => return false,
            (a, Type::NonNull(b)) => (a, b.ty.as_ref()),
            types => types,
        };
        if !matches!(provided.ty, Type::NonNull(_)) && original.default_value != provided.default_value {
            return false;
        }
        expected == actual
            || (*expected == Type::named(selection)
                && !matches!(actual, Type::Named(n) if custom_scalar(&n.name.value)))
    })
}
