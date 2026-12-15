//! Apollo Connectors (federation v2.10+).

use crate::shared::*;
use hive_federation_composition::graphql_core::strip_ignored_characters;

mod rover;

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
                .message_containing("federation v1.0")],
        );
    }
}

#[test]
fn unsupported_versions() {
    for version in ["v0.0", "v0.5", "v0.10", "v1.0", "v0.3-preview", "vNext", "v1"] {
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
fn local_directive_names() {
    for (imports, name) in [
        ("", "connect__connect"),
        (r#", as: "rest""#, "rest__connect"),
        (r#", as: "rest""#, "rest"),
        (r#", import: {name: "@connect", as: "@get"}"#, "get"),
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
        ("", "type Query { a: Int @connect }", "INVALID_GRAPHQL"),
        (
            "",
            r#"type Query { a: Int @connect(selection: "$(1)", unknown: true) }"#,
            "INVALID_GRAPHQL",
        ),
        (
            "",
            r#"type Query { a: Int @connect__source(name: "a", http: {baseURL: "x"}) }"#,
            "INVALID_GRAPHQL",
        ),
    ] {
        let graph = connector("v2.13", "v0.4", imports, body);
        assert_errors_contain(compose_services(&[graph], None), &[ErrorMatcher::new().code(code)]);
    }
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
    assert!(sdl.contains(r#"graphs:[A A B]name:"connect""#));
}

#[test]
fn cannot_override_a_connector_subgraph() {
    let source = connector(
        "v2.13",
        "v0.4",
        "",
        r#"type Query { a: Int @connect(selection: "$(1)") }"#,
    );
    let target = service(
        "new",
        graphql(
            r#"
        extend schema @link(url: "https://specs.apollo.dev/federation/v2.13", import: ["@override"])
        type Query { a: Int @override(from: "posts") }
    "#,
        ),
    );
    assert_errors_equal(
        compose_services(&[source, target], None),
        &[ErrorMatcher::new()
            .code("OVERRIDE_ON_CONNECTOR")
            .message_containing("Query.a")],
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
