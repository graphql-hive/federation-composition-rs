//! Hive's `@cacheControl` (see [`crate::specifications::cache_control`]). NOTE(port): not in upstream.

use crate::graphql_core::{
    Atom, Definition, Directive, GraphQLError, Kind, NodeRef, Value, VisitAction, VisitInfo, Visitor,
};
use crate::specifications::cache_control::{
    is_scope_enum, matching_scope, CacheControl, CacheControlNames, CACHE_LINK_IDENTITY,
};
use crate::specifications::link::parse_link_directive;
use crate::subgraph::state::{SpecName, SubgraphState, SubgraphType};
use crate::subgraph::validation::validation_context::{SubgraphRule, SubgraphValidationContext};
use crate::utils::js::{JsError, JsResult};

use super::{find_annotated_node, finish, is_interface_kind, node_name};

/// Records each `@cacheControl` on the subgraph state, and checks its arguments, the federation
/// version and, with the cache link, the subgraph's own definitions.
pub struct CacheControlRule {
    version_reported: bool,
}

impl<'a> SubgraphRule<'a> for CacheControlRule {
    const NAME: &'static str = "CacheControlRule";

    fn new(context: &mut SubgraphValidationContext<'a>) -> Self {
        let names = resolve_names(context);
        if let Some(names) = names.as_ref().filter(|names| names.linked) {
            check_own_definitions(context, names);
        }
        context.state_builder.cache_control = names;
        CacheControlRule {
            version_reported: false,
        }
    }
}

