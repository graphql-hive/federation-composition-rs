//! Hive's `@cacheControl` (see [`crate::specifications::cache_control`]). NOTE(port): not in upstream.

use crate::cache::{CacheControl, CacheControlScope, CacheVersion, CACHE_LINK_IDENTITY};
use crate::graphql_core::{
    Definition, Directive, Document, GraphQLError, NodeRef, Value, VisitAction, VisitInfo, Visitor,
};
use crate::specifications::cache_control::{definition_problem, definitions_sdl, CacheControlNames};
use crate::specifications::link::{parse_link_directive, Link};
use crate::subgraph::state::{SpecName, SubgraphType};
use crate::subgraph::validation::validation_context::{SubgraphRule, SubgraphValidationContext};
use crate::utils::collections::IndexMap;
use crate::utils::js::{JsError, JsResult};

use super::{find_annotated_node, finish, node_name};

/// What the cache spec lets a subgraph import.
const DIRECTIVE_IMPORT: &str = "@cacheControl";
const SCOPE_IMPORT: &str = "CacheControlScope";

/// Records each `@cacheControl` on the subgraph state, as Apollo Server reads it, and checks its
/// arguments, location, the federation version and the subgraph's own definitions.
pub struct CacheControlRule<'a> {
    version_reported: bool,
    /// `@cacheControl` is imported without its scope enum, so `scope` can't be used. False once
    /// that's reported.
    scope_missing: bool,
    /// Each type's hint, to compare with the ones on its other definition and extensions. `None`
    /// once a difference was reported.
    types: IndexMap<&'a str, Option<CacheControl>>,
}

impl<'a> SubgraphRule<'a> for CacheControlRule<'a> {
    const NAME: &'static str = "CacheControlRule";

    fn new(context: &mut SubgraphValidationContext<'a>) -> Self {
        check_links(context);
        let names = resolve_names(context);
        if let Some((names, _)) = &names {
            check_own_definitions(context, names);
        }
        let scope_missing = names.as_ref().is_some_and(|(_, scope_imported)| !scope_imported);
        context.state_builder.cache_control = names.map(|(names, _)| names);
        CacheControlRule {
            version_reported: false,
            scope_missing,
            types: IndexMap::default(),
        }
    }
}

impl<'a> Visitor<'a, SubgraphValidationContext<'a>> for CacheControlRule<'a> {
    /// PERF: the kinds the callbacks below act on, so `visit_in_parallel` skips the others.
    fn kinds(&self) -> crate::graphql_core::VisitKinds {
        use crate::graphql_core::{Kind, VisitKinds};
        VisitKinds::enter(&[Kind::Directive])
    }

    fn enter(
        &mut self,
        node: NodeRef<'a>,
        cx: &mut SubgraphValidationContext<'a>,
        info: &VisitInfo<'a, '_>,
    ) -> VisitAction {
        let result = match node {
            NodeRef::Directive(node) => self.directive(node, cx, info),
            _ => Ok(()),
        };
        finish(cx, result)
    }
}

/// The `@link`s to the cache spec, of any version.
fn cache_links(document: &Document) -> impl Iterator<Item = Link> + '_ {
    document
        .definitions
        .iter()
        .flat_map(|d| match d {
            Definition::SchemaDefinition(s) => s.directives.as_slice(),
            Definition::SchemaExtension(s) => s.directives.as_slice(),
            _ => &[],
        })
        .filter(|d| d.name.value == "link")
        .filter_map(|d| parse_link_directive(d).ok().flatten())
        .filter(|link| link.identity == CACHE_LINK_IDENTITY)
}

/// A version composition doesn't know can mean something else by the same names, so it's never read
/// as the known one. An error even when nothing is imported, like for Apollo's specs. The known
/// version's imports must name its elements, as for the federation and connect links.
fn check_links(context: &mut SubgraphValidationContext<'_>) {
    let mut problems: Vec<(String, &str)> = Vec::new();
    for link in cache_links(context.get_document()) {
        let version_problem = match link.version.as_deref() {
            None | Some("") => Some("Schema links the cache spec without a version".to_string()),
            Some(version) => version
                .parse::<CacheVersion>()
                .is_err()
                .then(|| format!("Schema uses unknown version {version} of the cache spec")),
        };
        if let Some(problem) = version_problem {
            problems.push((
                format!("{problem}: link {}", CacheVersion::LATEST.url()),
                "UNKNOWN_LINK_VERSION",
            ));
            continue;
        }
        problems.extend(
            link.imports
                .iter()
                .filter(|im| im.name != DIRECTIVE_IMPORT && im.name != SCOPE_IMPORT)
                .map(|im| {
                    (
                        format!("Cannot import unknown element \"{}\".", im.name),
                        "INVALID_LINK_DIRECTIVE_USAGE",
                    )
                }),
        );
    }
    for (message, code) in problems {
        context.report_error(GraphQLError::with_code(message, code));
    }
}

