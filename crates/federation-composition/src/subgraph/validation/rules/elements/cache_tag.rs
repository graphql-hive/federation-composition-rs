//! `@cacheTag` (Apollo Federation v2.12). NOTE(port): not in upstream.
//!
//! The same rules, messages and codes as Apollo's composition. `@cacheTag` goes on root fields
//! and on resolvable entities; a root field's `format`
//! may reference `{$args.…}`, an entity's `{$key.…}` of fields in every `@key`, and each
//! reference ends on a non-list scalar or enum.

use std::collections::BTreeMap;
use std::fmt;

use crate::cache::TagFormat;
use crate::connectors::mapping::__internal::{Expr, Head};
use crate::connectors::mapping::{expression_end, Selection as Mapping, StringTemplate, UNTERMINATED};
use crate::connectors::ConnectVersion;
use crate::graphql_core::{
    Directive, GraphQLError, Kind, NodeRef, Selection, SelectionSet, Type, Value, VisitAction, VisitInfo, Visitor,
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

            let (errors, _) = validate_format(
                context,
                format,
                "$args",
                WRONG_NAMESPACE_ON_ROOT_FIELD,
                &|name| field.arguments.iter().find(|a| a.name.value == name).map(|a| &a.ty),
                |name| format!("unknown field \"{name}\""),
            );
            report(context, errors, format);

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

            let errors = validate_on_entity(context, parent_name, &keys, format);
            report(context, errors, format);

            context.state_builder.object_type().set_cache_tag(parent_name, format)?;
        }
        _ => {}
    }

    Ok(())
}

/// Reports Apollo's errors, or Hive Router's when Apollo finds none.
fn report(context: &mut SubgraphValidationContext<'_>, mut errors: Vec<(String, &'static str)>, format: &str) {
    if errors.is_empty() {
        errors = hive_router_errors(format);
    }
    for (message, code) in errors {
        context.report_error(GraphQLError::with_code(message, code));
    }
}

