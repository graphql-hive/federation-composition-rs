//! `@cacheTag` (Apollo Federation v2.12). NOTE(port): not in upstream.
//!
//! The same rules and error codes as Apollo's composition, with this crate's own messages.
//! `@cacheTag` goes on root fields and on resolvable entities. Its `format` must be a
//! [`TagFormat`], the format Hive Router builds tags from: a root field's values reference
//! `{$args.…}`, an entity's `{$key.…}` of fields in every `@key`, and each value ends on a
//! scalar or enum, with no list anywhere on its path. A format isn't empty and its fixed text is
//! printable ASCII without spaces, what a CDN cache tag header takes. Fixed text at the start can't
//! use one of the router's reserved
//! prefixes ([`reserved_prefix`](crate::cache::reserved_prefix)).

use crate::cache::TagFormat;
use crate::graphql_core::{
    Definition, Directive, GraphQLError, InputValueDefinition, Kind, NodeRef, Selection, SelectionSet, Type, Value,
    VisitAction, VisitInfo, Visitor,
};
use crate::subgraph::helpers::{named_type_from_type_node, parse_fields, validate_directive_against_original};
use crate::subgraph::state::SpecName;
use crate::subgraph::validation::validation_context::{SubgraphRule, SubgraphValidationContext};
use crate::utils::js::{JsError, JsResult};

use super::list_size::is_list_type;
use super::{find_annotated_node, finish, is_interface_kind, node_name};

const INVALID_FORMAT: &str = "CACHE_TAG_INVALID_FORMAT";
const ON_ROOT_FIELD: &str = "CACHE_TAG_INVALID_FORMAT_ARGUMENT_ON_ROOT_FIELD";
const ON_ENTITY: &str = "CACHE_TAG_INVALID_FORMAT_ARGUMENT_ON_ENTITY";
const NON_ROOT_FIELD: &str = "CACHE_TAG_APPLIED_TO_NON_ROOT_FIELD";
const ENTITY_NOT_RESOLVABLE: &str = "CACHE_TAG_ENTITY_NOT_RESOLVABLE";
const RESERVED_PREFIX: &str = "CACHE_TAG_RESERVED_PREFIX";

/// `@cacheTag(format:)` on root fields and resolvable entities (`@interfaceObject` ones too).
pub struct CacheTagRules {}

impl<'a> SubgraphRule<'a> for CacheTagRules {
    const NAME: &'static str = "CacheTagRules";

    fn new(_context: &mut SubgraphValidationContext<'a>) -> Self {
        CacheTagRules {}
    }
}

impl<'a> Visitor<'a, SubgraphValidationContext<'a>> for CacheTagRules {
    /// PERF: the kinds the callbacks below act on, so `visit_in_parallel` skips the others.
    fn kinds(&self) -> crate::graphql_core::VisitKinds {
        use crate::graphql_core::{Kind, VisitKinds};
        VisitKinds::enter(&[Kind::DirectiveDefinition, Kind::Directive])
    }

    fn enter(
        &mut self,
        node: NodeRef<'a>,
        cx: &mut SubgraphValidationContext<'a>,
        info: &VisitInfo<'a, '_>,
    ) -> VisitAction {
        let result = match node {
            NodeRef::DirectiveDefinition(node) => validate_directive_against_original(node, "cacheTag", cx),
            NodeRef::Directive(node) => directive(node, cx, info),
            _ => Ok(()),
        };
        finish(cx, result)
    }
}

fn directive<'a>(
    node: &'a Directive,
    context: &mut SubgraphValidationContext<'a>,
    info: &VisitInfo<'a, '_>,
) -> JsResult<()> {
    if !context.is_available_federation_directive("cacheTag", &node.name.value) {
        return Ok(());
    }

    // A missing or non-string `format` is reported by the directive validation.
    let Some(Value::String(format)) = node
        .arguments
        .iter()
        .find(|arg| arg.name.value == "format")
        .map(|arg| &arg.value)
    else {
        return Ok(());
    };
    let format = format.value.as_str();

    context.state_builder.mark_spec_as_used(SpecName::CacheTag);

    let parent = find_annotated_node(info, "Could not find the node annotated with @cacheTag")?;
    let parent_name = node_name(parent);

    match parent {
        NodeRef::FieldDefinition(field) => {
            let Some(type_def) = context.type_node_info.get_type_def() else {
                return Err(JsError::error(
                    "Could not find the parent type of the field annotated with @cacheTag",
                ));
            };
            let type_name = node_name(type_def);

            let roots = &context.state_builder.root_type_names;
            let is_root = !is_interface_kind(type_def.kind())
                && [&roots.query, &roots.mutation, &roots.subscription]
                    .iter()
                    .any(|root| *root == type_name);
            if !is_root {
                context.report_error(GraphQLError::with_code(
                    format!(
                        "error on field \"{parent_name}\" on type \"{type_name}\": cacheTag can only apply on root fields or entity types"
                    ),
                    NON_ROOT_FIELD,
                ));
                return Ok(());
            }

            let errors = validate_format(
                context,
                format,
                &Target::RootField {
                    coordinate: format!("{type_name}.{parent_name}"),
                    arguments: &field.arguments,
                },
            );
            report(context, errors);

            context
                .state_builder
                .object_type()
                .field()
                .set_cache_tag(type_name, parent_name, format)?;
        }
        _ if matches!(parent.kind(), Kind::ObjectTypeDefinition | Kind::ObjectTypeExtension) => {
            let keys = entity_keys(context, parent_name);
            if keys.is_empty() {
                context.report_error(GraphQLError::with_code(
                    format!(
                        "Object \"{parent_name}\" is not an entity. cacheTag can only apply on resolvable entities, object containing at least 1 @key directive and resolvable"
                    ),
                    ENTITY_NOT_RESOLVABLE,
                ));
                return Ok(());
            }

            let errors = validate_format(
                context,
                format,
                &Target::Entity {
                    type_name: parent_name,
                    keys: &keys,
                },
            );
            report(context, errors);

            context.state_builder.object_type().set_cache_tag(parent_name, format)?;
        }
        _ => {}
    }

    Ok(())
}

