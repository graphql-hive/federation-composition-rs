//! `@cacheTag` (Apollo Federation v2.12). NOTE(port): not in upstream.
//!
//! Validation ported from Apollo's `apollo-federation/src/schema/validators/cache_tag.rs`
//! (itself a port of the JS check, apollographql/federation#3274): same rules, messages and
//! codes. `@cacheTag` goes on root fields and on resolvable entities; a root field's `format`
//! may reference `{$args.…}`, an entity's `{$key.…}` of fields in every `@key`, and each
//! reference ends on a non-list scalar or enum.

use std::collections::BTreeMap;
use std::fmt;

use crate::graphql_core::{
    Directive, GraphQLError, InputValueDefinition, Kind, NodeRef, Selection, SelectionSet, Type, Value, VisitAction,
    VisitInfo, Visitor,
};
use crate::subgraph::helpers::{parse_fields, validate_directive_against_original};
use crate::subgraph::state::SpecName;
use crate::subgraph::validation::validation_context::{SubgraphRule, SubgraphValidationContext};
use crate::utils::js::{JsError, JsResult};

use super::{find_annotated_node, finish, is_interface_kind, node_name};

const INVALID_FORMAT: &str = "CACHE_TAG_INVALID_FORMAT";
const ON_ROOT_FIELD: &str = "CACHE_TAG_INVALID_FORMAT_ARGUMENT_ON_ROOT_FIELD";
const ON_ENTITY: &str = "CACHE_TAG_INVALID_FORMAT_ARGUMENT_ON_ENTITY";

/// `@cacheTag(format:)` on root fields and resolvable entities (`@interfaceObject` ones too).
pub struct CacheTagRule {}

impl<'a> SubgraphRule<'a> for CacheTagRule {
    const NAME: &'static str = "CacheTagRule";

    fn new(_context: &mut SubgraphValidationContext<'a>) -> Self {
        CacheTagRule {}
    }
}

impl<'a> Visitor<'a, SubgraphValidationContext<'a>> for CacheTagRule {
    fn kinds(&self) -> crate::graphql_core::VisitKinds {
        use crate::graphql_core::VisitKinds;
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
                    "CACHE_TAG_APPLIED_TO_NON_ROOT_FIELD",
                ));
                return Ok(());
            }

            let errors = validate_on_root_field(context, &field.arguments, format);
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
                    "CACHE_TAG_ENTITY_NOT_RESOLVABLE",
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

/// What Apollo accepts but Hive Router can't use. NOTE(port): not in Apollo.
/// - `{$key { upc }}` or `{$key . upc}`: the router reads only `$key.upc` paths, and a format it
///   can't read stops caching for its whole type or field.
/// - Fixed text starting with `subgraph-` or `type-`: the router's own CDN cache tag labels
///   (`subgraph-{subgraph}`, `type-{subgraph}-{type}`), so a purge by one would hit the other.
fn hive_router_errors(format: &str) -> Vec<(String, &'static str)> {
    let mut errors = Vec::new();
    let fixed_start = &format[..format.find('{').unwrap_or(format.len())];
    if let Some(prefix) = ["subgraph-", "type-"].into_iter().find(|p| fixed_start.starts_with(p)) {
        errors.push((
            format!(
                "cacheTag format \"{format}\" starts with \"{prefix}\", which Hive Router uses for its own CDN cache tags"
            ),
            "CACHE_TAG_RESERVED_PREFIX",
        ));
    }
    for expression in parse_template(format).unwrap_or_default() {
        if let Expression::Variable {
            namespace,
            selection,
            router_readable: false,
        } = expression
        {
            errors.push((
                invalid_format(format!(
                    "Hive Router only reads paths without spaces or selection sets, use \"{{{namespace}.{}}}\"",
                    path(&selection)
                )),
                INVALID_FORMAT,
            ));
        }
    }
    errors
}

