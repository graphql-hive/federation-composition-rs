//! Semantic comparison with the supergraphs in `tests/fixtures/connectors`.

use crate::shared::*;
use hive_federation_composition::__internal::utils::collections::IndexMap;
use hive_federation_composition::graphql_core::{
    visit_edit, Atom, Definition, EditAction, EditVisitor, NodeRef, Value, VisitInfo,
};
use hive_federation_composition::transform_supergraph_to_public_schema;
use std::fs::read_to_string;
use std::path::Path;

fn fixture(name: &str) -> (CompositionResult, Document) {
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
    (compose_services(&services, None), graphql(&read("supergraph.graphql")))
}

#[derive(Default)]
struct Normalize {
    graphs: IndexMap<Atom, Atom>,
    uses_join_directive: bool,
}

impl EditVisitor for Normalize {
    fn leave(&mut self, node: NodeRef<'_>, _: &VisitInfo<'_, '_>) -> EditAction {
        match node {
            NodeRef::StringValue(s) if s.block => {
                let mut s = s.clone();
                s.block = false;
                EditAction::Replace(s.into())
            }
            NodeRef::ObjectValue(obj) => {
                let mut obj = obj.clone();
                obj.fields.sort_by(|a, b| a.name.value.cmp(&b.name.value));
                EditAction::Replace(obj.into())
            }
            NodeRef::Directive(d) if d.name.value.starts_with("join__") => {
                self.uses_join_directive |= d.name.value == "join__directive";
                let mut d = d.clone();
                for arg in &mut d.arguments {
                    match (arg.name.value.as_str(), &mut arg.value) {
                        ("graph", Value::Enum(g)) => g.value = self.graphs[&g.value].clone(),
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
                EditAction::Replace(d.into())
            }
            _ => EditAction::Continue,
        }
    }
}

fn normalized(mut doc: Document) -> Vec<String> {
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
    let doc = visit_edit(&doc, &mut visitor).into_document();
    let mut doc = sort_sdl(&doc).unwrap();
    if !visitor.uses_join_directive {
        doc.definitions.retain(|d| {
            !matches!(
                d.name().map(|n| n.value.as_str()),
                Some("join__directive" | "join__DirectiveArguments")
            )
        });
    }
    // sort_sdl treats object arguments as equal, so break ties by their full contents
    for def in &mut doc.definitions {
        let (directives, fields) = match def {
            Definition::SchemaDefinition(d) => (&mut d.directives, &mut [][..]),
            Definition::ObjectTypeDefinition(d) => (&mut d.directives, d.fields.as_mut_slice()),
            Definition::InterfaceTypeDefinition(d) => (&mut d.directives, d.fields.as_mut_slice()),
            _ => continue,
        };
        directives.sort_by_cached_key(|d| print(d));
        for field in fields {
            field.directives.sort_by_cached_key(|d| print(d));
        }
    }
    doc.definitions.iter().map(print).collect()
}

fn compare(name: &str) {
    let (result, expected) = fixture(name);
    let success = assert_composition_success(&result);
    for (kind, actual, expected) in [
        (
            "public",
            graphql(success.public_sdl().unwrap()),
            transform_supergraph_to_public_schema(&expected).unwrap(),
        ),
        ("supergraph", graphql(success.supergraph_sdl()), expected),
    ] {
        let actual = normalized(actual);
        let expected = normalized(expected);
        for (a, e) in actual.iter().zip(&expected) {
            assert_eq!(a, e, "{name} {kind}");
        }
        assert_eq!(actual.len(), expected.len(), "{name} {kind}");
    }
}

#[test]
fn nested_key_requires_v2_11() {
    let (result, _) = fixture("nested-key");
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
    compare("inventory");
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