/// The names `@cacheControl` and its scope enum go by: imported from the cache link, renamed or
/// not, and whether the enum is imported. Linking without importing `@cacheControl` doesn't opt
/// in, and a subgraph's own `@cacheControl` is an ordinary directive.
fn resolve_names(context: &SubgraphValidationContext<'_>) -> Option<(CacheControlNames, bool)> {
    let link = cache_links(context.get_document()).next()?;
    let imported = |name: &str| {
        let imported = link.imports.iter().find(|im| im.name == name)?;
        let alias = imported.alias.as_deref().filter(|a| !a.is_empty());
        let local = alias.unwrap_or(name);
        Some(local.strip_prefix('@').unwrap_or(local).into())
    };
    let directive = imported(DIRECTIVE_IMPORT)?;
    let scope = imported(SCOPE_IMPORT);
    let scope_imported = scope.is_some();
    let scope = scope.unwrap_or_else(|| SCOPE_IMPORT.into());
    Some((CacheControlNames { directive, scope }, scope_imported))
}

/// The subgraph's own definitions must be the spec's (what its server needs to accept
/// `@cacheControl`). Missing ones are supplied.
fn check_own_definitions(context: &mut SubgraphValidationContext<'_>, names: &CacheControlNames) {
    let document = context.get_document();
    let problems: Vec<(String, String)> = document
        .definitions
        .iter()
        .filter_map(|definition| match definition {
            Definition::DirectiveDefinition(d) if d.name.value == names.directive => {
                Some((format!("@{}", names.directive), definition_problem(d, &names.scope)?))
            }
            Definition::EnumTypeDefinition(e)
                // Value names are unique (the graphql rules say so), so this is exactly the two.
                if e.name.value == names.scope
                    && !(e.values.len() == 2
                        && e.values.iter().all(|v| CacheControlScope::from_name(&v.name.value).is_some())) =>
            {
                Some((
                    names.scope.to_string(),
                    "its values aren't exactly PUBLIC and PRIVATE".into(),
                ))
            }
            _ => None,
        })
        .collect();
    let expected = definitions_sdl(names).replace('\n', " ");
    for (name, problem) in problems {
        context.report_error(GraphQLError::with_code(
            format!("Invalid definition for \"{name}\": {problem}. It must be: {expected}"),
            "DIRECTIVE_DEFINITION_INVALID",
        ));
    }
}

impl<'a> CacheControlRule<'a> {
    fn directive(
        &mut self,
        node: &'a Directive,
        context: &mut SubgraphValidationContext<'a>,
        info: &VisitInfo<'a, '_>,
    ) -> JsResult<()> {
        if context
            .state_builder
            .cache_control
            .as_ref()
            .is_none_or(|names| names.directive != node.name.value)
        {
            return Ok(());
        }

        if !context.satisfies_version_range(">= v2.8") {
            if !self.version_reported {
                self.version_reported = true;
                context.report_error(GraphQLError::with_code(
                    format!(
                        "@{} needs Federation v2.8 or later, the first that composes with join v0.5",
                        node.name.value
                    ),
                    "CACHE_CONTROL_UNSUPPORTED_FEDERATION_VERSION",
                ));
            }
            return Ok(());
        }

        if self.scope_missing && node.arguments.iter().any(|argument| argument.name.value == "scope") {
            self.scope_missing = false;
            context.report_error(GraphQLError::with_code(
                format!(
                    "@{}(scope:) is used, but the {} @link doesn't import CacheControlScope: import both, as in import: [\"@cacheControl\", \"CacheControlScope\"]",
                    node.name.value,
                    CacheVersion::LATEST.url()
                ),
                "INVALID_LINK_DIRECTIVE_USAGE",
            ));
        }

        let parent = find_annotated_node(info, "Could not find the node annotated with @cacheControl")?;
        let parent_type = match parent {
            NodeRef::FieldDefinition(_) => context.type_node_info.get_type_def(),
            _ => Some(parent),
        };
        let Some(parent_type) = parent_type else {
            return Err(JsError::error(
                "Could not find the parent type of the field annotated with @cacheControl",
            ));
        };
        let type_name = node_name(parent_type);
        let field_name = matches!(parent, NodeRef::FieldDefinition(_)).then(|| node_name(parent));
        let on_interface = match parent_type {
            NodeRef::ObjectTypeDefinition(_) | NodeRef::ObjectTypeExtension(_) => false,
            NodeRef::InterfaceTypeDefinition(_) | NodeRef::InterfaceTypeExtension(_) => {
                // Apollo Server ignores these without a word
                if let Some(field_name) = field_name {
                    context.report_error(GraphQLError::with_code(
                        format!(
                            "@{} can't be used on the interface field \"{type_name}.{field_name}\": put it on that field of the types implementing \"{type_name}\"",
                            node.name.value
                        ),
                        "CACHE_CONTROL_INVALID_LOCATION",
                    ));
                    return Ok(());
                }
                true
            }
            NodeRef::UnionTypeDefinition(_) | NodeRef::UnionTypeExtension(_) => {
                context.report_error(GraphQLError::with_code(
                    format!(
                        "@{} can't be used on the union \"{type_name}\": put it on the fields that return it, or on its members",
                        node.name.value
                    ),
                    "CACHE_CONTROL_INVALID_LOCATION",
                ));
                return Ok(());
            }
            // Other locations are reported by the graphql rules.
            _ => return Ok(()),
        };

        let Some(hint) = parse_arguments(context, node, type_name, field_name) else {
            return Ok(());
        };
        let Some(hint) = hint.normalize() else {
            return Ok(());
        };

        let Some(field_name) = field_name else {
            // A type has one hint, whichever of its definition and extensions it's on. Repeating
            // it is fine, a different one has no right reading.
            match self.types.get(type_name).copied() {
                None => {}
                Some(None) => return Ok(()),
                Some(Some(first)) if first == hint => return Ok(()),
                Some(Some(_)) => {
                    self.types.insert(type_name, None);
                    context.report_error(GraphQLError::with_code(
                        format!(
                            "@{} on \"{type_name}\" has different arguments on its definition and extensions: a type has one hint, so give each one the same arguments, or move the hint onto the fields",
                            node.name.value
                        ),
                        "CACHE_CONTROL_CONFLICTING_HINTS",
                    ));
                    return Ok(());
                }
            }
            self.types.insert(type_name, Some(hint));
            if on_interface {
                context
                    .state_builder
                    .interface_type()
                    .set_cache_control(type_name, hint)?;
            } else {
                context.state_builder.object_type().set_cache_control(type_name, hint)?;
            }
            context.state_builder.mark_spec_as_used(SpecName::CacheControl);
            return Ok(());
        };
        context
            .state_builder
            .object_type()
            .field()
            .set_cache_control(type_name, field_name, hint)?;

        context.state_builder.mark_spec_as_used(SpecName::CacheControl);
        Ok(())
    }
}