/// `a.b` of a single-path selection `{ a { b } }`.
fn path(selection: &SelectionTrie) -> String {
    let mut segments = Vec::new();
    let mut node = selection;
    while let Some((name, child)) = node.children.iter().next() {
        segments.push(name.as_str());
        node = child;
    }
    segments.join(".")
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

/// `validate_args_on_field`: the errors of `format` on a root field with `arguments`.
fn validate_on_root_field(
    context: &SubgraphValidationContext<'_>,
    arguments: &[InputValueDefinition],
    format: &str,
) -> Vec<(String, &'static str)> {
    let expressions = match parse_template(format) {
        Ok(expressions) => expressions,
        Err(message) => return vec![(invalid_format(message), INVALID_FORMAT)],
    };
    let mut errors = Vec::new();
    for expression in expressions {
        match expression {
            Expression::Invalid(text) => errors.push((invalid_format(format!("\"{text}\"")), INVALID_FORMAT)),
            Expression::Variable { namespace, .. } if namespace != "$args" => errors.push((
                "cacheTag applied on root fields can only reference arguments in format using $args".to_string(),
                ON_ROOT_FIELD,
            )),
            Expression::Variable { selection, .. } => {
                let lookup = |name: &str| arguments.iter().find(|a| a.name.value == name).map(|a| &a.ty);
                if let Err(message) =
                    validate_selection(context, &selection, &lookup, |name| format!("unknown field \"{name}\""))
                {
                    errors.push((invalid_format(message), INVALID_FORMAT));
                }
            }
            Expression::Ignored => {}
        }
    }
    errors
}

/// `validate_args_on_object_type`: the errors of `format` on the entity `type_name`.
fn validate_on_entity(
    context: &SubgraphValidationContext<'_>,
    type_name: &str,
    keys: &[String],
    format: &str,
) -> Vec<(String, &'static str)> {
    let on_entity = || {
        (
            "cacheTag applied on types can only reference arguments in format using $key".to_string(),
            ON_ENTITY,
        )
    };
    let expressions = match parse_template(format) {
        Ok(expressions) => expressions,
        Err(message) => return vec![(invalid_format(message), INVALID_FORMAT)],
    };
    let mut errors = Vec::new();
    let mut selections = Vec::new();
    for expression in expressions {
        match expression {
            Expression::Invalid(text) => errors.push((invalid_format(format!("\"{text}\"")), INVALID_FORMAT)),
            Expression::Variable { namespace, .. } if namespace != "$key" => errors.push(on_entity()),
            Expression::Variable { selection, .. } => {
                let lookup = |name: &str| field_type(context, type_name, name);
                match validate_selection(context, &selection, &lookup, |name| {
                    format!("cannot create selection set with \"{name}\"")
                }) {
                    Ok(()) => selections.push(selection),
                    Err(message) => errors.push((invalid_format(message), INVALID_FORMAT)),
                }
            }
            Expression::Ignored => {}
        }
    }
    if !errors.is_empty() {
        return errors;
    }

    // Each referenced field must be in every `@key`.
    let keys: Vec<SelectionSet> = keys
        .iter()
        .filter_map(|fields| parse_fields(fields).ok().flatten())
        .collect();
    if !selections
        .iter()
        .all(|selection| keys.iter().all(|key| is_subset(selection, key)))
    {
        errors.push(on_entity());
    }
    errors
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

/// `validate_args_selection` / `build_selection_set`: `selection` is a single path whose fields
/// exist, whose inner elements are objects or interfaces and whose end is a non-list scalar or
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
        let type_name = named_type(ty);
        if !sub.leaf {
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
            if is_list(ty) {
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

fn named_type(ty: &Type) -> &str {
    match ty {
        Type::Named(named) => &named.name.value,
        Type::List(list) => named_type(&list.ty),
        Type::NonNull(non_null) => named_type(&non_null.ty),
    }
}

fn is_list(ty: &Type) -> bool {
    match ty {
        Type::List(_) => true,
        Type::NonNull(non_null) => is_list(&non_null.ty),
        Type::Named(_) => false,
    }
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

/// The fields an expression selects: `$key.a.b` is `{ a { b } }`.
#[derive(Debug, Default, PartialEq)]
struct SelectionTrie {
    /// Selected itself, not (only) for its sub-selection.
    leaf: bool,
    /// Sorted, as Apollo prints them.
    children: BTreeMap<String, SelectionTrie>,
}

impl fmt::Display for SelectionTrie {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut need_space = false;
        for (key, sub) in &self.children {
            if sub.children.is_empty() && !sub.leaf {
                continue;
            }
            if need_space {
                f.write_str(" ")?;
            }
            if sub.children.is_empty() {
                f.write_str(key)?;
            } else {
                write!(f, "{key} {{ {sub} }}")?;
            }
            need_space = true;
        }
        Ok(())
    }
}

/// A `{…}` of a format.
#[derive(Debug, PartialEq)]
enum Expression {
    /// `$namespace.path { sub selection }`.
    Variable {
        namespace: String,
        selection: SelectionTrie,
        /// A plain `$var.a.b` path, without spaces or a `{ … }` sub-selection: all Hive Router
        /// reads.
        router_readable: bool,
    },
    /// A bare `$`, which Apollo does not check.
    Ignored,
    /// Anything else, trimmed.
    Invalid(String),
}

/// `StringTemplate::parse`: the `{…}` expressions of `format`.
/// ponytail: Apollo parses each expression with the full Connectors selection grammar; this
/// reads what a cache tag can use (`$var`, `.field` paths, `{ field … }` sub-selections) and
/// reports anything else as `"<expression>"`, where Apollo may give its parser's message.
fn parse_template(format: &str) -> Result<Vec<Expression>, String> {
    let mut expressions = Vec::new();
    let mut rest = format;
    while let Some(start) = rest.find('{') {
        let mut depth = 0usize;
        let end = rest[start + 1..].char_indices().find_map(|(i, c)| match c {
            '{' => {
                depth += 1;
                None
            }
            '}' if depth == 0 => Some(i),
            '}' => {
                depth -= 1;
                None
            }
            _ => None,
        });
        let Some(end) = end else {
            return Err("Invalid expression, missing closing }".to_string());
        };
        let expression = &rest[start + 1..start + 1 + end];
        expressions.push(parse_expression(expression));
        rest = &rest[start + 1 + end + 1..];
    }
    Ok(expressions)
}

fn parse_expression(expression: &str) -> Expression {
    let invalid = || Expression::Invalid(expression.trim().to_string());
    let mut parser = Parser {
        input: expression.trim(),
        position: 0,
    };
    if !parser.eat('$') {
        return invalid();
    }
    let variable = parser.identifier();
    if variable.is_empty() {
        return Expression::Ignored;
    }

    let mut selection = SelectionTrie::default();
    let mut node = &mut selection;
    let mut has_path = false;
    loop {
        parser.skip_whitespace();
        if !parser.eat('.') {
            break;
        }
        parser.skip_whitespace();
        let field = parser.identifier();
        if field.is_empty() {
            return invalid();
        }
        node = node.children.entry(field.to_string()).or_default();
        has_path = true;
    }
    let path_text = parser.input[..parser.position].trim_end();
    let spaced_path = path_text.contains(|c: char| c.is_whitespace() || c == ',');
    let sub_selection = parser.eat('{');
    if sub_selection {
        if !parser.sub_selection(node) {
            return invalid();
        }
    } else if has_path {
        node.leaf = true;
    }
    parser.skip_whitespace();
    if !parser.at_end() {
        return invalid();
    }

    Expression::Variable {
        namespace: format!("${variable}"),
        selection,
        router_readable: !sub_selection && !spaced_path,
    }
}

struct Parser<'s> {
    input: &'s str,
    position: usize,
}

impl<'s> Parser<'s> {
    fn rest(&self) -> &'s str {
        &self.input[self.position..]
    }

    fn at_end(&self) -> bool {
        self.position == self.input.len()
    }

    fn eat(&mut self, c: char) -> bool {
        self.skip_whitespace();
        if self.rest().starts_with(c) {
            self.position += c.len_utf8();
            true
        } else {
            false
        }
    }

    fn skip_whitespace(&mut self) {
        let rest = self.rest();
        self.position += rest.len() - rest.trim_start_matches(|c: char| c.is_whitespace() || c == ',').len();
    }

    fn identifier(&mut self) -> &'s str {
        let rest = self.rest();
        let len = rest
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(rest.len());
        self.position += len;
        &rest[..len]
    }

    /// The fields up to the `}` closing a `{` already read.
    fn sub_selection(&mut self, node: &mut SelectionTrie) -> bool {
        loop {
            if self.eat('}') {
                return true;
            }
            self.skip_whitespace();
            let field = self.identifier();
            if field.is_empty() {
                return false;
            }
            let child = node.children.entry(field.to_string()).or_default();
            if self.eat('{') {
                if !self.sub_selection(child) {
                    return false;
                }
            } else {
                child.leaf = true;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn variable(expression: &str) -> (String, String) {
        match parse_expression(expression) {
            Expression::Variable {
                namespace, selection, ..
            } => (namespace, selection.to_string()),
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
        assert_eq!(
            parse_expression(" namedField "),
            Expression::Invalid("namedField".into())
        );
        assert_eq!(
            parse_expression("$args.x->first"),
            Expression::Invalid("$args.x->first".into())
        );
        assert_eq!(parse_expression("$.x"), Expression::Ignored);
    }

    #[test]
    fn templates() {
        assert_eq!(parse_template("users").unwrap(), vec![]);
        assert_eq!(parse_template("a-{$args.id}-b-{$args.x}").unwrap().len(), 2);
        assert_eq!(
            parse_template("a-{$args.id").unwrap_err(),
            "Invalid expression, missing closing }"
        );
    }
}
