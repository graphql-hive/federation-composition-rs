//! Port of `__tests__/interface-object-composition.spec.ts`.

use crate::shared::*;

// TS: the spec file's top-level `describe` block has the file's name.
#[allow(clippy::module_inception)]
mod interface_object_composition {
    use super::*;

    /// The body of `test.each([...])("preserves @external on an @interfaceObject field ($description)", ({ priceField, requires }) => { ... })`.
    fn preserves_external_on_an_interface_object_field(api: Api, price_field: &str, requires: &str) {
        // TS: `JSON.stringify(requires)`.
        let requires_json = serde_json::to_string(requires).unwrap();
        let result = api.compose_services(&[
            service(
                "shop",
                parse(&format!(
                    r#"
              extend schema
                @link(
                  url: "https://specs.apollo.dev/federation/v2.3"
                  import: ["@key", "@shareable"]
                )

              type Query {{
                things: [Node!]!
              }}

              interface Node @key(fields: "id") {{
                id: ID!
                {price_field}
              }}

              type Cat implements Node @key(fields: "id") {{
                id: ID!
                {price_field} @shareable
                meow: String!
              }}

              type Dog implements Node @key(fields: "id") {{
                id: ID!
                {price_field} @shareable
                bark: String!
              }}
            "#
                ))
                .unwrap(),
            ),
            service(
                "pricing",
                parse(&format!(
                    r#"
              extend schema
                @link(
                  url: "https://specs.apollo.dev/federation/v2.3"
                  import: ["@key", "@external", "@requires", "@interfaceObject"]
                )

              type Node @key(fields: "id") @interfaceObject {{
                id: ID!
                {price_field} @external
                eur: Int! @requires(fields: {requires_json})
              }}
            "#
                ))
                .unwrap(),
            ),
        ]);

        hive_federation_composition::__internal::compose::assert_composition_success(&result, None).unwrap();

        to_contain_graphql(
            result.supergraph_sdl(),
            format!(
                r#"
          interface Node
            @join__type(graph: PRICING, key: "id", isInterfaceObject: true)
            @join__type(graph: SHOP, key: "id") {{
            id: ID!
            {price_field}
              @join__field(graph: PRICING, external: true)
              @join__field(graph: SHOP)
            eur: Int!
              @join__field(graph: PRICING, requires: {requires_json})
          }}
        "#
            ),
        );
    }

