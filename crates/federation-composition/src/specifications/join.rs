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

/// Groups equivalent applications at a coordinate in order of first occurrence.
/// Each occurrence contributes one graph entry, including repetitions within a subgraph.
pub fn add_directive(target: &mut Vec<Directive>, graph: &Atom, directive: &Directive) {
    // object fields are unordered, but list order and repeated applications matter
    fn same_fields<'a>(
        fields: &[ObjectField],
        mut other: impl ExactSizeIterator<Item = (&'a Atom, &'a Value)>,
    ) -> bool {
        fields.len() == other.len()
            && other.all(|(name, value)| {
                fields
                    .iter()
                    .find(|field| &field.name.value == name)
                    .is_some_and(|field| same_value(&field.value, value))
            })
    }
    fn same_value(a: &Value, b: &Value) -> bool {
        match (a, b) {
            (Value::String(a), Value::String(b)) => a.value == b.value,
            (Value::Object(a), Value::Object(b)) => {
                same_fields(&a.fields, b.fields.iter().map(|f| (&f.name.value, &f.value)))
            }
            (Value::List(a), Value::List(b)) => {
                a.values.len() == b.values.len() && a.values.iter().zip(&b.values).all(|(a, b)| same_value(a, b))
            }
            _ => a == b,
        }
    }
    fn normalize(value: &mut Value) {
        match value {
            Value::String(s) => s.block = false,
            Value::List(list) => list.values.iter_mut().for_each(normalize),
            Value::Object(object) => {
                for field in &mut object.fields {
                    normalize(&mut field.value);
                }
            }
            _ => {}
        }
    }
    let name = Value::string(directive.name.value.to_string());
    let graph = Value::enum_value(graph.clone());
    // a matching group can be separated from this occurrence by other applications
    for existing in target.iter_mut().filter(|d| d.name.value == "join__directive") {
        let [graphs, n, a] = existing.arguments.as_mut_slice() else {
            continue;
        };
        if n.value != name {
            continue;
        }
        let Value::List(list) = &mut graphs.value else { continue };
        let Value::Object(args) = &a.value else { continue };
        if same_fields(
            &args.fields,
            directive.arguments.iter().map(|a| (&a.name.value, &a.value)),
        ) {
            list.values.push(graph);
            return;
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
