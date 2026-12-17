//! Federation versions: v2.10 to v2.14 compose like v2.9, later versions are rejected.

use crate::shared::*;

#[test]
fn composes_with_v2_10_to_v2_14() {
    for version in ["v2.10", "v2.11", "v2.12", "v2.13", "v2.14"] {
        let result = compose_services(&[users_subgraph(version, "", r#""@key""#, "")], None);
        let success = assert_composition_success(&result);
        to_contain_graphql(
            success.supergraph_sdl(),
            r#"
            schema
              @link(url: "https://specs.apollo.dev/link/v1.0")
              @link(url: "https://specs.apollo.dev/join/v0.5", for: EXECUTION) {
              query: Query
            }
          "#,
        );
    }
}

#[test]
fn v2_10_is_above_v2_9() {
    // `parseFloat("2.10")` is 2.1: a v2.10 subgraph must still get v2.8+ features.
    let result = compose_services(
        &[service(
            "users",
            graphql(
                r#"
                extend schema
                  @link(url: "https://specs.apollo.dev/federation/v2.10", import: ["@key", "@interfaceObject"])

                type Node @key(fields: "id") @interfaceObject {
                  id: ID!
                  name: String
                }

                type Query {
                  node(id: ID!): Node
                }
              "#,
            ),
        )],
        None,
    );
    assert_errors_not_containing_code(&result, "UNSUPPORTED_FEATURE");
}

#[test]
fn rejects_versions_above_v2_14() {
    assert_errors_contain(
        compose_services(&[users_subgraph("v2.15", "", r#""@key""#, "")], None),
        &[ErrorMatcher::new()
            .message_containing("[users] Invalid version v2.15 for the federation feature in @link directive on schema")
            .code("UNKNOWN_FEDERATION_LINK_VERSION")],
    );
}
