//! Semantic comparison with the supergraphs in `tests/fixtures/connectors`.

use crate::shared::*;
use hive_federation_composition::__internal::utils::collections::IndexMap;
use hive_federation_composition::graphql_core::{
    strip_ignored_characters, visit_edit, Atom, Definition, Directive, EditAction, EditVisitor, FieldDefinition,
    NodeRef, PathKey, Value, VisitInfo,
};
use hive_federation_composition::transform_supergraph_to_public_schema;
use std::fs::read_to_string;
use std::path::Path;

fn fixture(name: &str) -> (Vec<ServiceDefinition>, Document) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/connectors")
        .join(name);
    let read = |file: &str| read_to_string(dir.join(file)).unwrap();
    let config = read("supergraph.yaml");
    // these rover configs all use the same four lines per service
    let lines: Vec<_> = config.lines().skip(2).map(str::trim).collect();
    let services: Vec<_> = lines
        .chunks(4)
        .map(|entry| {
            let [name, url, "schema:", file] = entry else {
                panic!("unexpected rover config: {entry:?}")
            };
            service_with_url(
                name.strip_suffix(':').unwrap(),
                url.strip_prefix("routing_url: ").unwrap(),
                graphql(&read(file.strip_prefix("file: ").unwrap())),
            )
        })
        .collect();
    (services, graphql(&read("supergraph.graphql")))
}

#[derive(Default)]
struct Normalize {
    graphs: IndexMap<Atom, Atom>,
    uses_join_directive: bool,
}

impl EditVisitor for Normalize {
    fn leave(&mut self, node: NodeRef<'_>, info: &VisitInfo<'_, '_>) -> EditAction {
        match node {
            NodeRef::StringValue(s) if info.path.last() == Some(&PathKey::Key("description")) => {
                let mut s = s.clone();
                s.block = false;
                EditAction::Replace(s.into())
            }
            NodeRef::Directive(d) if d.name.value.starts_with("join__") => {
                self.uses_join_directive |= d.name.value == "join__directive";
                let mut d = d.clone();
                d.arguments.sort_by(|a, b| a.name.value.cmp(&b.name.value));
                for arg in &mut d.arguments {
                    match (arg.name.value.as_str(), &mut arg.value) {
                        ("graph", Value::Enum(g)) => g.value = self.graphs[&g.value].clone(),
                        ("requires" | "provides", Value::String(fields)) if d.name.value == "join__field" => {
                            fields.value = strip_ignored_characters(&fields.value).unwrap();
                        }
                        ("graphs", Value::List(graphs)) => {
                            for graph in &mut graphs.values {
                                let Value::Enum(g) = graph else {
                                    panic!("expected a graph enum")
                                };
                                g.value = self.graphs[&g.value].clone();
                            }
                            graphs.values.sort_by_cached_key(|v| print(v));
                        }
                        _ => {}
                    }
                }
                EditAction::Replace(d.into())
            }
            NodeRef::DirectiveDefinition(d) => {
                let mut d = d.clone();
                d.arguments.sort_by(|a, b| a.name.value.cmp(&b.name.value));
                d.locations.sort_by(|a, b| a.value.cmp(&b.value));
                EditAction::Replace(d.into())
            }
            _ => EditAction::Continue,
        }
    }
}

