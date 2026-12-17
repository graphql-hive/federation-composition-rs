//! Hive's `@cacheControl` (see [`crate::specifications::cache_control`]). NOTE(port): not in upstream.

use crate::graphql_core::{
    Atom, Definition, Directive, GraphQLError, Kind, NodeRef, Value, VisitAction, VisitInfo, Visitor,
};
use crate::specifications::cache_control::{
    definition_problem, definitions_sdl, is_scope_enum, CacheControl, CacheControlNames, CACHE_LINK_IDENTITY,
};
use crate::specifications::link::parse_link_directive;
use crate::subgraph::state::{SpecName, SubgraphState, SubgraphType};
use crate::subgraph::validation::validation_context::{SubgraphRule, SubgraphValidationContext};
use crate::utils::collections::IndexMap;
use crate::utils::js::{JsError, JsResult};

use super::{find_annotated_node, finish, node_name};

/// Records each `@cacheControl` on the subgraph state, and checks its arguments, the federation
/// version and the subgraph's own definitions.
pub struct CacheControlRule<'a> {
    version_reported: bool,
    /// Each type definition or extension with a hint: its type, hint and fields (2.2).
    blocks: Vec<(&'a str, CacheControl, Vec<&'a str>)>,
}

impl<'a> SubgraphRule<'a> for CacheControlRule<'a> {
    const NAME: &'static str = "CacheControlRule";

    fn new(context: &mut SubgraphValidationContext<'a>) -> Self {
        let names = resolve_names(context);
        if let Some((names, scope_imported)) = &names {
            if !scope_imported {
                context.report_error(GraphQLError::with_code(
                    format!(
                        "The {CACHE_LINK_IDENTITY}/v0.1 @link imports @cacheControl without CacheControlScope: import both, as in import: [\"@cacheControl\", \"CacheControlScope\"]"
                    ),
                    "INVALID_LINK_DIRECTIVE_USAGE",
                ));
            }
            check_own_definitions(context, names);
        }
        context.state_builder.cache_control = names.map(|(names, _)| names);
        CacheControlRule {
            version_reported: false,
            blocks: Vec::new(),
        }
    }
}

impl<'a> Visitor<'a, SubgraphValidationContext<'a>> for CacheControlRule<'a> {
    fn kinds(&self) -> crate::graphql_core::VisitKinds {
        crate::graphql_core::VisitKinds::enter_leave(&[Kind::Directive], &[Kind::Document])
    }