/// What Apollo accepts but Hive Router can't use, for a `format` Apollo finds no error in.
/// - Fixed text starting with one of the router's own CDN cache tag prefixes
///   ([`reserved_prefix`](crate::cache::reserved_prefix)), so a purge by one would hit the other.
/// - A format that isn't a [`TagFormat`], such as `{$key { upc }}` or `{$key . upc}`: the
///   router can't read it, and a format it can't read stops caching for its whole type or field.
fn hive_router_errors(format: &str) -> Vec<(String, &'static str)> {
    let mut errors = Vec::new();
    if let Some(prefix) = crate::cache::reserved_prefix(format) {
        errors.push((
            format!(
                "cacheTag format \"{format}\" starts with \"{prefix}\", which Hive Router uses for its own CDN cache tags"
            ),
            RESERVED_PREFIX,
        ));
    }
    if let Err(error) = TagFormat::parse(format) {
        errors.push((
            invalid_format(format!("Hive Router can't read it: {error}")),
            INVALID_FORMAT,
        ));
    }
    errors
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

const WRONG_NAMESPACE_ON_ROOT_FIELD: (&str, &str) = (
    "cacheTag applied on root fields can only reference arguments in format using $args",
    ON_ROOT_FIELD,
);
const WRONG_NAMESPACE_ON_ENTITY: (&str, &str) = (
    "cacheTag applied on types can only reference arguments in format using $key",
    ON_ENTITY,
);

/// The errors of `format`'s expressions, each of which must use `namespace` (`wrong_namespace` otherwise) and select a
/// path of fields `lookup` finds, and the selections of the ones that do.
fn validate_format<'c>(
    context: &'c SubgraphValidationContext<'_>,
    format: &str,
    namespace: &str,
    wrong_namespace: (&str, &'static str),
    lookup: &dyn Fn(&str) -> Option<&'c Type>,
    unknown_field: fn(&str) -> String,
) -> (Vec<(String, &'static str)>, Vec<SelectionTrie>) {
    let expressions = match parse_template(format) {
        Ok(expressions) => expressions,
        Err(message) => return (vec![(invalid_format(message), INVALID_FORMAT)], Vec::new()),
    };
    let mut errors = Vec::new();
    let mut selections = Vec::new();
    for expression in expressions {
        match expression {
            Expression::Invalid(text) => errors.push((invalid_format(format!("\"{text}\"")), INVALID_FORMAT)),
            Expression::Variable { namespace: used, .. } if used != namespace => {
                errors.push((wrong_namespace.0.to_string(), wrong_namespace.1))
            }
            Expression::Variable { selection, .. } => {
                match validate_selection(context, &selection, lookup, unknown_field) {
                    Ok(()) => selections.push(selection),
                    Err(message) => errors.push((invalid_format(message), INVALID_FORMAT)),
                }
            }
            Expression::Ignored => {}
        }
    }
    (errors, selections)
}

/// The errors of `format` on the entity `type_name`: [`validate_format`]'s, then whether each
/// referenced field is in every `@key`.
fn validate_on_entity(
    context: &SubgraphValidationContext<'_>,
    type_name: &str,
    keys: &[String],
    format: &str,
) -> Vec<(String, &'static str)> {
    let (errors, selections) = validate_format(
        context,
        format,
        "$key",
        WRONG_NAMESPACE_ON_ENTITY,
        &|name| field_type(context, type_name, name),
        |name| format!("cannot create selection set with \"{name}\""),
    );
    if !errors.is_empty() {
        return errors;
    }
    let keys: Vec<SelectionSet> = keys
        .iter()
        .filter_map(|fields| parse_fields(fields).ok().flatten())
        .collect();
    if selections
        .iter()
        .all(|selection| keys.iter().all(|key| is_subset(selection, key)))
    {
        Vec::new()
    } else {
        vec![(WRONG_NAMESPACE_ON_ENTITY.0.to_string(), WRONG_NAMESPACE_ON_ENTITY.1)]
    }
}

fn invalid_format(message: impl fmt::Display) -> String {
    format!("cacheTag format is invalid: {message}")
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

/// Whether `selection` is a single path whose fields exist, whose inner elements are objects or interfaces and whose end is a non-list scalar or
/// enum.
fn validate_selection<'c>(
    context: &'c SubgraphValidationContext<'_>,
    selection: &SelectionTrie,
    lookup: &dyn Fn(&str) -> Option<&'c Type>,
    unknown_field: fn(&str) -> String,
) -> Result<(), String> {
    if selection.children.len() != 1 {
        return Err(format!(
            "invalid path element at \"{selection}\", which is not a single selection"
        ));
    }
    for (name, sub) in &selection.children {
        let ty = lookup(name).ok_or_else(|| unknown_field(name))?;
        let type_name = named_type_from_type_node(ty).name.value.as_str();
        if !sub.is_leaf() {
            if !context.get_subgraph_object_or_interface_types().contains_key(type_name) {
                return Err(format!(
                    "invalid path element \"{name}\", which is not an object or interface type"
                ));
            }
            validate_selection(
                context,
                sub,
                &|field| field_type(context, type_name, field),
                unknown_field,
            )?;
        } else {
            if is_list_type(ty) {
                return Err(format!("invalid path ending at \"{name}\", which is a list type"));
            }
            if !context.is_leaf_type(type_name) {
                return Err(format!(
                    "invalid path ending at \"{name}\", which is not a scalar type or an enum"
                ));
            }
        }
    }
    Ok(())
}

/// Whether every field `selection` references is in `key`.
fn is_subset(selection: &SelectionTrie, key: &SelectionSet) -> bool {
    selection.children.iter().all(|(name, sub)| {
        key.selections.iter().any(|s| match s {
            Selection::Field(field) if field.name.value == *name => {
                sub.children.is_empty() || field.selection_set.as_ref().is_some_and(|set| is_subset(sub, set))
            }
            _ => false,
        })
    })
}

/// The fields an expression selects: `$key.a.b` and `$key { a { b } }` are both `{ a { b } }`.
#[derive(Debug, Default, PartialEq)]
struct SelectionTrie {
    /// Sorted, as Apollo prints them.
    children: BTreeMap<String, SelectionTrie>,
}

impl SelectionTrie {
    /// Adds `path`, without list indices such as the `0` of `->first`: a field set can't select
    /// one, so the whole list counts as read.
    fn insert(&mut self, path: &[String]) {
        let mut node = self;
        for key in path.iter().filter(|key| !key.starts_with(|c: char| c.is_ascii_digit())) {
            node = node.children.entry(key.clone()).or_default();
        }
    }

    fn is_leaf(&self) -> bool {
        self.children.is_empty()
    }
}

impl fmt::Display for SelectionTrie {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, (key, sub)) in self.children.iter().enumerate() {
            if i > 0 {
                f.write_str(" ")?;
            }
            if sub.is_leaf() {
                f.write_str(key)?;
            } else {
                write!(f, "{key} {{ {sub} }}")?;
            }
        }
        Ok(())
    }
}