fn normalized(mut doc: Document, kind: &str) -> Vec<String> {
    let mut visitor = Normalize::default();
    for def in &mut doc.definitions {
        let Definition::EnumTypeDefinition(graphs) = def else {
            continue;
        };
        if graphs.name.value != "join__Graph" {
            continue;
        }
        for graph in &mut graphs.values {
            let join = graph.directives.iter().find(|d| d.name.value == "join__graph").unwrap();
            let name = join.arguments.iter().find(|a| a.name.value == "name").unwrap();
            let Value::String(name) = &name.value else {
                panic!("expected a graph name")
            };
            let id = Atom::from(format!("G_{}", name.value));
            visitor.graphs.insert(graph.name.value.clone(), id.clone());
            graph.name.value = id;
        }
    }
    let mut doc = visit_edit(&doc, &mut visitor).into_document();
    if kind == "supergraph" && !visitor.uses_join_directive {
        doc.definitions.retain(|d| {
            !matches!(
                d.name().map(|n| n.value.as_str()),
                Some("join__directive" | "join__DirectiveArguments")
            )
        });
    }
    // sort_sdl trims string values and reorders connectors. give @join__directive
    // a single stable key on types and fields so occurrence order stays observable.
    let sort_directives = |directives: &mut [Directive]| {
        directives.sort_by_cached_key(|d| (d.name.value != "join__directive").then(|| print(d)));
    };
    let sort_fields = |fields: &mut [FieldDefinition]| {
        fields.sort_by(|a, b| a.name.value.cmp(&b.name.value));
        for field in fields {
            sort_directives(&mut field.directives);
        }
    };
    let mut schema_groups = IndexMap::<(String, String), Vec<String>>::default();
    for def in &mut doc.definitions {
        match def {
            Definition::SchemaDefinition(d) => {
                // a shared application participates in each graph's source order
                for directive in d.directives.iter().filter(|d| d.name.value == "join__directive") {
                    let arg = |name: &str| &directive.arguments.iter().find(|a| a.name.value == name).unwrap().value;
                    let Value::List(graphs) = arg("graphs") else {
                        panic!("expected a graph list")
                    };
                    for graph in &graphs.values {
                        schema_groups
                            .entry((print(graph), print(arg("name"))))
                            .or_default()
                            .push(print(directive));
                    }
                }
                d.directives.sort_by_cached_key(|d| print(d));
            }
            Definition::ObjectTypeDefinition(d) => {
                sort_directives(&mut d.directives);
                d.interfaces.sort_by(|a, b| a.name.value.cmp(&b.name.value));
                sort_fields(&mut d.fields);
            }
            Definition::InterfaceTypeDefinition(d) => {
                sort_directives(&mut d.directives);
                sort_fields(&mut d.fields);
            }
            Definition::EnumTypeDefinition(d) => {
                sort_directives(&mut d.directives);
                d.values.sort_by(|a, b| a.name.value.cmp(&b.name.value));
                for value in &mut d.values {
                    sort_directives(&mut value.directives);
                }
            }
            Definition::InputObjectTypeDefinition(d) => {
                sort_directives(&mut d.directives);
                d.fields.sort_by(|a, b| a.name.value.cmp(&b.name.value));
                for field in &mut d.fields {
                    sort_directives(&mut field.directives);
                }
            }
            Definition::UnionTypeDefinition(d) => {
                sort_directives(&mut d.directives);
                d.types.sort_by(|a, b| a.name.value.cmp(&b.name.value));
            }
            Definition::ScalarTypeDefinition(d) => sort_directives(&mut d.directives),
            _ => {}
        }
    }
    let mut definitions: Vec<_> = doc.definitions.iter().map(print).collect();
    for ((graph, name), applications) in schema_groups {
        if applications.len() > 1 {
            definitions.push(format!("{graph} {name}: {}", applications.join("\n")));
        }
    }
    definitions.sort();
    definitions
}

fn compare(name: &str) {
    let (services, expected) = fixture(name);
    let result = compose_services(&services, None);
    compare_schemas(name, &result, expected);
}

fn compare_schemas(name: &str, result: &CompositionResult, expected: Document) {
    let success = assert_composition_success(result);
    for (kind, actual, expected) in [
        (
            "public",
            graphql(success.public_sdl().unwrap()),
            transform_supergraph_to_public_schema(&expected).unwrap(),
        ),
        ("supergraph", graphql(success.supergraph_sdl()), expected),
    ] {
        let actual = normalized(actual, kind);
        let expected = normalized(expected, kind);
        for (a, e) in actual.iter().zip(&expected) {
            assert_eq!(a, e, "{name} {kind}");
        }
        assert_eq!(actual.len(), expected.len(), "{name} {kind}");
    }
}