    fn leave(
        &mut self,
        _node: NodeRef<'a>,
        cx: &mut SubgraphValidationContext<'a>,
        _info: &VisitInfo<'a, '_>,
    ) -> VisitAction {
        let result = apply_blocks(std::mem::take(&mut self.blocks), cx);
        finish(cx, result)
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

/// The names `@cacheControl` and its scope enum go by: imported from the cache link, renamed or
/// not, and whether the enum is imported. Linking without importing `@cacheControl` doesn't opt
/// in, and a subgraph's own `@cacheControl` is an ordinary directive.
fn resolve_names(context: &SubgraphValidationContext<'_>) -> Option<(CacheControlNames, bool)> {
    let document = context.get_document();
    let link = document
        .definitions
        .iter()
        .flat_map(|d| match d {
            Definition::SchemaDefinition(s) => s.directives.as_slice(),
            Definition::SchemaExtension(s) => s.directives.as_slice(),
            _ => &[],
        })
        .filter(|d| d.name.value == "link")
        .filter_map(|d| parse_link_directive(d).ok().flatten())
        .find(|link| link.identity == CACHE_LINK_IDENTITY)?;
    let imported = |name: &str| {
        link.imports.iter().find(|im| strip_at(&im.name) == name).map(|im| {
            im.alias
                .as_deref()
                .filter(|a| !a.is_empty())
                .map_or(name, strip_at)
                .into()
        })
    };
    let directive = imported("cacheControl")?;
    let scope = imported("CacheControlScope");
    let scope_imported = scope.is_some();
    let scope = scope.unwrap_or_else(|| "CacheControlScope".into());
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
                if e.name.value == names.scope && !is_scope_enum(e.values.iter().map(|v| v.name.value.as_str())) =>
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

        let parent = find_annotated_node(info, "Could not find the node annotated with @cacheControl")?;
        // On an interface or a union, the graphql rules report the location.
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
        let fields = match parent_type {
            NodeRef::ObjectTypeDefinition(t) => &t.fields,
            NodeRef::ObjectTypeExtension(t) => &t.fields,
            NodeRef::InterfaceTypeDefinition(_) | NodeRef::InterfaceTypeExtension(_) if field_name.is_some() => {
                context.report_error(GraphQLError::with_code(
                    format!(
                        "@{} can't be used on the interface field \"{type_name}.{}\": interfaces get their hints from their implementations",
                        node.name.value,
                        field_name.unwrap_or_default()
                    ),
                    "CACHE_CONTROL_INVALID_LOCATION",
                ));
                return Ok(());
            }
            _ => return Ok(()),
        };

        let Some(hint) = parse_arguments(context, node, type_name, field_name) else {
            return Ok(());
        };
        let Some(hint) = hint.normalize() else {
            return Ok(());
        };

        match field_name {
            Some(field_name) => context
                .state_builder
                .object_type()
                .field()
                .set_cache_control(type_name, field_name, hint)?,
            None => self
                .blocks
                .push((type_name, hint, fields.iter().map(|f| f.name.value.as_str()).collect())),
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

/// 2.2: a type's definition and extensions with hints. When they differ, each block's hint goes
/// onto its fields (the lower `maxAge` of the field's and the block's, private if either is) and the
/// type gets the highest `maxAge`, private only when every block is, else `inheritMaxAge` when
/// any block has it. A block without fields would cover none, so it's an error (2.5). Otherwise
/// the one hint is the type's.
fn apply_blocks(
    blocks: Vec<(&str, CacheControl, Vec<&str>)>,
    context: &mut SubgraphValidationContext<'_>,
) -> JsResult<()> {
    let mut by_type: IndexMap<&str, Vec<(CacheControl, Vec<&str>)>> = IndexMap::default();
    for (type_name, hint, fields) in blocks {
        by_type.entry(type_name).or_default().push((hint, fields));
    }
    for (type_name, blocks) in by_type {
        let first = blocks[0].0;
        if blocks.iter().all(|(hint, _)| *hint == first) {
            context
                .state_builder
                .object_type()
                .set_cache_control(type_name, first)?;
            continue;
        }
        if blocks.iter().any(|(_, fields)| fields.is_empty()) {
            let directive = context
                .state_builder
                .cache_control
                .as_ref()
                .map(|n| n.directive.clone());
            let directive = directive.unwrap_or_default();
            context.report_error(GraphQLError::with_code(
                format!(
                    "@{directive} on \"{type_name}\" has different arguments on its definition and extensions, and one of them declares no fields: move it onto the fields, or give each one the same arguments"
                ),
                "CACHE_CONTROL_BLOCK_WITHOUT_FIELDS",
            ));
            continue;
        }
        let max_age = blocks.iter().filter_map(|(h, _)| h.max_age).max();
        let type_hint = CacheControl {
            max_age,
            private: blocks.iter().all(|(h, _)| h.private),
            inherit_max_age: max_age.is_none() && blocks.iter().any(|(h, _)| h.inherit_max_age),
        };
        if let Some(hint) = type_hint.normalize() {
            context.state_builder.object_type().set_cache_control(type_name, hint)?;
        }
        for (block, fields) in blocks {
            for field_name in fields {
                // The type gets the highest maxAge, so the block's own limit has to stay on the field.
                let own = field_hint(&context.state_builder.state, type_name, field_name).unwrap_or_default();
                let max_age = own.max_age.into_iter().chain(block.max_age).min();
                let hint = CacheControl {
                    max_age,
                    private: own.private || block.private,
                    inherit_max_age: max_age.is_none() && (own.inherit_max_age || block.inherit_max_age),
                };
                if let Some(hint) = hint.normalize() {
                    context
                        .state_builder
                        .object_type()
                        .field()
                        .set_cache_control(type_name, field_name, hint)?;
                }
            }
        }
    }
    Ok(())
}

/// A field's hint, on an object type or, for an `@interfaceObject`, on the interface.
fn field_hint(state: &SubgraphState, type_name: &str, field_name: &str) -> Option<CacheControl> {
    match state.types.get(type_name)? {
        SubgraphType::Object(o) => o.fields.get(field_name)?.details().cache_control,
        SubgraphType::Interface(i) => i.fields.get(field_name)?.details().cache_control,
        _ => None,
    }
}

fn strip_at(name: &str) -> &str {
    name.strip_prefix('@').unwrap_or(name)
}

/// After the visit: the interface hints composition produces, the scope enum taken out of what
/// reaches the supergraph, and the definitions composition supplies for the graphql rules, when
/// the subgraph has none.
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

/// 2.3: an interface gets its implementations' hints in the subgraph. Its type: the lowest
/// `maxAge` when every implementation has one or `inheritMaxAge`, `inheritMaxAge` when all
/// inherit, private when any is. Its fields: the lowest `maxAge` and private-if-any of the
/// implementations' hinted fields. Unions follow the same rules, but the router works theirs out.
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
        interface.cache_control = type_hint;
        for (field, hint) in field_hints {
            if let Some(field) = interface.fields.get_mut(&field) {
                field.details_mut().cache_control = Some(hint);
            }
        }
    }
}
