//! Port of `src/specifications/join.ts`.

use super::federation::FederationVersion;
use crate::graphql_core::{Argument, Atom, Directive, ObjectField, Value};
use crate::utils::version::satisfies_version_range;

pub const DIRECTIVE_SDL: &str = r#"
    directive @join__directive(graphs: [join__Graph!], name: String!, args: join__DirectiveArguments)
      repeatable on SCHEMA | OBJECT | INTERFACE | FIELD_DEFINITION
    scalar join__DirectiveArguments
"#;

pub fn add_directive(target: &mut Vec<Directive>, graph: &Atom, directive: &Directive) {
    // object fields are unordered, but list order and repeated applications matter
    fn normalize(value: &mut Value) {
        match value {
            Value::String(s) => s.block = false,
            Value::List(list) => list.values.iter_mut().for_each(normalize),
            Value::Object(object) => {
                object.fields.sort_by(|a, b| a.name.value.cmp(&b.name.value));
                for field in &mut object.fields {
                    normalize(&mut field.value);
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
    normalize(&mut args);
    let name = Value::string(directive.name.value.to_string());
    let graph = Value::enum_value(graph.clone());
    for existing in target.iter_mut().filter(|d| d.name.value == "join__directive") {
        if let [graphs, n, a] = existing.arguments.as_mut_slice() {
            if n.value == name && a.value == args {
                if let Value::List(list) = &mut graphs.value {
                    list.values.push(graph);
                    return;
                }
            }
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
