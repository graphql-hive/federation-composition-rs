//! Port of `src/specifications/join.ts`.

use super::federation::FederationVersion;
use crate::graphql_core::{Argument, Atom, Directive, ObjectField, Value};
use crate::utils::version::satisfies_version_range;

/// Join definitions needed only when the supergraph records directive applications.
pub const DIRECTIVE_SDL: &str = r#"
    directive @join__directive(graphs: [join__Graph!], name: String!, args: join__DirectiveArguments)
      repeatable on SCHEMA | OBJECT | INTERFACE | FIELD_DEFINITION
    scalar join__DirectiveArguments
"#;

/// Records an application at one coordinate, grouping equivalent arguments without changing
/// the order in which a subgraph's connectors occur.
pub fn add_directive(target: &mut Vec<Directive>, graph: &Atom, directive: &Directive) {
    // object fields are unordered, but list order and repeated applications matter
    fn normalize(value: &mut Value, sort_fields: bool) {
        match value {
            Value::String(s) => s.block = false,
            Value::List(list) => list.values.iter_mut().for_each(|v| normalize(v, sort_fields)),
            Value::Object(object) => {
                if sort_fields {
                    object.fields.sort_by(|a, b| a.name.value.cmp(&b.name.value));
                }
                for field in &mut object.fields {
                    normalize(&mut field.value, sort_fields);
                }
            }
            _ => {}
        }
    }
    let mut args = Value::object(
        directive
            .arguments
            .iter()
            .map(|a| ObjectField::new(a.name.value.clone(), a.value.clone()))
            .collect(),
    );
    normalize(&mut args, false);
    let sorted = |value: &Value| {
        let mut copy = value.clone();
        normalize(&mut copy, true);
        copy
    };
    let mut sorted_args = None;
    let name = Value::string(directive.name.value.to_string());
    let graph = Value::enum_value(graph.clone());
    for existing in target.iter_mut().rev() {
        let [graphs, n, a] = existing.arguments.as_mut_slice() else {
            continue;
        };
        if n.value != name {
            continue;
        }
        let Value::List(list) = &mut graphs.value else { continue };
        if a.value == args || sorted(&a.value) == *sorted_args.get_or_insert_with(|| sorted(&args)) {
            list.values.push(graph);
            return;
        }
        // an earlier group would move this occurrence before the graph's last one
        if list.values.contains(&graph) {
            break;
        }
    }
    target.push(Directive::new(
        "join__directive",
        vec![
            Argument::new("graphs", Value::list(vec![graph])),
            Argument::new("name", name),
            Argument::new("args", args),
        ],
    ));
}

/// `sdl(version)`: the join spec for a federation version.
pub fn sdl(version: FederationVersion) -> String {
    let join_field = format!(
        r#"
      directive @join__field(
        graph: join__Graph
        requires: join__FieldSet
        provides: join__FieldSet
        type: String
        external: Boolean
        override: String
        usedOverridden: Boolean
        {override_label}
        {context_arguments}
      ) repeatable on FIELD_DEFINITION | INPUT_FIELD_DEFINITION
    "#,
        override_label = if satisfies_version_range(version, ">= v2.7") {
            "overrideLabel: String"
        } else {
            ""
        },
        context_arguments = if satisfies_version_range(version, ">= v2.8") {
            "contextArguments: [join__ContextArgument!]"
        } else {
            ""
        },
    );

    let join_context_argument = if satisfies_version_range(version, ">= v2.8") {
        r#"
        input join__ContextArgument {
          name: String!
          type: String!
          context: String!
          selection: join__FieldValue!
        }
      "#
    } else {
        ""
    };

    let join_field_value = if satisfies_version_range(version, ">= v2.8") {
        r#"
        scalar join__FieldValue
      "#
    } else {
        ""
    };

    format!(
        r#"
    directive @join__enumValue(graph: join__Graph!) repeatable on ENUM_VALUE

    directive @join__graph(name: String!, url: String!) on ENUM_VALUE

    {join_field}
    {join_context_argument}

    directive @join__implements(
      graph: join__Graph!
      interface: String!
    ) repeatable on OBJECT | INTERFACE

    directive @join__type(
      graph: join__Graph!
      key: join__FieldSet
      extension: Boolean! = false
      resolvable: Boolean! = true
      isInterfaceObject: Boolean! = false
    ) repeatable on OBJECT | INTERFACE | UNION | ENUM | INPUT_OBJECT | SCALAR

    directive @join__unionMember(
      graph: join__Graph!
      member: String!
    ) repeatable on UNION

    scalar join__FieldSet
    {join_field_value}
  "#
    )
}