#[test]
fn normalization_preserves_connector_values_order_and_public_definitions() {
    let connector = |a, b| {
        normalized(
            graphql(&format!(
                r#"
        type Query {{ value: String
            @join__directive(name: "connect", args: {{selection: {a}}})
            @join__directive(name: "connect", args: {{selection: {b}}})
        }}
    "#
            )),
            "supergraph",
        )
    };
    let original = connector(r#""a""#, r#""b""#);
    assert_ne!(original, connector(r#""b""#, r#""a""#));
    assert_ne!(original, connector(r#"" a ""#, r#""b""#));
    assert_ne!(original, connector(r#""""a""""#, r#""b""#));
    let defs = graphql("scalar join__DirectiveArguments");
    assert!(normalized(defs.clone(), "supergraph").is_empty());
    assert_eq!(normalized(defs, "public").len(), 1);
}

#[test]
fn schema_source_order_is_specific_to_each_graph_and_name() {
    let schema = |directives: [&str; 3]| {
        normalized(
            graphql(&format!(
                r#"
        schema {} {{ query: Query }}
        enum join__Graph {{ A @join__graph(name: "a") B @join__graph(name: "b") }}
    "#,
                directives.join(" ")
            )),
            "supergraph",
        )
    };
    let first = r#"@join__directive(graphs: [A, B], name: "source", args: {name: "first"})"#;
    let second = r#"@join__directive(graphs: [A], name: "source", args: {name: "second"})"#;
    let other = r#"@join__directive(graphs: [B], name: "source", args: {name: "other"})"#;
    let link = r#"@join__directive(graphs: [A], name: "link", args: {url: "x"})"#;
    assert_eq!(schema([first, second, other]), schema([first, other, second]));
    assert_eq!(schema([first, link, second]), schema([link, first, second]));
    assert_ne!(schema([first, second, other]), schema([second, first, other]));
}

#[test]
fn nested_key_requires_v2_11() {
    let (services, _) = fixture("nested-key");
    let result = compose_services(&services, None);
    assert_errors_equal(
        &result,
        &[ErrorMatcher::new().code("INVALID_LINK_DIRECTIVE_USAGE").message(
            "[issues] Connect spec v0.2 requires federation v2.11 or later, but the subgraph links federation v2.10.",
        )],
    );
}

#[test]
fn nested_key() {
    compare("nested-key-v2.11");
}

#[test]
fn batch() {
    compare("batch");
}

#[test]
fn catalog() {
    compare("catalog");
}

#[test]
fn inventory() {
    let (services, expected) = fixture("inventory");
    // rover 2.14.1 copies entity keys as resolvable onto v0.4 root connectors. hive router
    // cannot refetch color for visible or use early's selection on late.
    let result = compose_services(&services, None);
    let paths = [
        "compareStock {\n    late {\n      color",
        "compareStock {\n    early {\n      visible",
        "compareStock {\n    late {\n      visible",
        "stock(filter: { color: RED }) {\n    visible",
    ];
    assert_errors_equal(
        &result,
        &paths.map(|p| ErrorMatcher::new().code("SATISFIABILITY_ERROR").message_containing(p)),
    );
    let result = compose_services(
        &services,
        Some(InternalOptions {
            disable_validation_rules: Some(vec!["SatisfiabilityRule".into()]),
        }),
    );
    compare_schemas("inventory", &result, expected);
}

#[test]
fn library() {
    compare("library");
}

#[test]
fn namespaces() {
    compare("namespaces");
}

#[test]
fn nodes() {
    compare("nodes");
}

#[test]
fn r#override() {
    compare("override");
}

#[test]
fn runtime() {
    compare("runtime");
}
