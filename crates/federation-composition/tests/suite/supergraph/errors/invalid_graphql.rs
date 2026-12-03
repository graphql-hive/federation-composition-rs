//! Port of `__tests__/supergraph/errors/INVALID-GRAPHQL.spec.ts`.

use crate::shared::*;

test_versions! {
    fn interface_field_object_field_subtype(api, version) {
        let result = api.compose_services(&[
            service("a", graphql!(r#"
          extend schema
            @link(
              url: "https://specs.apollo.dev/federation/v2.6"
              import: ["@shareable"]
            )

          type Query {
            a: Admin
          }

          type Admin implements Node {
            id: ID! @shareable
          }

          type User implements Node {
            id: ID!
          }

          interface Node {
            id: ID!
          }
        "#)),
            service("b", graphql!(r#"
          extend schema
            @link(
              url: "https://specs.apollo.dev/federation/v2.6"
              import: ["@key"]
            )

          type Query {
            b: Admin
          }

          type Admin @key(fields: "id") {
            id: ID
            name: String!
          }
        "#)),
        ]);

        assert_composition_failure(&result);

        assert_errors_contain(
            result.errors(),
            &[ErrorMatcher::new()
                .message("Interface field Node.id expects type ID! but Admin.id of type ID is not a proper subtype.")
                .code("INVALID_GRAPHQL")],
        );

        assert_composition_success(&api.compose_services(&[
            service("a", graphql!(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.6"
                import: ["@shareable"]
              )

            type Query {
              a: Admin
            }

            type Admin implements Node {
              id: ID! @shareable
              parent: Node
            }

            type User implements Node {
              id: ID!
              parent: User
            }

            interface Node {
              id: ID!
              parent: Node
            }
          "#)),
        ]));
    }

    // Apollo composes this, but the result is rejected by graphql-js 17.
    fn deprecated_field_interface_field_not_deprecated(api, version) {
        let compose = |node_id_directives: &str| {
            api.compose_services(&[
                service("a", graphql!(r#"
              extend schema
                @link(
                  url: "https://specs.apollo.dev/federation/${version}"
                  import: ["@key"]
                )

              type Query {
                node: Node
              }

              interface Node {
                id: ID! ${nodeIdDirectives}
              }

              interface Entity implements Node {
                id: ID! @deprecated(reason: "a")
              }

              type Foo implements Entity & Node @key(fields: "id") {
                id: ID!
              }
            "#, version, nodeIdDirectives = node_id_directives)),
                service("b", graphql!(r#"
              extend schema
                @link(
                  url: "https://specs.apollo.dev/federation/${version}"
                  import: ["@key"]
                )

              type Foo @key(fields: "id") {
                id: ID! @deprecated(reason: "b")
                name: String
              }
            "#, version)),
            ])
        };

        let result = compose("");

        assert_composition_failure(&result);

        assert_errors_equal(
            result.errors(),
            &[
                ErrorMatcher::new()
                    .message("Interface field Node.id is not deprecated, so implementation field Foo.id must not be deprecated.")
                    .code("INVALID_GRAPHQL"),
                ErrorMatcher::new()
                    .message("Interface field Node.id is not deprecated, so implementation field Entity.id must not be deprecated.")
                    .code("INVALID_GRAPHQL"),
            ],
        );

        assert_composition_success(&compose(r#"@deprecated(reason: "c")"#));
    }
}