fn report(context: &mut SubgraphValidationContext<'_>, errors: Vec<(String, &'static str)>) {
    for (message, code) in errors {
        context.report_error(GraphQLError::with_code(message, code));
    }
}

/// The `fields` of each `@key` of `type_name`, or none if no `@key` is resolvable.
fn entity_keys(context: &SubgraphValidationContext<'_>, type_name: &str) -> Vec<String> {
    let Some(ty) = context.get_subgraph_object_or_interface_types().get(type_name) else {
        return Vec::new();
    };
    let mut resolvable = false;
    let mut keys = Vec::new();
    for key in ty
        .directives
        .iter()
        .filter(|d| context.is_available_federation_directive("key", &d.name.value))
    {
        let arg = |name: &str| key.arguments.iter().find(|a| a.name.value == name).map(|a| &a.value);
        if !matches!(arg("resolvable"), Some(Value::Boolean(b)) if !b.value) {
            resolvable = true;
        }
        if let Some(Value::String(fields)) = arg("fields") {
            keys.push(fields.value.to_string());
        }
    }
    if resolvable {
        keys
    } else {
        Vec::new()
    }
}

/// What a `@cacheTag` is on, which decides what its format's values can reference.
enum Target<'a> {
    /// A root field, whose values read its arguments: `{$args.…}`.
    RootField {
        /// `Type.field`.
        coordinate: String,
        arguments: &'a [InputValueDefinition],
    },
    /// A resolvable entity, whose values read fields of every `@key`: `{$key.…}`.
    Entity { type_name: &'a str, keys: &'a [String] },
}

impl Target<'_> {
    fn namespace(&self) -> &'static str {
        match self {
            Target::RootField { .. } => "$args",
            Target::Entity { .. } => "$key",
        }
    }

    fn code(&self) -> &'static str {
        match self {
            Target::RootField { .. } => ON_ROOT_FIELD,
            Target::Entity { .. } => ON_ENTITY,
        }
    }

    /// `on field "Query.user"` or `on type "User"`.
    fn describe(&self) -> String {
        match self {
            Target::RootField { coordinate, .. } => format!("on field \"{coordinate}\""),
            Target::Entity { type_name, .. } => format!("on type \"{type_name}\""),
        }
    }
}

/// The errors of `format` on `target`: whether it's a [`TagFormat`], doesn't start with a
/// reserved prefix, and whether each value uses the target's namespace and reads a path that
/// exists, goes through input objects (arguments) or objects and interfaces (keys), none of them
/// lists, and ends on a non-list scalar or enum (on an entity, also one in every `@key`).
fn validate_format(
    context: &SubgraphValidationContext<'_>,
    format: &str,
    target: &Target<'_>,
) -> Vec<(String, &'static str)> {
    let mut errors = Vec::new();
    if let Some(prefix) = crate::cache::reserved_prefix(format) {
        errors.push((
            format!(
                "cacheTag format \"{format}\" starts with \"{prefix}\", which Hive Router uses for its own CDN cache tags"
            ),
            RESERVED_PREFIX,
        ));
    }
    let tag_format = match TagFormat::parse(format) {
        Ok(tag_format) => tag_format,
        Err(reason) => {
            errors.push((
                format!("cacheTag format \"{format}\" is invalid: {reason}"),
                INVALID_FORMAT,
            ));
            return errors;
        }
    };
    if let Some(reason) = tag_format.cdn_problem() {
        errors.push((
            format!("cacheTag format \"{format}\" is invalid: {reason}"),
            INVALID_FORMAT,
        ));
    }
    let keys: Vec<SelectionSet> = match target {
        Target::RootField { .. } => Vec::new(),
        Target::Entity { keys, .. } => keys
            .iter()
            .filter_map(|fields| parse_fields(fields).ok().flatten())
            .collect(),
    };
    for (namespace, path) in tag_format.values() {
        let value = format!("{namespace}.{}", path.join("."));
        if let Err(reason) = validate_value(context, target, namespace, path, &keys) {
            errors.push((
                format!(
                    "cacheTag format \"{format}\" {} is invalid: \"{value}\" {reason}",
                    target.describe()
                ),
                target.code(),
            ));
        }
    }
    errors
}

