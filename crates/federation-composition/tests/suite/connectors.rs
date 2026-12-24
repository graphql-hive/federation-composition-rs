//! Apollo Connectors (federation v2.10+).

use crate::shared::*;
use hive_federation_composition::graphql_core::strip_ignored_characters;

mod alternatives;
mod diagnostics;
mod open_questions;
mod paths;
mod rover;
mod satisfiability;
mod validation;

fn connector(federation: &str, version: &str, imports: &str, body: &str) -> ServiceDefinition {
    let federation = if federation.is_empty() {
        String::new()
    } else {
        format!(r#"@link(url: "https://specs.apollo.dev/federation/{federation}")"#)
    };
    service(
        "posts",
        graphql(&format!(
            r#"
        extend schema {federation} @link(url: "https://specs.apollo.dev/connect/{version}"{imports})
        {body}
    "#
        )),
    )
}

/// Checks every case before failing, so that one run shows all failures. `None` means that the schema
/// has to compose, otherwise one of its errors has to match.
#[track_caller]
fn assert_results<Case: std::fmt::Display>(
    cases: impl IntoIterator<Item = (Case, CompositionResult, Option<ErrorMatcher>)>,
) {
    let mut failures = Vec::new();
    for (case, result, expected) in cases {
        let errors = result.errors().unwrap_or_default();
        let passed = match &expected {
            Some(expected) => errors.iter().any(|error| expected.matches(error)),
            None => result.is_success(),
        };
        if !passed {
            let expected = expected.map_or("success".into(), |error| format!("{error:?}"));
            let received = if result.is_success() {
                "success".into()
            } else {
                let errors = errors
                    .iter()
                    .map(|error| format!("{}: {}", error.code().unwrap_or("UNKNOWN"), error.message));
                errors.collect::<Vec<_>>().join("\n            ")
            };
            failures.push(format!("{case}\n  expected: {expected}\n  received: {received}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn minimum_federation_version() {
    for (version, minimum, lower) in [
        ("v0.1", "v2.10", "v2.9"),
        ("v0.2", "v2.11", "v2.10"),
        ("v0.3", "v2.12", "v2.11"),
        ("v0.4", "v2.13", "v2.12"),
    ] {
        let compose = |federation| {
            compose_services(
                &[connector(
                    federation,
                    version,
                    "",
                    r#"type Query { a: String @connect(http: {GET: "https://example.com"}, selection: "$") }"#,
                )],
                None,
            )
        };
        assert_composition_success(&compose("v2.14"));
        let result = compose(minimum);
        let sdl = assert_composition_success(&result).supergraph_sdl();
        let global = if version == "v0.4" { "v0.4" } else { "v0.3" };
        assert!(sdl.contains(&format!(
            r#"@link(url: "https://specs.apollo.dev/connect/{global}", for: EXECUTION)"#
        )));
        assert_errors_equal(compose(lower), &[ErrorMatcher::new().code("INVALID_LINK_DIRECTIVE_USAGE").message(format!(
            "[posts] Connect spec {version} requires federation {minimum} or later, but the subgraph links federation {lower}."
        ))]);
        assert_errors_equal(
            compose(""),
            &[ErrorMatcher::new()
                .code("INVALID_LINK_DIRECTIVE_USAGE")
                .message_containing("but the subgraph does not link federation.")],
        );
    }
}

#[test]
fn unsupported_versions() {
    for version in ["v0.0", "v0.10", "v1.0", "v0.3-preview", "v1"] {
        let graph = connector("v2.13", version, "", "type Query { a: Int }");
        assert_errors_equal(
            compose_services(&[graph], None),
            &[ErrorMatcher::new()
                .code("UNSUPPORTED_FEATURE")
                .message_containing(version)],
        );
    }
}

#[test]
fn invalid_connect_urls() {
    for suffix in ["foo", "vNext"] {
        let graph = connector("v2.13", suffix, "", "type Query { a: Int }");
        assert_errors_equal(
            compose_services(&[graph], None),
            &[ErrorMatcher::new().code("INVALID_LINK_IDENTIFIER")],
        );
    }
    for suffix in ["", "/v0.4/", "/v0.4?test", "/v0.4#fragment"] {
        let url = format!("https://specs.apollo.dev/connect{suffix}");
        let graph = service(
            "posts",
            graphql(&format!(
                r#"
            extend schema @link(url: "https://specs.apollo.dev/federation/v2.13") @link(url: "{url}")
            type Query {{ a: Int }}
        "#
            )),
        );
        assert_errors_equal(
            compose_services(&[graph], None),
            &[ErrorMatcher::new()
                .code("INVALID_LINK_IDENTIFIER")
                .message_containing(format!("'{url}'"))],
        );
    }
}

#[test]
fn federation_link_identity_after_dot_segment_removal() {
    for segment in ["..", "%2e%2E"] {
        let graph = service(
            "posts",
            graphql(&format!(
                r#"
            extend schema @link(url: "https://specs.apollo.dev/connect/{segment}/federation/v2.13", import: ["@shareable"])
            type Query {{ a: Int @shareable }}
        "#
            )),
        );
        assert_composition_success(&compose_services(&[graph], None));
    }
}

#[test]
fn execution_version_uses_first_connector_subgraph_by_name() {
    for (versions, expected) in [
        (vec!["v0.3", "v0.4"], "v0.3"),
        (vec!["v0.2", "v0.4", "v0.4"], "v0.3"),
        (vec!["v0.4", "v0.3"], "v0.4"),
    ] {
        let mut graphs = Vec::new();
        for (name, version) in ["a", "b", "c"].into_iter().zip(versions).rev() {
            let mut graph = connector(
                "v2.13",
                version,
                "",
                &format!(
                    r#"type Query {{ {name}: String @connect(http: {{GET: "https://example.com/{name}"}}, selection: "$") }}"#
                ),
            );
            graph.name = name.into();
            graphs.push(graph);
        }
        let result = compose_services(&graphs, None);
        let sdl = assert_composition_success(&result).supergraph_sdl();
        assert_eq!(
            sdl.matches(r#"@link(url: "https://specs.apollo.dev/connect/"#).count(),
            1
        );
        assert!(sdl.contains(&format!(
            r#"@link(url: "https://specs.apollo.dev/connect/{expected}", for: EXECUTION)"#
        )));
    }
}

#[test]
fn qualified_connect_is_not_the_feature_directive() {
    for (imports, local, name) in [
        ("", "connect", "connect__connect"),
        (r#", as: "rest""#, "rest", "rest__connect"),
    ] {
        let graph = connector(
            "v2.13",
            "v0.4",
            imports,
            &format!(r#"type Query {{ a: Int @{local}(selection: "$(1)") @{name}(selection: "$(1)") }}"#),
        );
        assert_errors_equal(
            compose_services(&[graph], None),
            &[ErrorMatcher::new()
                .code("INVALID_GRAPHQL")
                .message_containing(format!(r#"Unknown directive "@{name}""#))],
        );
    }
}

#[test]
fn local_directive_names() {
    for (imports, name) in [
        (r#", as: "rest""#, "rest"),
        (", as: null", "connect"),
        (r#", import: [{name: "@connect", as: "@cost"}]"#, "cost"),
        (r#", import: [{name: "@connect", as: "@oneOf"}]"#, "oneOf"),
        (
            r#", import: [{name: "@connect", as: "@authenticated"}]"#,
            "authenticated",
        ),
        (r#", import: [{name: "@connect", as: "@context"}]"#, "context"),
        (r#", import: ["""@connect"""]"#, "connect"),
        (r#", import: [{name: """@connect""", as: """@get"""}]"#, "get"),
        (
            r#", import: [{name: "@connect", as: "@http"}, {name: "ConnectHTTP", as: "Request"}]"#,
            "http",
        ),
    ] {
        let graph = connector(
            "v2.13",
            "v0.4",
            imports,
            &format!(r#"type Query {{ a: Int @{name}(selection: "$(1)") }}"#),
        );
        let result = compose_services(&[graph], None);
        let success = assert_composition_success(&result);
        assert!(success
            .supergraph_sdl()
            .contains(&format!(r#"name: "{name}", args: {{selection: "$(1)"}}"#)));
        assert!(!success.supergraph_sdl().contains("input Request"));
    }
}

#[test]
fn conflicting_bindings_fail_before_connector_validation() {
    for (alias, code) in [
        ("__x", "INVALID_GRAPHQL"),
        ("skip", "DIRECTIVE_DEFINITION_INVALID"),
        ("deprecated", "DIRECTIVE_DEFINITION_INVALID"),
        ("link", "INVALID_LINK_DIRECTIVE_USAGE"),
        ("key", "INVALID_LINK_DIRECTIVE_USAGE"),
    ] {
        let graph = service(
            "posts",
            graphql(&format!(
                r#"
            extend schema @link(url: "https://specs.apollo.dev/federation/v2.13", import: ["@key"])
                @link(url: "https://specs.apollo.dev/connect/v0.4", import: [{{name: "@connect", as: "@{alias}"}}])
            type Query {{ a: Int @{alias}(selection: "$(1)") }}
        "#
            )),
        );
        assert_errors_equal(compose_services(&[graph], None), &[ErrorMatcher::new().code(code)]);
    }
    for imports in [
        r#"{name: "@connect", as: "@external"}"#,
        r#"{name: "@connect", as: "@source"}, {name: "@source", as: "@connect"}"#,
        r#"{name: "@connect", as: "@a"}, {name: "@source", as: "@a"}"#,
        r#"{name: "ConnectHTTP", as: "A"}, {name: "SourceHTTP", as: "A"}"#,
    ] {
        let graph = connector(
            "v2.13",
            "v0.4",
            &format!(", import: [{imports}]"),
            "type Query { a: Int }",
        );
        assert_errors_equal(
            compose_services(&[graph], None),
            &[ErrorMatcher::new().code("INVALID_LINK_DIRECTIVE_USAGE")],
        );
    }
}

#[test]
fn misplaced_connect_does_not_resolve_its_parent() {
    for (body, code) in [
        (
            r#"type Query { a(x: Int @connect(selection: "$(1)")): Int }"#,
            "CONNECTORS_UNRESOLVED_FIELD",
        ),
        (
            r#"type Query { a: Int @connect(selection: "$(1)") } input I { x: Int @connect }"#,
            "INVALID_GRAPHQL",
        ),
        (
            r#"type Query { a: Int @connect(selection: "$(1)") } enum E { X @connect }"#,
            "INVALID_GRAPHQL",
        ),
    ] {
        let graph = connector("v2.13", "v0.4", "", body);
        assert_errors_contain(compose_services(&[graph], None), &[ErrorMatcher::new().code(code)]);
    }
}

#[test]
fn validates_namespace_even_with_an_imported_connect() {
    for namespace in ["", "_", "rest_", "__rest", "re__st", "1rest", "@rest"] {
        let graph = connector(
            "v2.13",
            "v0.4",
            &format!(r#", as: "{namespace}", import: ["@connect"]"#),
            r#"type Query { a: Int @connect(selection: "$(1)") }"#,
        );
        assert_errors_contain(
            compose_services(&[graph], None),
            &[ErrorMatcher::new().code("INVALID_LINK_DIRECTIVE_USAGE")],
        );
    }
}

#[test]
fn validates_imports_and_directive_definitions() {
    for (imports, body, code) in [
        (
            r#", import: ["@unknown"]"#,
            "type Query { a: Int }",
            "INVALID_LINK_DIRECTIVE_USAGE",
        ),
        (
            r#", import: ["@connect", "@connect"]"#,
            "type Query { a: Int }",
            "INVALID_LINK_DIRECTIVE_USAGE",
        ),
        (
            r#", import: "@connect""#,
            "type Query { a: Int }",
            "INVALID_LINK_DIRECTIVE_USAGE",
        ),
        (
            r#", import: {name: "@connect", as: "@get"}"#,
            "type Query { a: Int }",
            "INVALID_LINK_DIRECTIVE_USAGE",
        ),
        (
            r#", import: [{name: "@connect", as: null}]"#,
            "type Query { a: Int }",
            "INVALID_LINK_DIRECTIVE_USAGE",
        ),
        (
            r#", import: [{name: "@connect", foo: 1}]"#,
            "type Query { a: Int }",
            "INVALID_LINK_DIRECTIVE_USAGE",
        ),
        ("", "type Query { a: Int @connect }", "GRAPHQL_ERROR"),
        (
            "",
            r#"type Query { a: Int @connect(selection: "$(1)", unknown: true) }"#,
            "INVALID_GRAPHQL",
        ),
        (
            "",
            r#"type Query { a: Int @connect(selection: "$(1)") @connect__source(name: "a", http: {baseURL: "x"}) }"#,
            "INVALID_GRAPHQL",
        ),
    ] {
        let graph = connector("v2.13", "v0.4", imports, body);
        assert_errors_contain(compose_services(&[graph], None), &[ErrorMatcher::new().code(code)]);
    }
}

#[test]
fn rover_2_14_1_local_definitions() {
    for body in [
        r#"directive @connect(selection: String!, entity: Boolean!) on FIELD_DEFINITION
           type Query { a: Int @connect(selection: "$(1)", entity: false) }"#,
        r#"directive @connect(selection: ID!, entity: Boolean! = true) on FIELD_DEFINITION
           type Query { a: Int @connect(selection: "$(1)", entity: false) }"#,
        r#"input connect__ConnectHTTP { GET: String }
           type Query { a: Int @connect(http: {GET: "https://x"}, selection: "$(1)") }"#,
        r#"input connect__ConnectorErrors { message: String } type Query { a: Int @connect(selection: "$(1)") }"#,
    ] {
        let result = compose_services(&[connector("v2.13", "v0.4", "", body)], None);
        let sdl = assert_composition_success(&result).supergraph_sdl();
        assert!(!sdl.contains("input connect__"));
        assert!(!sdl.contains("directive @connect"));
    }
}

#[test]
fn local_spec_definitions_must_be_compatible_and_private() {
    for (body, code) in [
        (
            r#"directive @connect(fake: String) on FIELD_DEFINITION type Query { a: Int @connect(fake: "a") }"#,
            "DIRECTIVE_DEFINITION_INVALID",
        ),
        (
            r#"directive @connect(selection: String!, fake: String) on FIELD_DEFINITION type Query { a: Int }"#,
            "DIRECTIVE_DEFINITION_INVALID",
        ),
        (
            "directive @connect(selection: String!, entity: Boolean = true) on FIELD_DEFINITION type Query { a: Int }",
            "DIRECTIVE_DEFINITION_INVALID",
        ),
        (
            "scalar Other directive @connect(selection: Other!) on FIELD_DEFINITION type Query { a: Int }",
            "DIRECTIVE_DEFINITION_INVALID",
        ),
        ("input connect__ConnectHTTP type Query { a: Int }", "INVALID_GRAPHQL"),
        (
            "input connect__ConnectHTTP { GET: Missing } type Query { a: Int }",
            "INVALID_GRAPHQL",
        ),
        (
            "input connect__SourceHTTP { baseURL: String! } type Query { a: Int }",
            "TYPE_DEFINITION_INVALID",
        ),
        (
            "input connect__SourceHTTP { baseURL: Int } type Query { a: Int }",
            "TYPE_DEFINITION_INVALID",
        ),
        (
            "type connect__JSONSelection { foo: Int } type Query { a: Int }",
            "TYPE_DEFINITION_INVALID",
        ),
        (
            r#"scalar connect__JSONSelection type Query { a: connect__JSONSelection @connect(selection: "$(1)") }"#,
            "INVALID_GRAPHQL",
        ),
        (
            r#"input connect__ConnectBatch { maxSize: Int } type Query { a(batch: connect__ConnectBatch): Int @connect(selection: "$(1)") }"#,
            "INVALID_GRAPHQL",
        ),
    ] {
        let graph = connector("v2.13", "v0.4", "", body);
        assert_errors_contain(compose_services(&[graph], None), &[ErrorMatcher::new().code(code)]);
    }
    let graph = connector(
        "v2.13",
        "v0.4",
        r#", import: [{name: "@connect", as: "@get"}, "JSONSelection"]"#,
        r#"
        scalar JSONSelection
        directive @get(selection: JSONSelection!) on FIELD_DEFINITION
        type Query { a: Int @get(selection: "$(1)") }
    "#,
    );
    let result = compose_services(&[graph], None);
    let sdl = assert_composition_success(&result).supergraph_sdl();
    assert!(!sdl.contains("scalar JSONSelection"));
    assert!(!sdl.contains("directive @get"));
}

#[test]
fn groups_equal_applications_without_losing_repetitions() {
    let graph = |name, directives| {
        service(
            name,
            graphql(&format!(
                r#"
        extend schema @link(url: "https://specs.apollo.dev/federation/v2.13", import: ["@shareable"])
          @link(url: "https://specs.apollo.dev/connect/v0.4")
        type Query {{ value: String @shareable {directives} }}
    "#
            )),
        )
    };
    let result = compose_services(
        &[
            graph(
                "a",
                r#"@connect(selection: "$", http: {GET: "https://example.com"}) @connect(http: {GET: "https://example.com"}, selection: "$")"#,
            ),
            graph(
                "b",
                r#"@connect(selection: """$""", http: {GET: "https://example.com"})"#,
            ),
        ],
        None,
    );
    let sdl = strip_ignored_characters(assert_composition_success(&result).supergraph_sdl()).unwrap();
    assert!(sdl.contains(r#"graphs:[A B]name:"link""#));
    assert!(sdl.contains(r#"graphs:[A A B]name:"connect" args:{selection:"$" http:{GET:"https://example.com"}}"#));
}

#[test]
fn groups_reordered_object_fields_but_not_reordered_lists() {
    let body = r#"
        type Query {
          price: Int
            @connect(selection: "$", http: { GET: "https://api", headers: [{name:"a", value:"1"}, {name:"b", value:"2"}] })
            @connect(selection: "$", http: { headers: [{value:"""1""", name:"a"}, {name:"b", value:"2"}], GET: "https://api" })
            @connect(selection: "$", http: { GET: "https://api", headers: [{name:"b", value:"2"}, {name:"a", value:"1"}] })
        }
    "#;
    let result = compose_services(&[connector("v2.13", "v0.4", "", body)], None);
    let sdl = strip_ignored_characters(assert_composition_success(&result).supergraph_sdl()).unwrap();
    assert!(sdl.contains(r#"graphs:[POSTS POSTS]name:"connect" args:{selection:"$" http:{GET:"https://api" headers:[{name:"a" value:"1"}"#));
    assert!(sdl.contains(
        r#"graphs:[POSTS]name:"connect" args:{selection:"$" http:{GET:"https://api" headers:[{name:"b" value:"2"}"#
    ));
}

#[test]
fn rover_2_14_1_groups_non_adjacent_connectors_at_the_first_occurrence() {
    let graph = connector(
        "v2.13",
        "v0.4",
        "",
        r#"
        type Query { a: Int
            @connect(selection: "$(2)")
            @connect(selection: "$(1)")
            @connect(selection: "$(2)")
        }
    "#,
    );
    let result = compose_services(&[graph], None);
    let sdl = strip_ignored_characters(assert_composition_success(&result).supergraph_sdl()).unwrap();
    let expected = strip_ignored_characters(
        r#"
        a: Int @join__directive(graphs: [POSTS, POSTS], name: "connect", args: {selection: "$(2)"})
               @join__directive(graphs: [POSTS], name: "connect", args: {selection: "$(1)"})
    "#,
    )
    .unwrap();
    assert!(sdl.contains(&expected));
    assert_eq!(sdl.matches(r#"name:"connect""#).count(), 2);
}

#[test]
fn cannot_override_a_connector_subgraph() {
    let source = connector(
        "v2.13",
        "v0.4",
        "",
        r#"type Query { a: Int @connect(selection: "$(1)") }"#,
    );
    let target = |ty| {
        service(
            "new",
            graphql(&format!(
                r#"
        extend schema @link(url: "https://specs.apollo.dev/federation/v2.13", import: ["@override"])
        type Query {{ a: {ty} @override(from: "posts") }}
    "#
            )),
        )
    };
    assert_errors_equal(
        compose_services(&[source.clone(), target("Int")], None),
        &[ErrorMatcher::new().code("OVERRIDE_ON_CONNECTOR").message(
            r#"[posts] Field "Query.a" on subgraph "new" is trying to override connector-enabled subgraph "posts", which is not yet supported. See https://go.apollo.dev/connectors/limitations#override-is-partially-unsupported"#,
        )],
    );
    assert_errors_equal(
        compose_services(&[source, target("String")], None),
        &[ErrorMatcher::new().code("FIELD_TYPE_MISMATCH")],
    );
}

/// `tests/fixtures/connectors/{posts,users}.graphql`: an Apollo Connectors subgraph and a regular
/// subgraph it extends.
fn connectors_fixture() -> [ServiceDefinition; 2] {
    [
        service("posts", graphql(include_str!("../fixtures/connectors/posts.graphql"))),
        service("users", graphql(include_str!("../fixtures/connectors/users.graphql"))),
    ]
}

#[test]
fn connector_metadata_is_only_in_the_supergraph() {
    let result = compose_services(&connectors_fixture(), None);
    let success = assert_composition_success(&result);
    let sdl = success.supergraph_sdl();
    assert!(sdl.contains("directive @join__directive("));
    assert!(sdl.contains("scalar join__DirectiveArguments"));
    assert!(sdl.contains("https://specs.apollo.dev/connect/v0.2"));
    assert!(!sdl.contains("connect/v0.1"));
    let sdl = strip_ignored_characters(sdl).unwrap();
    assert!(sdl.contains(r#"graphs:[POSTS]name:"source" args:{"#));
    assert_eq!(sdl.matches(r#"graphs:[POSTS]name:"connect" args:{"#).count(), 2);
    let public = success.public_sdl().unwrap();
    for metadata in ["join__", "@connect", "@source", "@link", "connect__"] {
        assert!(!public.contains(metadata));
    }
}

#[test]
fn connectors_fixture_without_connectors_subgraph_composes() {
    let [_, users] = connectors_fixture();
    let result = compose_services(&[users], None);
    let sdl = assert_composition_success(&result).supergraph_sdl();
    assert!(!sdl.contains("join__directive"));
    assert!(!sdl.contains("join__DirectiveArguments"));
    assert!(!sdl.contains("connect/v"));
}
