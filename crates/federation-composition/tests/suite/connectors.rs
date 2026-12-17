//! Apollo Connectors (federation v2.10+) cannot be composed yet and fail the composition.

use crate::shared::*;

#[test]
fn connectors_are_not_supported() {
    for version in ["v2.10", "v2.11", "v2.12", "v2.13", "v2.14"] {
        assert_errors_contain(
            compose_services(
                &[users_subgraph(
                    version,
                    r#"@link(url: "https://specs.apollo.dev/connect/v0.1", import: ["@connect", "@source"])"#,
                    r#""@key""#,
                    "",
                )],
                None,
            ),
            &[ErrorMatcher::new()
                .message_containing(
                    "[users] Apollo Connectors (https://specs.apollo.dev/connect/v0.1) are not yet supported.",
                )
                .code("UNSUPPORTED_FEATURE")],
        );
    }
}

#[test]
fn connect_link_below_v2_10_is_not_rejected() {
    let result = compose_services(
        &[users_subgraph(
            "v2.9",
            r#"@link(url: "https://specs.apollo.dev/connect/v0.1", import: ["@connect"])"#,
            r#""@key""#,
            "",
        )],
        None,
    );
    assert_errors_not_containing_code(&result, "UNSUPPORTED_FEATURE");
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
fn connectors_subgraph_fixture_is_rejected() {
    let result = compose_services(&connectors_fixture(), None);
    let failure = assert_composition_failure(&result);
    assert_eq!(
        failure
            .errors()
            .iter()
            .map(|e| (e.message.as_str(), e.code()))
            .collect::<Vec<_>>(),
        [(
            "[posts] Apollo Connectors (https://specs.apollo.dev/connect/v0.1) are not yet supported.",
            Some("UNSUPPORTED_FEATURE")
        )],
    );
}

#[test]
fn connectors_fixture_without_connectors_subgraph_composes() {
    let [_, users] = connectors_fixture();
    assert_composition_success(&compose_services(&[users], None));
}