/// Why the value `{namespace.path}` can't be used on `target`.
fn validate_value(
    context: &SubgraphValidationContext<'_>,
    target: &Target<'_>,
    namespace: &str,
    path: &[Box<str>],
    keys: &[SelectionSet],
) -> Result<(), String> {
    let expected = target.namespace();
    if namespace != expected {
        return Err(match target {
            Target::RootField { .. } => {
                format!("uses \"{namespace}\", but root fields can only reference their arguments, with \"$args\"")
            }
            Target::Entity { .. } => {
                format!("uses \"{namespace}\", but entities can only reference their @key fields, with \"$key\"")
            }
        });
    }

    let (first, rest) = path.split_first().expect("a TagFormat value has a path");
    let mut ty = match target {
        Target::RootField { coordinate, arguments } => arguments
            .iter()
            .find(|a| a.name.value == **first)
            .map(|a| &a.ty)
            .ok_or_else(|| format!("references \"{first}\", which is not an argument of \"{coordinate}\""))?,
        Target::Entity { type_name, .. } => field_type(context, type_name, first)
            .ok_or_else(|| format!("references \"{first}\", which is not a field of \"{type_name}\""))?,
    };
    let mut name = first;
    for segment in rest {
        // Hive Router can't read a field from a list.
        if is_list_type(ty) {
            return Err(format!("goes through \"{name}\", which is a list"));
        }
        let type_name = named_type_from_type_node(ty).name.value.as_str();
        // Arguments are input objects, key fields are objects or interfaces.
        ty = match target {
            Target::RootField { .. } => input_field_type(context, type_name, segment),
            Target::Entity { .. } => context
                .get_subgraph_object_or_interface_types()
                .contains_key(type_name)
                .then(|| field_type(context, type_name, segment)),
        }
        .ok_or_else(|| {
            let expected = match target {
                Target::RootField { .. } => "an input object type",
                Target::Entity { .. } => "an object or interface type",
            };
            format!("goes through \"{name}\" of type \"{type_name}\", which is not {expected}")
        })?
        .ok_or_else(|| format!("references \"{segment}\", which is not a field of \"{type_name}\""))?;
        name = segment;
    }
    if is_list_type(ty) {
        return Err(format!("ends on \"{name}\", which is a list"));
    }
    let type_name = named_type_from_type_node(ty).name.value.as_str();
    if !context.is_leaf_type(type_name) {
        return Err(format!(
            "ends on \"{name}\" of type \"{type_name}\", which is not a scalar or enum"
        ));
    }
    if matches!(target, Target::Entity { .. }) && !keys.iter().all(|key| in_key(path, key)) {
        return Err("is not part of every @key".to_string());
    }
    Ok(())
}

/// The type of the field `field_name` of the object or interface `type_name`.
fn field_type<'c>(context: &'c SubgraphValidationContext<'_>, type_name: &str, field_name: &str) -> Option<&'c Type> {
    context
        .get_subgraph_object_or_interface_types()
        .get(type_name)?
        .fields
        .iter()
        .find(|f| f.name.value == field_name)
        .map(|f| &f.ty)
}

/// The type of the field `field_name` of the input object `type_name`, or `None` when
/// `type_name` isn't an input object.
fn input_field_type<'c>(
    context: &SubgraphValidationContext<'c>,
    type_name: &str,
    field_name: &str,
) -> Option<Option<&'c Type>> {
    let mut definitions = context
        .get_document()
        .definitions
        .iter()
        .filter_map(|definition| match definition {
            Definition::InputObjectTypeDefinition(d) if d.name.value == type_name => Some(&d.fields),
            Definition::InputObjectTypeExtension(d) if d.name.value == type_name => Some(&d.fields),
            _ => None,
        })
        .peekable();
    definitions.peek()?;
    Some(
        definitions
            .flatten()
            .find(|f| f.name.value == field_name)
            .map(|f| &f.ty),
    )
}

/// Whether `key` selects the field `path`.
fn in_key(path: &[Box<str>], key: &SelectionSet) -> bool {
    let Some((first, rest)) = path.split_first() else {
        return true;
    };
    key.selections.iter().any(|s| match s {
        Selection::Field(field) if field.name.value == **first => {
            rest.is_empty() || field.selection_set.as_ref().is_some_and(|set| in_key(rest, set))
        }
        _ => false,
    })
}