    test_implementations! {
        fn if_link_directive_is_not_present_on_all_subgraphs_composition_should_fail(api) {
            let result = api.compose_services(&[
                service("a", parse(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key", "@interfaceObject"]
              )

            type Query {
              hello: String
            }

            interface MyInterface @key(fields: "id") {
              id: ID!
              field: String
            }
          "#).unwrap()),
                service("b", parse(r#"
            type Query {
              otherField: String
            }

            type MyInterface @key(fields: "id") @interfaceObject {
              id: ID!
              newField: String
            }
          "#).unwrap()),
            ]);

            hive_federation_composition::__internal::compose::assert_composition_failure(&result, None).unwrap();

            assert_errors_contain(result.errors(), &[ErrorMatcher::new()
                .message(r#"[b] Unknown directive "@interfaceObject". If you meant the "@interfaceObject" federation 2 directive, note that this schema is a federation 1 schema. To be a federation 2 schema, it needs to @link to the federation specification v2."#)
                .code("INVALID_GRAPHQL")]);
        }

        fn link_directive_should_have_url_pointing_to_federation_2_3_to_enable_interface_object_on_all_subgraphs(api) {
            let result = api.compose_services(&[
                service("a", parse(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.1"
                import: ["@key", "@interfaceObject"]
              )

            type Query {
              hello: MyInterface
            }

            interface MyInterface @key(fields: "id") {
              id: ID!
              field: String
            }

            type MyType implements MyInterface @key(fields: "id") {
              id: ID!
              field: String
            }
          "#).unwrap()),
                service("b", parse(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key", "@interfaceObject"]
              )
            type Query {
              otherField: MyInterface
            }

            type MyInterface @key(fields: "id") @interfaceObject {
              id: ID!
              newField: String
            }
          "#).unwrap()),
            ]);

            hive_federation_composition::__internal::compose::assert_composition_failure(&result, None).unwrap();

            to_match_inline_snapshot(result.errors(), r#"
        [
          [GraphQLError: [a] Cannot import unknown element "@interfaceObject".],
        ]
      "#);
        }

        fn external_requires_interface_object(api) {
            let result = api.compose_services(&[
                service("a", parse(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key", "@interfaceObject", "@shareable"]
              )

            type Query {
              hello: MyInterface
            }

            interface MyInterface @key(fields: "id") {
              id: ID!
              field: String
            }

            type MyType implements MyInterface @key(fields: "id") {
              id: ID!
              field: String @shareable
            }
          "#).unwrap()),
                service("b", parse(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key", "@interfaceObject"]
              )

            type MyInterface @key(fields: "id") @interfaceObject {
              id: ID!
              newField: String
            }
          "#).unwrap()),
                service("c", parse(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: [
                  "@key"
                  "@interfaceObject"
                  "@shareable"
                  "@requires"
                  "@external"
                ]
              )

            type MyInterface
              @key(fields: "id", resolvable: false)
              @interfaceObject {
              id: ID!
              newField: String @external
              field: String @shareable @requires(fields: "newField")
            }
          "#).unwrap()),
            ]);

            hive_federation_composition::__internal::compose::assert_composition_success(&result, None).unwrap();

            to_contain_graphql(result.supergraph_sdl(), r#"
        interface MyInterface
          @join__type(graph: A, key: "id")
          @join__type(graph: B, key: "id", isInterfaceObject: true)
          @join__type(
            graph: C
            key: "id"
            isInterfaceObject: true
            resolvable: false
          ) {
          id: ID!
          field: String
            @join__field(graph: A)
            @join__field(graph: C, requires: "newField")
          newField: String
            @join__field(external: true, graph: C)
            @join__field(graph: B)
        }
      "#);
        }

        fn preserves_external_on_an_interface_object_field_a_field_with_arguments(api) {
            preserves_external_on_an_interface_object_field(api, "price(currency: String!): Int!", r#"price(currency: "EUR")"#);
        }

        fn preserves_external_on_an_interface_object_field_a_field_without_arguments(api) {
            preserves_external_on_an_interface_object_field(api, "price: Int!", "price");
        }

        fn preserves_requires_on_a_shared_interface_object_field(api) {
            let result = api.compose_services(&[
                service("shop", parse(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key", "@shareable"]
              )

            type Query {
              things: [Node!]!
            }

            interface Node @key(fields: "id") {
              id: ID!
              factor: Int!
              price: Int!
            }

            type Cat implements Node @key(fields: "id") {
              id: ID!
              factor: Int!
              price: Int! @shareable
              meow: String!
            }
          "#).unwrap()),
                service("pricing", parse(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: [
                  "@key"
                  "@external"
                  "@requires"
                  "@interfaceObject"
                  "@shareable"
                ]
              )

            type Node @key(fields: "id") @interfaceObject {
              id: ID!
              factor: Int! @external
              price: Int! @shareable @requires(fields: "factor")
            }
          "#).unwrap()),
            ]);

            hive_federation_composition::__internal::compose::assert_composition_success(&result, None).unwrap();

            to_contain_graphql(result.supergraph_sdl(), r#"
        interface Node
          @join__type(graph: PRICING, key: "id", isInterfaceObject: true)
          @join__type(graph: SHOP, key: "id") {
          id: ID!
          factor: Int!
            @join__field(graph: PRICING, external: true)
            @join__field(graph: SHOP)
          price: Int!
            @join__field(graph: PRICING, requires: "factor")
            @join__field(graph: SHOP)
        }
      "#);
        }

        fn preserves_provides_on_an_interface_object_field(api) {
            let result = api.compose_services(&[
                service("shop", parse(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key"]
              )

            type Query {
              things: [Node!]!
            }

            interface Node @key(fields: "id") {
              id: ID!
            }

            type Cat implements Node @key(fields: "id") {
              id: ID!
            }
          "#).unwrap()),
                service("pricing", parse(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: [
                  "@key"
                  "@interfaceObject"
                  "@provides"
                  "@external"
                ]
              )

            type Node @key(fields: "id") @interfaceObject {
              id: ID!
              review: Review! @provides(fields: "score")
            }

            type Review {
              score: Int! @external
            }
          "#).unwrap()),
                service("reviews", parse(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@shareable"]
              )

            type Query {
              review: Review
            }

            type Review {
              score: Int! @shareable
            }
          "#).unwrap()),
            ]);

            hive_federation_composition::__internal::compose::assert_composition_success(&result, None).unwrap();

            to_contain_graphql(result.supergraph_sdl(), r#"
        interface Node
          @join__type(graph: PRICING, key: "id", isInterfaceObject: true)
          @join__type(graph: SHOP, key: "id") {
          id: ID!
          review: Review! @join__field(graph: PRICING, provides: "score")
        }
      "#);
        }

        fn preserves_external_on_a_concrete_entity_field(api) {
            // TS: `JSON.stringify('price(currency: "EUR")')`.
            let price_requirement = r#""price(currency: \"EUR\")""#;
            let result = api.compose_services(&[
                service("shop", parse(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key"]
              )

            type Query {
              cat: Cat
            }

            type Cat @key(fields: "id") {
              id: ID!
              price(currency: String!): Int!
            }
          "#).unwrap()),
                service("pricing", parse(&format!(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key", "@external", "@requires"]
              )

            type Cat @key(fields: "id") {{
              id: ID!
              price(currency: String!): Int! @external
              eur: Int! @requires(fields: {price_requirement})
            }}
          "#)).unwrap()),
            ]);

            hive_federation_composition::__internal::compose::assert_composition_success(&result, None).unwrap();

            to_contain_graphql(result.supergraph_sdl(), format!(r#"
        type Cat
          @join__type(graph: PRICING, key: "id")
          @join__type(graph: SHOP, key: "id") {{
          id: ID!
          price(currency: String!): Int!
            @join__field(graph: PRICING, external: true)
            @join__field(graph: SHOP)
          eur: Int!
            @join__field(graph: PRICING, requires: {price_requirement})
        }}
      "#));
        }

        fn link_directive_does_not_have_to_import_interface_object_in_all_subgraphs(api) {
            let result = api.compose_services(&[
                service("a", parse(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key"]
              )

            type Query {
              hello: MyInterface
            }

            interface MyInterface @key(fields: "id") {
              id: ID!
              field: String
            }

            type MyType implements MyInterface @key(fields: "id") {
              id: ID!
              field: String
            }
          "#).unwrap()),
                service("b", parse(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key", "@interfaceObject"]
              )
            type Query {
              otherField: MyInterface
            }

            type MyInterface @key(fields: "id") @interfaceObject {
              id: ID!
              newField: String
            }
          "#).unwrap()),
            ]);

            hive_federation_composition::__internal::compose::assert_composition_success(&result, None).unwrap();
        }

        fn target_interface_must_have_key_directive_on_subgraph_where_it_s_defined(api) {
            let result = api.compose_services(&[
                service("a", parse(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key", "@interfaceObject"]
              )

            type Query {
              hello: MyInterface
            }

            interface MyInterface @key(fields: "id") {
              id: ID!
              field: String
            }

            type MyType implements MyInterface @key(fields: "id") {
              id: ID!
              field: String
            }
          "#).unwrap()),
                service("b", parse(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key", "@interfaceObject"]
              )
            type Query {
              otherField: MyInterface
            }

            type MyInterface @key(fields: "id") @interfaceObject {
              id: ID!
              newField: String
            }
          "#).unwrap()),
            ]);

            hive_federation_composition::__internal::compose::assert_composition_success(&result, None).unwrap();
        }

        // Subgraph A must define every entity type in your entire supergraph that implements MyInterface.
        // Certain other subgraphs can also define these entities, but Subgraph A must define all of them.
        // You can think of a subgraph that defines an entity interface as also owning every entity that implements that interface.
        // this case is really unclear.
        // documentation: https://www.apollographql.com/docs/federation/federated-types/interfaces/#usage-rules
        fn subgraph_where_interface_is_defined_must_have_all_entity_types_which_implement_that_interface_defined(api) {
            let result = api.compose_services(&[
                service("a", parse(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key", "@interfaceObject"]
              )

            type Query {
              hello: MyInterface
            }

            interface MyInterface @key(fields: "id") {
              id: ID!
              field: String
            }
          "#).unwrap()),
                service("b", parse(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key", "@interfaceObject"]
              )
            type Query {
              otherField: MyInterface
            }

            type MyInterface @key(fields: "id") @interfaceObject {
              id: ID!
              newField: String
            }

            type MyType implements MyInterface @key(fields: "id") {
              id: ID!
              field: String
            }
          "#).unwrap()),
            ]);

            hive_federation_composition::__internal::compose::assert_composition_failure(&result, None).unwrap();

            assert_errors_contain(result.errors(), &[ErrorMatcher::new()
                .message(r#"[b] Cannot implement non-interface type MyInterface (of type ObjectType)"#)
                .code("INVALID_GRAPHQL")]);
        }
    }

    mod interface_object_definition {
        use super::*;

        mod at_least_one_other_subgraph_must_define_an_interface_type_with_key_directive_which_has_the_same_name_as_the_object_type_with_interface_object {
            use super::*;

            test_implementations! {
                fn interface_type_is_not_present_on_any_subgraph_should_fail(api) {
                    let result = api.compose_services(&[
                        service("a", parse(r#"
                extend schema
                  @link(
                    url: "https://specs.apollo.dev/federation/v2.3"
                    import: ["@key", "@interfaceObject"]
                  )

                type Query {
                  hello: String
                }
              "#).unwrap()),
                        service("b", parse(r#"
                extend schema
                  @link(
                    url: "https://specs.apollo.dev/federation/v2.3"
                    import: ["@key", "@interfaceObject"]
                  )
                type Query {
                  otherField: MyInterface
                }

                type MyInterface @key(fields: "id") @interfaceObject {
                  id: ID!
                  newField: String
                }
              "#).unwrap()),
                    ]);

                    hive_federation_composition::__internal::compose::assert_composition_failure(&result, None).unwrap();

                    assert_errors_contain(result.errors(), &[ErrorMatcher::new()
                        .message(r#"Type "MyInterface" is declared with @interfaceObject in all the subgraphs in which it is defined (it is defined in subgraph "b" but should be defined as an interface in at least one subgraph)"#)
                        .code("INTERFACE_OBJECT_USAGE_ERROR")]);
                }

                fn interface_type_is_not_present_on_any_subgraph_interface_object_in_several_subgraphs_should_fail(api) {
                    let result = api.compose_services(&[
                        service("c", parse(r#"
                extend schema
                  @link(
                    url: "https://specs.apollo.dev/federation/v2.3"
                    import: ["@key", "@interfaceObject"]
                  )

                type Query {
                  fromC: MyInterface
                }

                type MyInterface @key(fields: "id") @interfaceObject {
                  id: ID!
                }
              "#).unwrap()),
                        service("a", parse(r#"
                extend schema
                  @link(
                    url: "https://specs.apollo.dev/federation/v2.3"
                    import: ["@key", "@interfaceObject"]
                  )

                type Query {
                  fromA: MyInterface
                }

                type MyInterface @key(fields: "id") @interfaceObject {
                  id: ID!
                }
              "#).unwrap()),
                        service("b", parse(r#"
                extend schema
                  @link(
                    url: "https://specs.apollo.dev/federation/v2.3"
                    import: ["@key", "@interfaceObject"]
                  )

                type MyInterface @key(fields: "id") @interfaceObject {
                  id: ID!
                }
              "#).unwrap()),
                    ]);

                    hive_federation_composition::__internal::compose::assert_composition_failure(&result, None).unwrap();

                    assert_errors_contain(result.errors(), &[ErrorMatcher::new()
                        .message(r#"Type "MyInterface" is declared with @interfaceObject in all the subgraphs in which it is defined (it is defined in subgraphs "a", "b" and "c" but should be defined as an interface in at least one subgraph)"#)
                        .code("INTERFACE_OBJECT_USAGE_ERROR")]);
                }

                fn interface_type_is_present_on_other_subgraph_but_doesn_t_have_key_directive_should_fail(api) {
                    let result = api.compose_services(&[
                        service("a", parse(r#"
                extend schema
                  @link(
                    url: "https://specs.apollo.dev/federation/v2.3"
                    import: ["@key", "@interfaceObject"]
                  )

                type Query {
                  hello: MyInterface
                }

                interface MyInterface {
                  id: ID!
                  field: String
                }

                type SomeType implements MyInterface @key(fields: "id") {
                  id: ID!
                  field: String
                }
              "#).unwrap()),
                        service("b", parse(r#"
                extend schema
                  @link(
                    url: "https://specs.apollo.dev/federation/v2.3"
                    import: ["@key", "@interfaceObject"]
                  )
                type Query {
                  otherField: MyInterface
                }

                type MyInterface @interfaceObject {
                  id: ID!
                  newField: String
                }
              "#).unwrap()),
                    ]);

                    hive_federation_composition::__internal::compose::assert_composition_failure(&result, None).unwrap();

                    assert_errors_contain(result.errors(), &[ErrorMatcher::new()
                        .message(r#"[b] The @interfaceObject directive can only be applied to entity types but type "MyInterface" has no @key in this subgraph."#)
                        .code("INTERFACE_OBJECT_USAGE_ERROR")]);
                }

                fn interface_type_is_present_on_other_subgraph_with_key_directive_should_succeed_and_add_fields_from_interface_object(api) {
                    let result = api.compose_services(&[
                        service("a", parse(r#"
                extend schema
                  @link(
                    url: "https://specs.apollo.dev/federation/v2.3"
                    import: ["@key", "@interfaceObject"]
                  )

                type Query {
                  hello: MyInterface
                }

                interface MyInterface @key(fields: "id") {
                  id: ID!
                  field: String
                }

                type IimplementMyInterface implements MyInterface
                  @key(fields: "id") {
                  id: ID!
                  field: String
                }
              "#).unwrap()),
                        service("b", parse(r#"
                extend schema
                  @link(
                    url: "https://specs.apollo.dev/federation/v2.3"
                    import: ["@key", "@interfaceObject"]
                  )
                type Query {
                  otherField: MyInterface
                }

                type MyInterface @key(fields: "id") @interfaceObject {
                  id: ID!
                  hello: Int
                }
              "#).unwrap()),
                    ]);

                    hive_federation_composition::__internal::compose::assert_composition_success(&result, None).unwrap();

                    to_contain_graphql(result.supergraph_sdl(), r#"
            type IimplementMyInterface implements MyInterface
              @join__type(graph: A, key: "id")
              @join__implements(graph: A, interface: "MyInterface") {
              id: ID!
              field: String
              hello: Int @join__field
            }
          "#);

                    to_contain_graphql(result.supergraph_sdl(), r#"
            interface MyInterface
              @join__type(graph: A, key: "id")
              @join__type(graph: B, isInterfaceObject: true, key: "id") {
              id: ID!
              field: String @join__field(graph: A)
              hello: Int @join__field(graph: B)
            }
          "#);
                }

                fn interface_type_is_present_on_other_subgraph_with_key_directive_should_succeed_and_add_fields_from_a_child_of_an_interface_object(api) {
                    let result = api.compose_services(&[
                        service("a", parse(r#"
                extend schema
                  @link(
                    url: "https://specs.apollo.dev/federation/v2.6"
                    import: ["@key", "@interfaceObject"]
                  )

                interface Media @key(fields: "id") {
                  id: ID!
                  title: String!
                }

                type Book implements Media @key(fields: "id") {
                  id: ID!
                  title: String!
                }
              "#).unwrap()),
                        service("b", parse(r#"
                extend schema
                  @link(
                    url: "https://specs.apollo.dev/federation/v2.6"
                    import: ["@key", "@interfaceObject"]
                  )

                type Media @key(fields: "id") @interfaceObject {
                  id: ID!
                  reviews: [Review!]!
                }

                type Review {
                  score: Int!
                }

                type Query {
                  topRatedMedia: [Media!]!
                }
              "#).unwrap()),
                    ]);

                    hive_federation_composition::__internal::compose::assert_composition_success(&result, None).unwrap();
                }
            }
        }

        mod fields_contribution {
            use super::*;

            test_implementations! {
                fn several_subgraphs_contribute_fields_to_the_same_interface_through_interface_object_should_succeed(api) {
                    let result = api.compose_services(&[
                        service("a", parse(r#"
                extend schema
                  @link(
                    url: "https://specs.apollo.dev/federation/v2.3"
                    import: ["@key", "@interfaceObject"]
                  )

                type Query {
                  hello: MyInterface
                }

                interface MyInterface @key(fields: "id") {
                  id: ID!
                  field: String
                }

                type IimplementMyInterface implements MyInterface
                  @key(fields: "id") {
                  id: ID!
                  field: String
                }
              "#).unwrap()),
                        service("b", parse(r#"
                extend schema
                  @link(
                    url: "https://specs.apollo.dev/federation/v2.3"
                    import: ["@key", "@interfaceObject"]
                  )
                type Query {
                  otherField: MyInterface
                }

                type MyInterface @key(fields: "id") @interfaceObject {
                  id: ID!
                  hello: Int
                }
              "#).unwrap()),
                        service("c", parse(r#"
                extend schema
                  @link(
                    url: "https://specs.apollo.dev/federation/v2.3"
                    import: ["@key", "@interfaceObject"]
                  )
                type Query {
                  someNewField: MyInterface
                }

                type MyInterface @key(fields: "id") @interfaceObject {
                  id: ID!
                  hello2: Int
                }
              "#).unwrap()),
                    ]);

                    hive_federation_composition::__internal::compose::assert_composition_success(&result, None).unwrap();

                    to_contain_graphql(result.supergraph_sdl(), r#"
            type IimplementMyInterface implements MyInterface
              @join__type(graph: A, key: "id")
              @join__implements(graph: A, interface: "MyInterface") {
              id: ID!
              field: String
              hello: Int @join__field
              hello2: Int @join__field
            }
          "#);

                    to_contain_graphql(result.supergraph_sdl(), r#"
            interface MyInterface
              @join__type(graph: A, key: "id")
              @join__type(graph: B, isInterfaceObject: true, key: "id")
              @join__type(graph: C, isInterfaceObject: true, key: "id") {
              id: ID!
              field: String @join__field(graph: A)
              hello: Int @join__field(graph: B)
              hello2: Int @join__field(graph: C)
            }
          "#);
                }

                #[ignore = "skipped in TypeScript"]
                fn interface_object_tries_to_contribute_field_with_conflicting_type_should_fail(api) {
                }

                #[ignore = "skipped in TypeScript"]
                fn several_interfaces_and_several_interface_objects_should_succeed(api) {
                }
            }
        }
    }

    test_implementations! {
        fn satisfiability_with_interface_object(api) {
            let result = api.compose_services(&[
                service("a", parse(r#"
            type Query {
              book: Book!
            }

            interface Media @key(fields: "id") {
              id: ID!
            }

            type Book implements Media @key(fields: "id") {
              id: ID!
              isbn: String!
            }

            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key"]
              )
          "#).unwrap()),
                service("b", parse(r#"
            type Media @key(fields: "id") @interfaceObject {
              id: ID!
            }

            type Query {
              topRatedMedia: [Media!]!
            }

            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key", "@interfaceObject"]
              )
          "#).unwrap()),
                service("c", parse(r#"
            type Query {
              cBook: Book
            }

            type Book @key(fields: "id") {
              id: ID!
            }

            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key"]
              )
          "#).unwrap()),
            ]);

            assert!(result.errors().is_none());
        }

        fn non_entity_implementations_can_reach_interface_object_fields_through_its_key(api) {
            let result = api.compose_services(&[
                service("a", parse(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key", "@shareable", "@interfaceObject"]
              )

            type Query {
              cart: Cart
            }

            type Cart {
              items: [Item]
            }

            interface Item {
              skuId: ID!
            }

            type DigitalItem implements Item {
              skuId: ID! @shareable
              download: Boolean
            }

            type PhysicalItem implements Item {
              skuId: ID! @shareable
              shipping: Boolean
            }
          "#).unwrap()),
                service("b", parse(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key", "@shareable", "@interfaceObject"]
              )

            type Item @interfaceObject @key(fields: "skuId") @shareable {
              skuId: ID!
              product: Product
            }

            type Product {
              id: ID!
              name: String
            }
          "#).unwrap()),
            ]);

            hive_federation_composition::__internal::compose::assert_composition_success(&result, None).unwrap();
        }

        fn non_entity_implementations_cannot_reach_interface_object_fields_when_the_key_fields_are_not_resolvable(api) {
            let result = api.compose_services(&[
                service("a", parse(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key", "@shareable", "@interfaceObject"]
              )

            type Query {
              cart: Cart
            }

            type Cart {
              items: [Item]
            }

            interface Item {
              skuId: ID!
            }

            type DigitalItem implements Item {
              skuId: ID! @shareable
              download: Boolean
            }
          "#).unwrap()),
                service("b", parse(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key", "@shareable", "@interfaceObject"]
              )

            type Item @interfaceObject @key(fields: "upc") @shareable {
              upc: ID!
              product: Product
            }

            type Product {
              id: ID!
              name: String
            }
          "#).unwrap()),
            ]);

            hive_federation_composition::__internal::compose::assert_composition_failure(&result, None).unwrap();
            assert_errors_contain(result.errors(), &[ErrorMatcher::new().code("SATISFIABILITY_ERROR")]);
        }

        fn non_entity_implementations_with_recursive_types_and_many_interface_object_subgraphs(api) {
            let interface_object_subgraphs = (0..20).map(|i| {
                service(
                    &format!("s{i}"),
                    parse(&format!(
                        r#"
          extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key", "@shareable", "@interfaceObject"]
              )

          type Item @interfaceObject @key(fields: "skuId") {{
            skuId: ID!
            f{i}: Meta{i}
          }}

          type Meta{i} {{
            child: Meta{i}
            name: String
          }}
        "#
                    ))
                    .unwrap(),
                )
            });

            let services: Vec<_> = std::iter::once(service("a", parse(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key", "@shareable", "@interfaceObject"]
              )

            type Query {
              items: [Item]
              cart: Cart
            }

            type Cart {
              items: [Item]
              cart: Cart
            }

            interface Item {
              skuId: ID!
              next: Item
              cart: Cart
            }

            type DigitalItem implements Item {
              skuId: ID! @shareable
              next: Item
              cart: Cart
              self: DigitalItem
            }

            type PhysicalItem implements Item {
              skuId: ID! @shareable
              next: Item
              cart: Cart
              other: DigitalItem
            }
          "#).unwrap()))
            .chain(interface_object_subgraphs)
            .collect();
            let result = api.compose_services(&services);

            hive_federation_composition::__internal::compose::assert_composition_success(&result, None).unwrap();
        }

        fn external_fields_of_interface_object_are_not_resolvable_locally_when_satisfying_requires(api) {
            let result = api.compose_services(&[
                service("a", parse(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: [
                  "@key"
                  "@shareable"
                  "@interfaceObject"
                  "@external"
                  "@requires"
                ]
              )

            type Query {
              items: [Item]
            }

            interface Item {
              id: ID!
              weight: Int
            }

            type Book implements Item {
              id: ID! @shareable
              weight: Int
            }
          "#).unwrap()),
                service("b", parse(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: [
                  "@key"
                  "@shareable"
                  "@interfaceObject"
                  "@external"
                  "@requires"
                ]
              )

            type Item @interfaceObject @key(fields: "id") @shareable {
              id: ID!
              weight: Int @external
              shipping: Int @requires(fields: "weight")
            }
          "#).unwrap()),
            ]);

            hive_federation_composition::__internal::compose::assert_composition_failure(&result, None).unwrap();
            assert_errors_contain(
                result.errors(),
                &[ErrorMatcher::new()
                    .message_containing(r#"cannot satisfy @require conditions on field "Item.shipping""#)
                    .code("SATISFIABILITY_ERROR")],
            );
        }

        fn non_shareable_implementation_field_resolved_by_interface_object_key_field_fails_with_invalid_field_sharing(api) {
            let result = api.compose_services(&[
                service("a", parse(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key", "@shareable", "@interfaceObject"]
              )

            type Query {
              cart: Cart
            }

            type Cart {
              items: [Item]
            }

            interface Item {
              skuId: ID!
            }

            type DigitalItem implements Item {
              skuId: ID!
              download: Boolean
            }
          "#).unwrap()),
                service("b", parse(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key", "@shareable", "@interfaceObject"]
              )

            type Item @interfaceObject @key(fields: "skuId") {
              skuId: ID!
              product: String
            }
          "#).unwrap()),
            ]);

            hive_federation_composition::__internal::compose::assert_composition_failure(&result, None).unwrap();
            assert_errors_contain(
                result.errors(),
                &[ErrorMatcher::new()
                    .message_containing(r#"Non-shareable field "DigitalItem.skuId" is resolved from multiple subgraphs: it is resolved from subgraphs "a" and "b" (through @interfaceObject field "Item.skuId") and defined as non-shareable in subgraph "a""#)
                    .code("INVALID_FIELD_SHARING")],
            );
        }

        fn non_shareable_implementation_field_resolved_by_interface_object_via_provides_fails_with_invalid_field_sharing(api) {
            let result = api.compose_services(&[
                service("a", parse(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key", "@interfaceObject"]
              )

            type Query {
              items: [Item]
            }

            interface Item @key(fields: "id") {
              id: ID!
              name: String
            }

            type DigitalItem implements Item @key(fields: "id") {
              id: ID!
              name: String
            }
          "#).unwrap()),
                service("b", parse(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key", "@interfaceObject", "@provides", "@external"]
              )

            # Query is intentionally defined before Item
            type Query {
              featuredItem: Item @provides(fields: "name")
            }

            type Item @interfaceObject @key(fields: "id") {
              id: ID!
              name: String @external
              price: Int
            }
          "#).unwrap()),
            ]);

            hive_federation_composition::__internal::compose::assert_composition_failure(&result, None).unwrap();
            assert_errors_contain(
                result.errors(),
                &[ErrorMatcher::new()
                    .message_containing(r#"Non-shareable field "DigitalItem.name" is resolved from multiple subgraphs: it is resolved from subgraphs "a" and "b" (through @interfaceObject field "Item.name") and defined as non-shareable in subgraph "a""#)
                    .code("INVALID_FIELD_SHARING")],
            );
        }

        fn override_on_interface_object_field_is_not_supported(api) {
            let result = api.compose_services(&[
                service("a", parse(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key", "@interfaceObject"]
              )

            type Query {
              items: [Item]
            }

            interface Item @key(fields: "id") {
              id: ID!
            }

            type Book implements Item @key(fields: "id") {
              id: ID!
            }
          "#).unwrap()),
                service("b", parse(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key", "@interfaceObject", "@override"]
              )

            type Item @interfaceObject @key(fields: "id") {
              id: ID!
              name: String @override(from: "a")
            }
          "#).unwrap()),
            ]);

            hive_federation_composition::__internal::compose::assert_composition_failure(&result, None).unwrap();
            assert_errors_equal(
                result.errors(),
                &[ErrorMatcher::new()
                    .message_containing(r#"@override is not yet supported on fields of @interfaceObject types: cannot be used on field "Item.name" on subgraph "b"."#)
                    .code("OVERRIDE_COLLISION_WITH_ANOTHER_DIRECTIVE")],
            );
        }

        fn interface_key_in_subgraphs_missing_implementation_types_fails_even_when_interface_object_is_used(api) {
            let result = api.compose_services(&[
                service("a", parse(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key", "@interfaceObject"]
              )

            type Query {
              items: [Item]
            }

            interface Item @key(fields: "id") {
              id: ID!
            }

            type Book implements Item @key(fields: "id") {
              id: ID!
            }
          "#).unwrap()),
                service("c", parse(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key", "@interfaceObject"]
              )

            interface Item @key(fields: "id") {
              id: ID!
            }

            type Movie implements Item @key(fields: "id") {
              id: ID!
            }
          "#).unwrap()),
                service("b", parse(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key", "@interfaceObject"]
              )

            type Item @interfaceObject @key(fields: "id") {
              id: ID!
              name: String
            }
          "#).unwrap()),
            ]);

            hive_federation_composition::__internal::compose::assert_composition_failure(&result, None).unwrap();
            assert_errors_equal(
                result.errors(),
                &[
                    ErrorMatcher::new()
                        .message_containing(r#"[a] Interface type "Item" has a resolvable key (@key(fields: "id")) in subgraph "a" but that subgraph is missing some of the supergraph implementation types of "Item". Subgraph "a" should define type "Movie" (and have it implement "Item")."#)
                        .code("INTERFACE_KEY_MISSING_IMPLEMENTATION_TYPE"),
                    ErrorMatcher::new()
                        .message_containing(r#"[c] Interface type "Item" has a resolvable key (@key(fields: "id")) in subgraph "c" but that subgraph is missing some of the supergraph implementation types of "Item". Subgraph "c" should define type "Book" (and have it implement "Item")."#)
                        .code("INTERFACE_KEY_MISSING_IMPLEMENTATION_TYPE"),
                ],
            );
        }

        fn shareable_field_shared_by_multiple_interface_object_subgraphs(api) {
            let result = api.compose_services(&[
                service("a", parse(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key", "@interfaceObject", "@shareable"]
              )

            type Query {
              items: [Item]
            }

            interface Item @key(fields: "id") {
              id: ID!
            }

            type Book implements Item @key(fields: "id") {
              id: ID!
            }
          "#).unwrap()),
                service("b", parse(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key", "@interfaceObject", "@shareable"]
              )

            type Item @interfaceObject @key(fields: "id") {
              id: ID!
              name: String @shareable
            }
          "#).unwrap()),
                service("c", parse(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key", "@interfaceObject", "@shareable"]
              )

            type Item @interfaceObject @key(fields: "id") {
              id: ID!
              name: String @shareable
            }
          "#).unwrap()),
            ]);

            hive_federation_composition::__internal::compose::assert_composition_success(&result, None).unwrap();
        }

        fn interface_object_type_marked_shareable_in_multiple_subgraphs(api) {
            let result = api.compose_services(&[
                service("a", parse(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key", "@interfaceObject", "@shareable"]
              )

            type Query {
              items: [Item]
            }

            interface Item @key(fields: "id") {
              id: ID!
            }

            type Book implements Item @key(fields: "id") {
              id: ID!
            }
          "#).unwrap()),
                service("b", parse(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key", "@interfaceObject", "@shareable"]
              )

            type Item @interfaceObject @key(fields: "id") @shareable {
              id: ID!
              name: String
            }
          "#).unwrap()),
                service("c", parse(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key", "@interfaceObject", "@shareable"]
              )

            type Item @interfaceObject @key(fields: "id") @shareable {
              id: ID!
              name: String
            }
          "#).unwrap()),
            ]);

            hive_federation_composition::__internal::compose::assert_composition_success(&result, None).unwrap();
        }

        fn interface_object_field_must_be_implemented_by_interfaces_implementing_the_interface(api) {
            let result = api.compose_services(&[
                service("a", parse(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key", "@interfaceObject"]
              )

            type Query {
              nodes: [Node]
            }

            interface Node @key(fields: "id") {
              id: ID!
            }

            interface Item implements Node {
              id: ID!
            }

            type Book implements Node & Item @key(fields: "id") {
              id: ID!
            }
          "#).unwrap()),
                service("b", parse(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key", "@interfaceObject"]
              )

            type Node @interfaceObject @key(fields: "id") {
              id: ID!
              createdAt: String
            }
          "#).unwrap()),
            ]);

            hive_federation_composition::__internal::compose::assert_composition_failure(&result, None).unwrap();
            assert_errors_equal(
                result.errors(),
                // Apollo prints an empty list of subgraphs after "is declared in", so we only match the rest of the message
                &[ErrorMatcher::new()
                    .message_containing(r#"but type "Item", which implements "Node" only in subgraph "a" does not have field "createdAt"."#)
                    .code("INTERFACE_FIELD_NO_IMPLEM")],
            );
        }
    }

    mod interface_object_alongside_federation_1_subgraphs {
        use super::*;

        test_implementations! {
            fn interface_object_composes_when_a_federation_1_subgraph_does_not_define_the_interface(api) {
                let result = api.compose_services(&[
                service("fed1", parse(r#"
              type Query {
                users: [User]
              }

              type User @key(fields: "id") {
                id: ID!
                name: String
              }
            "#).unwrap()),
                service("iface", parse(r#"
              extend schema
                @link(
                  url: "https://specs.apollo.dev/federation/v2.3"
                  import: ["@key"]
                )

              type Query {
                items: [Item]
              }

              interface Item @key(fields: "id") {
                id: ID!
              }

              type Book implements Item @key(fields: "id") {
                id: ID!
              }
            "#).unwrap()),
                service("fed2", parse(r#"
              extend schema
                @link(
                  url: "https://specs.apollo.dev/federation/v2.3"
                  import: ["@key", "@interfaceObject"]
                )

              type Item @key(fields: "id") @interfaceObject {
                id: ID!
                name: String
              }
            "#).unwrap()),
                ]);

                hive_federation_composition::__internal::compose::assert_composition_success(&result, None).unwrap();

                to_contain_graphql(result.public_sdl(), r#"
          interface Item {
            id: ID!
            name: String
          }
        "#);
                to_contain_graphql(result.public_sdl(), r#"
          type Book implements Item {
            id: ID!
            name: String
          }
        "#);
                to_contain_graphql(result.public_sdl(), r#"
          type User {
            id: ID!
            name: String
          }
        "#);
            }

            fn interface_object_composes_when_a_federation_1_subgraph_defines_the_interface_without_key(api) {
                let result = api.compose_services(&[
                service("fed1", parse(r#"
              type Query {
                node: Item
              }

              interface Item {
                id: ID!
              }

              type Book implements Item {
                id: ID!
              }
            "#).unwrap()),
                service("iface", parse(r#"
              extend schema
                @link(
                  url: "https://specs.apollo.dev/federation/v2.3"
                  import: ["@key"]
                )

              type Query {
                items: [Item]
              }

              interface Item @key(fields: "id") {
                id: ID!
              }

              type Book implements Item @key(fields: "id") {
                id: ID!
              }
            "#).unwrap()),
                service("fed2", parse(r#"
              extend schema
                @link(
                  url: "https://specs.apollo.dev/federation/v2.3"
                  import: ["@key", "@interfaceObject"]
                )

              type Item @key(fields: "id") @interfaceObject {
                id: ID!
                name: String
              }
            "#).unwrap()),
                ]);

                hive_federation_composition::__internal::compose::assert_composition_success(&result, None).unwrap();
            }

            fn interface_object_composes_when_a_federation_1_subgraph_has_key_on_a_different_interface(api) {
                let result = api.compose_services(&[
                service("fed1", parse(r#"
              type Query {
                nodes: [Node]
              }

              interface Node @key(fields: "id") {
                id: ID!
              }

              type Thing implements Node @key(fields: "id") {
                id: ID!
              }
            "#).unwrap()),
                service("iface", parse(r#"
              extend schema
                @link(
                  url: "https://specs.apollo.dev/federation/v2.3"
                  import: ["@key"]
                )

              type Query {
                items: [Item]
              }

              interface Item @key(fields: "id") {
                id: ID!
              }

              type Book implements Item @key(fields: "id") {
                id: ID!
              }
            "#).unwrap()),
                service("fed2", parse(r#"
              extend schema
                @link(
                  url: "https://specs.apollo.dev/federation/v2.3"
                  import: ["@key", "@interfaceObject"]
                )

              type Item @key(fields: "id") @interfaceObject {
                id: ID!
                name: String
              }
            "#).unwrap()),
                ]);

                hive_federation_composition::__internal::compose::assert_composition_success(&result, None).unwrap();
            }

            fn interface_object_fails_when_a_federation_1_subgraph_defines_key_on_the_interface_with_the_same_name(api) {
                let result = api.compose_services(&[
                service("fed1", parse(r#"
              type Query {
                items: [Item]
              }

              interface Item @key(fields: "id") {
                id: ID!
              }

              type Book implements Item @key(fields: "id") {
                id: ID!
              }
            "#).unwrap()),
                service("fed2", parse(r#"
              extend schema
                @link(
                  url: "https://specs.apollo.dev/federation/v2.3"
                  import: ["@key", "@interfaceObject"]
                )

              type Item @key(fields: "id") @interfaceObject {
                id: ID!
                name: String
              }
            "#).unwrap()),
                ]);

                hive_federation_composition::__internal::compose::assert_composition_failure(&result, None).unwrap();
                assert_errors_equal(
                    result.errors(),
                    &[ErrorMatcher::new()
                        .message(r#"The @interfaceObject directive is used on type "Item" in subgraph "fed2", which requires other subgraphs to resolve its type name via an interface @key. However, @key on an interface in a federation 1 subgraph does not mean it can fulfill the __typename-resolution requirement that @interfaceObject depends on. For subgraph "fed1", either upgrade them to federation 2 subgraphs or remove @key from the type."#)
                        .code("INTERFACE_OBJECT_USAGE_ERROR")],
                );
            }

            fn interface_object_fails_when_a_federation_1_subgraph_defines_key_on_the_interface_even_if_a_federation_2_subgraph_does_too(api) {
                let result = api.compose_services(&[
                service("fed1", parse(r#"
              type Query {
                items: [Item]
              }

              interface Item @key(fields: "id") {
                id: ID!
              }

              type Book implements Item @key(fields: "id") {
                id: ID!
              }
            "#).unwrap()),
                service("iface", parse(r#"
              extend schema
                @link(
                  url: "https://specs.apollo.dev/federation/v2.3"
                  import: ["@key"]
                )

              interface Item @key(fields: "id") {
                id: ID!
              }

              type Book implements Item @key(fields: "id") {
                id: ID!
              }
            "#).unwrap()),
                service("fed2", parse(r#"
              extend schema
                @link(
                  url: "https://specs.apollo.dev/federation/v2.3"
                  import: ["@key", "@interfaceObject"]
                )

              type Item @key(fields: "id") @interfaceObject {
                id: ID!
                name: String
              }
            "#).unwrap()),
                ]);

                hive_federation_composition::__internal::compose::assert_composition_failure(&result, None).unwrap();
                assert_errors_equal(
                    result.errors(),
                    &[ErrorMatcher::new()
                        .message(r#"The @interfaceObject directive is used on type "Item" in subgraph "fed2", which requires other subgraphs to resolve its type name via an interface @key. However, @key on an interface in a federation 1 subgraph does not mean it can fulfill the __typename-resolution requirement that @interfaceObject depends on. For subgraph "fed1", either upgrade them to federation 2 subgraphs or remove @key from the type."#)
                        .code("INTERFACE_OBJECT_USAGE_ERROR")],
                );
            }

            fn interface_object_fails_once_listing_every_federation_1_subgraph_with_key_on_the_interface(api) {
                let result = api.compose_services(&[
                service("fed1a", parse(r#"
              type Query {
                items: [Item]
              }

              interface Item @key(fields: "id") {
                id: ID!
              }

              type Book implements Item @key(fields: "id") {
                id: ID!
              }
            "#).unwrap()),
                service("fed1b", parse(r#"
              type Query {
                moreItems: [Item]
              }

              interface Item @key(fields: "id") {
                id: ID!
              }

              type Book implements Item @key(fields: "id") {
                id: ID!
              }
            "#).unwrap()),
                service("fed2", parse(r#"
              extend schema
                @link(
                  url: "https://specs.apollo.dev/federation/v2.3"
                  import: ["@key", "@interfaceObject"]
                )

              type Item @key(fields: "id") @interfaceObject {
                id: ID!
                name: String
              }
            "#).unwrap()),
                ]);

                hive_federation_composition::__internal::compose::assert_composition_failure(&result, None).unwrap();
                assert_errors_equal(
                    result.errors(),
                    &[ErrorMatcher::new()
                        .message(r#"The @interfaceObject directive is used on type "Item" in subgraph "fed2", which requires other subgraphs to resolve its type name via an interface @key. However, @key on an interface in a federation 1 subgraph does not mean it can fulfill the __typename-resolution requirement that @interfaceObject depends on. For subgraphs "fed1a" and "fed1b", either upgrade them to federation 2 subgraphs or remove @key from the type."#)
                        .code("INTERFACE_OBJECT_USAGE_ERROR")],
                );
            }

            fn interface_object_fails_once_listing_every_subgraph_that_uses_interface_object_on_the_type(api) {
                let result = api.compose_services(&[
                service("fed1", parse(r#"
              type Query {
                items: [Item]
              }

              interface Item @key(fields: "id") {
                id: ID!
              }

              type Book implements Item @key(fields: "id") {
                id: ID!
              }
            "#).unwrap()),
                service("zeta", parse(r#"
              extend schema
                @link(
                  url: "https://specs.apollo.dev/federation/v2.3"
                  import: ["@key", "@interfaceObject"]
                )

              type Item @key(fields: "id") @interfaceObject {
                id: ID!
                x: String
              }
            "#).unwrap()),
                service("alpha", parse(r#"
              extend schema
                @link(
                  url: "https://specs.apollo.dev/federation/v2.3"
                  import: ["@key", "@interfaceObject"]
                )

              type Item @key(fields: "id") @interfaceObject {
                id: ID!
                y: String
              }
            "#).unwrap()),
                ]);

                hive_federation_composition::__internal::compose::assert_composition_failure(&result, None).unwrap();
                assert_errors_equal(
                    result.errors(),
                    &[ErrorMatcher::new()
                        .message(r#"The @interfaceObject directive is used on type "Item" in subgraphs "alpha" and "zeta", which requires other subgraphs to resolve its type name via an interface @key. However, @key on an interface in a federation 1 subgraph does not mean it can fulfill the __typename-resolution requirement that @interfaceObject depends on. For subgraph "fed1", either upgrade them to federation 2 subgraphs or remove @key from the type."#)
                        .code("INTERFACE_OBJECT_USAGE_ERROR")],
                );
            }

            fn only_the_conflicting_interface_object_type_is_reported_when_a_subgraph_has_several_interface_object_types(api) {
                let result = api.compose_services(&[
                service("fed1", parse(r#"
              type Query {
                items: [Item]
              }

              interface Item @key(fields: "id") {
                id: ID!
              }

              type Book implements Item @key(fields: "id") {
                id: ID!
              }
            "#).unwrap()),
                service("iface", parse(r#"
              extend schema
                @link(
                  url: "https://specs.apollo.dev/federation/v2.3"
                  import: ["@key"]
                )

              type Query {
                nodes: [Node]
              }

              interface Node @key(fields: "id") {
                id: ID!
              }

              type Thing implements Node @key(fields: "id") {
                id: ID!
              }
            "#).unwrap()),
                service("fed2", parse(r#"
              extend schema
                @link(
                  url: "https://specs.apollo.dev/federation/v2.3"
                  import: ["@key", "@interfaceObject"]
                )

              type Item @key(fields: "id") @interfaceObject {
                id: ID!
                name: String
              }

              type Node @key(fields: "id") @interfaceObject {
                id: ID!
                label: String
              }
            "#).unwrap()),
                ]);

                hive_federation_composition::__internal::compose::assert_composition_failure(&result, None).unwrap();
                assert_errors_equal(
                    result.errors(),
                    &[ErrorMatcher::new()
                        .message(r#"The @interfaceObject directive is used on type "Item" in subgraph "fed2", which requires other subgraphs to resolve its type name via an interface @key. However, @key on an interface in a federation 1 subgraph does not mean it can fulfill the __typename-resolution requirement that @interfaceObject depends on. For subgraph "fed1", either upgrade them to federation 2 subgraphs or remove @key from the type."#)
                        .code("INTERFACE_OBJECT_USAGE_ERROR")],
                );
            }
        }
    }
}