impl<'a> Visitor<'a, SubgraphValidationContext<'a>> for CacheControlRule {
    fn kinds(&self) -> crate::graphql_core::VisitKinds {
        crate::graphql_core::VisitKinds::enter(&[Kind::Directive])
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

/// The names `@cacheControl` goes by: imported from the cache link (renamed or not, or
/// `@cache__cacheControl` without an import), or a `@composeDirective` whose definition matches
/// the spec's.
fn resolve_names(context: &SubgraphValidationContext<'_>) -> Option<CacheControlNames> {
    let document = context.get_document();
    let schema_directives = || {
        document.definitions.iter().flat_map(|d| match d {
            Definition::SchemaDefinition(s) => s.directives.as_slice(),
            Definition::SchemaExtension(s) => s.directives.as_slice(),
            _ => &[],
        })
    };

    for directive in schema_directives().filter(|d| d.name.value == "link") {
        let Ok(Some(link)) = parse_link_directive(directive) else {
            continue;
        };
        if link.identity != CACHE_LINK_IDENTITY {
            continue;
        }
        let imported = |name: &str| {
            link.imports.iter().find(|im| strip_at(&im.name) == name).map(|im| {
                im.alias
                    .as_deref()
                    .filter(|a| !a.is_empty())
                    .map_or(name, strip_at)
                    .into()
            })
        };
        return Some(CacheControlNames {
            directive: imported("cacheControl").unwrap_or_else(|| "cache__cacheControl".into()),
            scope: imported("CacheControlScope").unwrap_or_else(|| "cache__CacheControlScope".into()),
            linked: true,
        });
    }

    for directive in
        schema_directives().filter(|d| context.is_available_federation_directive("composeDirective", &d.name.value))
    {
        let Some(Value::String(name)) = directive
            .arguments
            .iter()
            .find(|arg| arg.name.value == "name")
            .map(|arg| &arg.value)
        else {
            continue;
        };
        let name = strip_at(&name.value);
        let definition = document.definitions.iter().find_map(|d| match d {
            Definition::DirectiveDefinition(d) if d.name.value == name => Some(d),
            _ => None,
        });
        if let Some(scope) = definition.and_then(|d| matching_scope(d, document, None)) {
            return Some(CacheControlNames {
                directive: name.into(),
                scope,
                linked: false,
            });
        }
    }

    None
}

/// With the cache link, a subgraph may declare the definitions itself, but they must match.
fn check_own_definitions(context: &mut SubgraphValidationContext<'_>, names: &CacheControlNames) {
    let document = context.get_document();
    let mut mismatch = None;
    for definition in &document.definitions {
        match definition {
            Definition::DirectiveDefinition(d)
                if d.name.value == names.directive
                    && matching_scope(d, document, Some(&names.scope)).as_ref() != Some(&names.scope) =>
            {
                mismatch = Some(format!("@{}", names.directive));
            }
            Definition::EnumTypeDefinition(e)
                if e.name.value == names.scope && !is_scope_enum(e.values.iter().map(|v| v.name.value.as_str())) =>
            {
                mismatch = Some(names.scope.to_string());
            }
            _ => {}
        }
    }
    if let Some(name) = mismatch {
        context.report_error(GraphQLError::with_code(
            format!(
                "Invalid definition for \"{name}\": it must match the definition of {CACHE_LINK_IDENTITY}/v0.1, or be left out"
            ),
            "DIRECTIVE_DEFINITION_INVALID",
        ));
    }
}

impl CacheControlRule {
    fn directive<'a>(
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

        let parent = find_annotated_node(info, "Could not find the node annotated with @cacheControl")?;
        let parent_name = node_name(parent);
        let (type_name, field_name) = match parent {
            NodeRef::FieldDefinition(_) => {
                let Some(type_def) = context.type_node_info.get_type_def() else {
                    return Err(JsError::error(
                        "Could not find the parent type of the field annotated with @cacheControl",
                    ));
                };
                (node_name(type_def), Some(parent_name))
            }
            _ => (parent_name, None),
        };

        let Some(hint) = parse_arguments(context, node, type_name, field_name) else {
            return Ok(());
        };
        let Some(hint) = hint.normalize() else {
            return Ok(());
        };

        match (parent, field_name) {
            (NodeRef::FieldDefinition(_), Some(field_name)) => {
                let type_kind = context.type_node_info.get_type_def().map(|t| t.kind());
                if type_kind.is_some_and(is_interface_kind) {
                    context
                        .state_builder
                        .interface_type()
                        .field()
                        .set_cache_control(type_name, field_name, hint)?;
                } else {
                    context
                        .state_builder
                        .object_type()
                        .field()
                        .set_cache_control(type_name, field_name, hint)?;
                }
            }
            _ if matches!(parent.kind(), Kind::ObjectTypeDefinition | Kind::ObjectTypeExtension) => {
                context.state_builder.object_type().set_cache_control(type_name, hint)?;
            }
            _ if is_interface_kind(parent.kind()) => {
                context
                    .state_builder
                    .interface_type()
                    .set_cache_control(type_name, hint)?;
            }
            // ponytail: a union's hint is dropped silently (`@join__directive` can't sit on a
            // union); the spec's composition hint needs a hints channel this composition lacks.
            _ => return Ok(()),
        }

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
            ("maxAge", Value::Int(value)) => value.value.parse().map(|v| hint.max_age = Some(v)).is_ok(),
            // `PUBLIC` is the same as no scope: `PRIVATE` always wins.
            ("scope", Value::Enum(value)) if value.value == "PUBLIC" => true,
            ("scope", Value::Enum(value)) if value.value == "PRIVATE" => {
                hint.private = true;
                true
            }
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

fn strip_at(name: &str) -> &str {
    name.strip_prefix('@').unwrap_or(name)
}

/// After the visit: the interface hints composition produces, the scope enum and the
/// `@composeDirective` import taken out of what reaches the supergraph, and the definitions
/// composition supplies for the graphql rules (cache link only, when the subgraph has none).
pub(crate) fn after_visit(
    builder: &mut crate::subgraph::state::SubgraphStateBuilder,
    document: &crate::graphql_core::Document,
) -> JsResult<Vec<Definition>> {
    let Some(names) = builder.cache_control.clone() else {
        return Ok(Vec::new());
    };
    let state = &mut builder.state;

    derive_interface_hints(state);

    if matches!(state.types.get(&names.scope), Some(SubgraphType::Enum(_))) {
        state.types.shift_remove(&names.scope);
    }
    if !names.linked {
        for link in &mut state.links {
            link.imports
                .retain(|im| strip_at(im.alias.as_deref().unwrap_or(&im.name)) != names.directive);
        }
    }

    if !names.linked {
        return Ok(Vec::new());
    }
    let declared = |name: &str, directive: bool| {
        document.definitions.iter().any(|d| match d {
            Definition::DirectiveDefinition(d) => directive && d.name.value == name,
            d => !directive && d.name().is_some_and(|n| n.value == name),
        })
    };
    Ok(
        crate::graphql_core::parse(&crate::specifications::cache_control::definitions_sdl(&names))?
            .definitions
            .into_iter()
            .filter(|d| match d {
                Definition::DirectiveDefinition(_) => !declared(&names.directive, true),
                _ => !declared(&names.scope, false),
            })
            .collect(),
    )
}

/// 2.3: an interface gets its implementations' hints in the subgraph. Its type: the lowest
/// `maxAge` when every implementation has one or `inheritMaxAge`, `inheritMaxAge` when all
/// inherit, private when any is. Its fields: the lowest `maxAge` and private-if-any of the
/// implementations' hinted fields. Merged with the interface's own as the stricter of the two.
fn derive_interface_hints(state: &mut SubgraphState) {
    /// An interface's name, its type's hint and its fields' hints.
    type Derived = (Atom, Option<CacheControl>, Vec<(Atom, CacheControl)>);
    let mut derived: Vec<Derived> = Vec::new();
    for (name, ty) in &state.types {
        let SubgraphType::Interface(interface) = ty else {
            continue;
        };
        if interface.is_interface_object {
            continue;
        }
        let implementations: Vec<_> = state
            .types
            .values()
            .filter_map(|t| match t {
                SubgraphType::Object(o) if o.interfaces.contains(name) => Some(o),
                _ => None,
            })
            .collect();
        if implementations.is_empty() {
            continue;
        }

        let hints: Vec<Option<CacheControl>> = implementations.iter().map(|o| o.cache_control).collect();
        let all_set = hints
            .iter()
            .all(|h| h.is_some_and(|h| h.max_age.is_some() || h.inherit_max_age));
        let max_age = hints.iter().flatten().filter_map(|h| h.max_age).min();
        let type_hint = CacheControl {
            max_age: max_age.filter(|_| all_set),
            private: hints.iter().flatten().any(|h| h.private),
            inherit_max_age: all_set && max_age.is_none(),
        }
        .normalize();

        let field_hints = interface
            .fields
            .keys()
            .filter_map(|field| {
                let hints: Vec<CacheControl> = implementations
                    .iter()
                    .filter_map(|o| o.fields.get(field)?.details().cache_control)
                    .collect();
                let hint = CacheControl {
                    max_age: hints.iter().filter_map(|h| h.max_age).min(),
                    private: hints.iter().any(|h| h.private),
                    inherit_max_age: false,
                }
                .normalize()?;
                Some((field.clone(), hint))
            })
            .collect();
        derived.push((name.clone(), type_hint, field_hints));
    }

    for (name, type_hint, field_hints) in derived {
        let Some(SubgraphType::Interface(interface)) = state.types.get_mut(&name) else {
            continue;
        };
        if let Some(hint) = type_hint {
            interface.cache_control = Some(interface.cache_control.map_or(hint, |own| own.stricter(hint)));
        }
        for (field, hint) in field_hints {
            if let Some(field) = interface.fields.get_mut(&field) {
                let details = field.details_mut();
                details.cache_control = Some(details.cache_control.map_or(hint, |own| own.stricter(hint)));
            }
        }
    }
}