/// A `{…}` of a format.
#[derive(Debug, PartialEq)]
enum Expression {
    /// A path from `$namespace`, with the fields it reads.
    Variable {
        namespace: String,
        selection: SelectionTrie,
    },
    /// A path that doesn't start at a variable, such as `$.a` or `@`, which Apollo doesn't check.
    Ignored,
    /// Anything else, such as a selection set or a literal, as written but trimmed.
    Invalid(String),
}

/// The `{…}` expressions of `format`, parsed with the latest Connectors grammar. Connect
/// versions differ only on formats that are an error either way, as Hive Router reads just the
/// plain paths every version parses alike ([`TagFormat`]). A parse error has this crate's
/// message, except for an unclosed `{`, which has Apollo's.
fn parse_template(format: &str) -> Result<Vec<Expression>, String> {
    let template = StringTemplate::parse(format, ConnectVersion::V0_4).map_err(|error| {
        if error.reason == UNTERMINATED {
            "Invalid expression, missing closing }".to_string()
        } else {
            error.to_string()
        }
    })?;
    Ok(template
        .expressions_with_offsets()
        .map(|(start, selection)| {
            let source = &format[start..expression_end(format, start).unwrap_or(format.len())];
            expression(source, selection)
        })
        .collect())
}

/// The variable a path starts at and what it reads of it, through
/// `->method`s, `?` and sub-selections.
fn expression(source: &str, selection: &Mapping) -> Expression {
    match &selection.0 {
        Expr::Path(Head::Variable(variable), _, _) => {
            let mut trie = SelectionTrie::default();
            for read in selection.selection_inputs() {
                if read.variable == *variable {
                    trie.insert(&read.path);
                }
            }
            Expression::Variable {
                namespace: format!("${variable}"),
                selection: trie,
            }
        }
        Expr::Path(..) => Expression::Ignored,
        _ => Expression::Invalid(source.trim().to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(expression: &str) -> Expression {
        let mut expressions = parse_template(&format!("{{{expression}}}")).unwrap();
        assert_eq!(expressions.len(), 1);
        expressions.remove(0)
    }

    fn variable(expression: &str) -> (String, String) {
        match parse(expression) {
            Expression::Variable { namespace, selection } => (namespace, selection.to_string()),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn expressions() {
        assert_eq!(variable("$key.upc"), ("$key".into(), "upc".into()));
        assert_eq!(variable(" $key . test.a "), ("$key".into(), "test { a }".into()));
        assert_eq!(variable("$key { upc name }"), ("$key".into(), "name upc".into()));
        assert_eq!(
            variable("$args { first country }"),
            ("$args".into(), "country first".into())
        );
        assert_eq!(variable("$key {}"), ("$key".into(), "".into()));
        assert_eq!(variable("$key"), ("$key".into(), "".into()));
        assert_eq!(variable("$key.test { a c }"), ("$key".into(), "test { a c }".into()));
        assert_eq!(variable("$args.x->first"), ("$args".into(), "x".into()));
        assert_eq!(variable("$key.items->first.id"), ("$key".into(), "items { id }".into()));
        assert_eq!(variable("$this.id"), ("$this".into(), "id".into()));
        assert_eq!(parse(" namedField "), Expression::Invalid("namedField".into()));
        assert_eq!(parse("$.x"), Expression::Ignored);
        assert_eq!(
            parse_template("a{$key.id"),
            Err("Invalid expression, missing closing }".into())
        );
        assert!(parse_template("{$key.}").is_err());
    }
}