/// The directive's arguments, or `None` after reporting one that isn't valid.
fn parse_arguments(
    context: &mut SubgraphValidationContext<'_>,
    node: &Directive,
    type_name: &str,
    field_name: Option<&str>,
) -> Option<CacheControl> {
    let mut hint = CacheControl::default();
    for argument in &node.arguments {
        let valid = match (argument.name.value.as_str(), &argument.value) {
            (_, Value::Null(_)) => true,
            // A GraphQL `Int` is 32-bit and signed.
            ("maxAge", Value::Int(value)) => value
                .value
                .parse::<i32>()
                .ok()
                .and_then(|seconds| u32::try_from(seconds).ok())
                .map(|seconds| hint.max_age = Some(seconds))
                .is_some(),
            ("scope", Value::Enum(value)) => CacheControlScope::from_name(&value.value)
                .map(|scope| hint.scope = Some(scope))
                .is_some(),
            ("inheritMaxAge", Value::Boolean(value)) => {
                hint.inherit_max_age = value.value;
                true
            }
            ("maxAge" | "scope" | "inheritMaxAge", _) => false,
            // Unknown arguments are reported by the graphql rules.
            _ => true,
        };
        if !valid {
            let coordinate = field_name.map_or_else(|| type_name.to_string(), |f| format!("{type_name}.{f}"));
            let expected = match argument.name.value.as_str() {
                "maxAge" => "a non-negative Int",
                "scope" => "PUBLIC or PRIVATE",
                _ => "a Boolean",
            };
            context.report_error(GraphQLError::with_code(
                format!(
                    "Invalid @{}({}:) on \"{coordinate}\": expected {expected}",
                    node.name.value, argument.name.value
                ),
                "CACHE_CONTROL_INVALID_ARGUMENT",
            ));
            return None;
        }
    }
    Some(hint)
}

/// After the visit: the scope enum taken out of what reaches the supergraph, and the definitions
/// composition supplies for the graphql rules, when the subgraph has none.
pub(crate) fn after_visit(
    builder: &mut crate::subgraph::state::SubgraphStateBuilder,
    document: &crate::graphql_core::Document,
) -> JsResult<Vec<Definition>> {
    let Some(names) = builder.cache_control.clone() else {
        return Ok(Vec::new());
    };
    let state = &mut builder.state;

    if matches!(state.types.get(&names.scope), Some(SubgraphType::Enum(_))) {
        state.types.shift_remove(&names.scope);
    }
    let declared = |name: &str, directive: bool| {
        document.definitions.iter().any(|d| match d {
            Definition::DirectiveDefinition(d) => directive && d.name.value == name,
            d => !directive && d.name().is_some_and(|n| n.value == name),
        })
    };
    Ok(crate::graphql_core::parse(&definitions_sdl(&names))?
        .definitions
        .into_iter()
        .filter(|d| match d {
            Definition::DirectiveDefinition(_) => !declared(&names.directive, true),
            _ => !declared(&names.scope, false),
        })
        .collect())
}
