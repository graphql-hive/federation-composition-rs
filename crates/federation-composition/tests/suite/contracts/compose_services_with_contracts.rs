//! Port of `__tests__/contracts/compose-services-with-contracts.spec.ts`.

use crate::shared::*;

use hive_federation_composition::__internal::compose::compose_services as library_compose_services;
use hive_federation_composition::__internal::contracts::schema_contract::{
    compose_schema_contract, compose_services_with_contracts,
};
use hive_federation_composition::graphql_core::{
    visit_edit, Argument, Directive, EditAction, EditVisitor, Kind, NodeRef, Value, VisitInfo,
};
use hive_federation_composition::{extract_link_implementations, ComposedWithContracts, SchemaContract};

type Service = ServiceDefinition;

/// `describeResult(result)`: the error messages, or the supergraph SDL.
#[derive(Debug, PartialEq)]
enum Described {
    Errors(Vec<String>),
    SupergraphSdl(String),
    /// `settle`'s `{ thrown: String(error) }`.
    Thrown(String),
}

fn describe_result(result: &CompositionResult) -> Described {
    match result.errors() {
        Some(errors) => Described::Errors(errors.iter().map(|error| error.message.clone()).collect()),
        None => Described::SupergraphSdl(result.supergraph_sdl().unwrap().to_string()),
    }
}

/// `composeSchemaContract(services, contract.filter, contract.removeUnreachableTypes ?? true)`.
fn compose_contract(services: &[Service], contract: &SchemaContract) -> JsResult<CompositionResult> {
    compose_schema_contract(
        services.to_vec(),
        &contract.filter,
        contract.remove_unreachable_types.unwrap_or(true),
        None,
    )
}

/// `expectSameAsComposingEachContract(services, contracts)`: deriving contracts from the
/// composed supergraph must give exactly the result of composing each contract from the
/// subgraphs.
#[track_caller]
fn expect_same_as_composing_each_contract(services: &[Service], contracts: &[SchemaContract]) -> ComposedWithContracts {
    let result = compose_services_with_contracts(services, contracts).unwrap();

    assert_eq!(
        describe_result(&result.supergraph),
        describe_result(&library_compose_services(services.to_vec(), None).unwrap())
    );
    assert_eq!(result.contracts.len(), contracts.len());

    for (i, contract) in contracts.iter().enumerate() {
        assert_eq!(
            describe_result(&result.contracts[i]),
            describe_result(&compose_contract(services, contract).unwrap()),
            "contract {i}"
        );
    }

    result
}

/// `expectSameAsComposingEachContractOrThrow(services, contracts)`: like
/// [`expect_same_as_composing_each_contract`], but a contract may also throw
/// (`addInaccessibleToUnreachableTypes` does on some schemas), and it must throw the same way in
/// both.
fn expect_same_as_composing_each_contract_or_throw(services: &[Service], contracts: &[SchemaContract]) {
    let compared = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        expect_same_as_composing_each_contract(services, contracts);
    }));
    let Err(error) = compared else {
        return;
    };
    if !contracts.iter().any(|contract| throws_on_its_own(services, contract)) {
        std::panic::resume_unwind(error);
    }

    // One of the contracts throws, which stops the others, so compare them one by one.
    for contract in contracts {
        assert_eq!(
            settle(
                || compose_services_with_contracts(services, std::slice::from_ref(contract)).map(|result| result
                    .contracts
                    .into_iter()
                    .next()
                    .unwrap())
            ),
            settle(|| compose_contract(services, contract)),
        );
    }
}

fn throws_on_its_own(services: &[Service], contract: &SchemaContract) -> bool {
    matches!(settle(|| compose_contract(services, contract)), Described::Thrown(_))
}

fn settle(compose: impl FnOnce() -> JsResult<CompositionResult>) -> Described {
    match compose() {
        Ok(result) => describe_result(&result),
        Err(error) => Described::Thrown(error.to_js_string()),
    }
}

fn include(tags: &[&str]) -> SchemaContract {
    SchemaContract {
        filter: contract_filter(tags, &[]),
        remove_unreachable_types: None,
    }
}

fn exclude(tags: &[&str]) -> SchemaContract {
    SchemaContract {
        filter: contract_filter(&[], tags),
        remove_unreachable_types: None,
    }
}

fn fed2(imports: &[&str]) -> String {
    format!(
        r#"
  extend schema
    @link(
      url: "https://specs.apollo.dev/federation/v2.3"
      import: [{}]
    )
"#,
        imports
            .iter()
            .map(|i| format!("\"{i}\""))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

fn sdl_service(name: &str, sdl: &str) -> Service {
    service(name, parse(sdl).unwrap())
}

// TS: the spec file's top-level `describe` block has the file's name.
#[allow(clippy::module_inception)]
mod compose_services_with_contracts {
    use super::*;

    #[test]
    fn composes_the_supergraph_and_the_contracts_in_order() {
        let services = [sdl_service(
            "a",
            &format!(
                r#"
          {}
          type Query {{
            public: String @tag(name: "public")
            internal: String @tag(name: "internal")
          }}
        "#,
                fed2(&["@key", "@tag"])
            ),
        )];

        let result =
            expect_same_as_composing_each_contract(&services, &[exclude(&["internal"]), include(&["internal"])]);

        let public_sdl = |result: &CompositionResult| result.as_success().unwrap().public_sdl().unwrap().to_string();
        assert!(public_sdl(&result.supergraph).contains("internal: String"));
        assert!(!public_sdl(&result.contracts[0]).contains("internal: String"));
        assert!(public_sdl(&result.contracts[0]).contains("public: String"));
        assert!(public_sdl(&result.contracts[1]).contains("internal: String"));
        assert!(!public_sdl(&result.contracts[1]).contains("public: String"));
    }

    #[test]
    fn a_contract_does_not_leak_into_the_next_one() {
        let services = [sdl_service(
            "a",
            &format!(
                r#"
          {}
          type Query {{
            a: A @tag(name: "a")
            b: String @tag(name: "b")
          }}
          type A @key(fields: "id") {{
            id: ID!
            secret: String @tag(name: "secret")
          }}
          enum Color {{
            RED @tag(name: "a")
            BLUE @tag(name: "b")
          }}
        "#,
                fed2(&["@key", "@tag"])
            ),
        )];

        expect_same_as_composing_each_contract(
            &services,
            &[
                exclude(&["a"]), // fails: Query.a references the excluded type A
                exclude(&["secret"]),
                include(&["b"]),
                exclude(&["b"]),
                include(&[]),
            ],
        );
    }

    #[test]
    fn a_contract_reuses_the_definitions_it_does_not_change() {
        let services = [sdl_service(
            "a",
            &format!(
                r#"
          {}
          type Query {{
            user: User
            internal: String @tag(name: "internal")
          }}
          type User @key(fields: "id") {{
            id: ID!
            name: String
          }}
        "#,
                fed2(&["@key", "@tag"])
            ),
        )];

        let result = expect_same_as_composing_each_contract(&services, &[exclude(&["internal"])]);

        // NOTE(port): the TS checks that the contract's document holds the very `User` node of
        // the supergraph's (`toBe`) and a new `Query` node, because it shares the definitions
        // that print the same. A success here is its SDL, so the same is checked on the
        // printed definitions.
        fn definition(result: &CompositionResult, name: &str) -> Option<String> {
            result
                .as_success()
                .unwrap()
                .supergraph_document_node()
                .definitions
                .iter()
                .find(|node| node.as_node_ref().name().is_some_and(|n| n.value == name))
                .map(print)
        }

        assert!(definition(&result.contracts[0], "User").is_some());
        assert_eq!(
            definition(&result.contracts[0], "User"),
            definition(&result.supergraph, "User")
        );
        assert_ne!(
            definition(&result.contracts[0], "Query"),
            definition(&result.supergraph, "Query")
        );
    }

    #[test]
    fn subgraphs_fail_to_compose() {
        let services = [
            sdl_service(
                "a",
                &format!(
                    r#"
          {}
          type Query {{
            a: String @tag(name: "a")
          }}
        "#,
                    fed2(&["@key", "@tag"])
                ),
            ),
            sdl_service(
                "b",
                &format!(
                    r#"
          {}
          type Query {{
            a: Int
          }}
        "#,
                    fed2(&["@key", "@tag"])
                ),
            ),
        ];

        let result = expect_same_as_composing_each_contract(&services, &[exclude(&["a"])]);

        assert!(result.supergraph.errors().is_some());
        assert!(result.contracts[0].errors().is_some());
    }

    mod errors_introduced_by_a_contract {
        use super::*;

        /// The body of the `test.each`.
        fn check(code: &str, sdl: &str) {
            let result = expect_same_as_composing_each_contract(
                &[sdl_service("a", &format!("{}{sdl}", fed2(&["@key", "@tag"])))],
                &[exclude(&["internal"])],
            );

            assert_errors_contain(result.contracts[0].errors(), &[ErrorMatcher::new().code(code)]);
        }

        #[test]
        fn referenced_inaccessible() {
            check(
                "REFERENCED_INACCESSIBLE",
                r#"
          type Query {
            a: A @tag(name: "public")
          }
          type A @tag(name: "internal") {
            id: ID!
          }
        "#,
            );
        }

        #[test]
        fn required_inaccessible() {
            check(
                "REQUIRED_INACCESSIBLE",
                r#"
          type Query {
            a(id: ID! @tag(name: "internal")): String @tag(name: "public")
          }
        "#,
            );
        }

        #[test]
        fn only_inaccessible_children() {
            check(
                "ONLY_INACCESSIBLE_CHILDREN",
                r#"
          type Query {
            a: String @tag(name: "internal")
          }
        "#,
            );
        }

        #[test]
        fn query_root_type_inaccessible() {
            // reported by subgraph validation, before the supergraph is validated
            check(
                "QUERY_ROOT_TYPE_INACCESSIBLE",
                r#"
          type Query @tag(name: "internal") {
            a: String
          }
        "#,
            );
        }
    }

    // Cases where the tag filter works on the subgraphs in ways the composed supergraph alone
    // does not tell.
    mod same_result_as_filtering_the_subgraphs {
        use super::*;

        #[test]
        fn renamed_root_types_are_filtered_by_the_names_used_in_each_subgraph() {
            expect_same_as_composing_each_contract(
                &[
                    sdl_service(
                        "a",
                        r#"
              schema {
                query: CustomQueryName
              }
              type CustomQueryName {
                helloFromA: String @tag(name: "c")
              }
            "#,
                    ),
                    sdl_service(
                        "b",
                        r#"
              type Query @tag(name: "a") {
                helloFromB: String @tag(name: "c")
              }
            "#,
                    ),
                ],
                &[include(&["a"]), exclude(&["a"]), include(&["c"])],
            );
        }

        #[test]
        fn fields_of_a_type_annotated_with_external_federation_v1() {
            expect_same_as_composing_each_contract(
                &[sdl_service(
                    "users",
                    r#"
              type Query {
                users: [User]
              }
              type User @key(fields: "id") @external {
                id: ID!
                name: String!
              }
            "#,
                )],
                &[exclude(&["b"]), include(&["a"])],
            );
        }

        #[test]
        fn tag_on_an_external_field_stays_federation_v1() {
            expect_same_as_composing_each_contract(
                &[
                    sdl_service(
                        "inventory",
                        r#"
              directive @tag(name: String!) repeatable on FIELD_DEFINITION

              extend type Product @key(fields: "id") {
                id: ID! @external @tag(name: "public")
                delivery: String @tag(name: "public")
              }
            "#,
                    ),
                    sdl_service(
                        "products",
                        r#"
              directive @tag(name: String!) repeatable on FIELD_DEFINITION

              type Product @key(fields: "id") {
                id: ID!
                name: String @tag(name: "internal")
              }
              type Query {
                product: Product @tag(name: "public")
              }
            "#,
                    ),
                ],
                &[exclude(&["internal"]), include(&["public"])],
            );
        }

        #[test]
        fn tag_on_an_argument_of_a_directive_definition() {
            expect_same_as_composing_each_contract(
                &[sdl_service(
                    "a",
                    r#"
              extend schema
                @link(
                  url: "https://specs.apollo.dev/federation/v2.2"
                  import: ["@tag", "@composeDirective"]
                )
                @link(
                  url: "https://myspecs.dev/access/v1.0"
                  import: ["@access"]
                )
                @composeDirective(name: "@access")

              directive @access(
                scope: String @tag(name: "admin")
              ) on FIELD_DEFINITION

              type Query {
                employee: String @tag(name: "admin") @access(scope: "admin")
                name: String
              }
            "#,
                )],
                &[exclude(&["admin"]), include(&["admin"])],
            );
        }

        #[test]
        fn federation_types_declared_in_a_subgraph() {
            expect_same_as_composing_each_contract(
                &[sdl_service(
                    "users",
                    r#"
              extend schema
                @link(
                  url: "https://specs.apollo.dev/federation/v2.3"
                  import: ["@key", "FieldSet"]
                )

              scalar FieldSet @federation__tag(name: "internal")

              type Query {
                user: User
              }
              type User @key(fields: "id") {
                id: ID!
              }
            "#,
                )],
                &[exclude(&["internal"])],
            );
        }

        #[test]
        fn excluded_argument_of_an_interface_field() {
            expect_same_as_composing_each_contract(
                &[sdl_service(
                    "a",
                    &format!(
                        r#"
              {}
              interface User {{
                id: ID!
                tags(limit: Int @tag(name: "internal")): [String!]!
              }}
              type Admin implements User @key(fields: "id") {{
                id: ID!
                tags(limit: Int): [String!]!
              }}
              type Query {{
                users: [User]
              }}
            "#,
                        fed2(&["@key", "@tag"])
                    ),
                )],
                &[exclude(&["internal"])],
            );
        }

        #[test]
        fn untagged_arguments_of_an_included_field_inherit_its_tags() {
            expect_same_as_composing_each_contract(
                &[sdl_service(
                    "a",
                    &format!(
                        r#"
              {}
              type Query {{
                user(id: ID!): User @tag(name: "public")
                users(first: Int, debug: Boolean @tag(name: "internal")): [User]
                  @tag(name: "public")
              }}
              type User @key(fields: "id") @tag(name: "public") {{
                id: ID!
              }}
            "#,
                        fed2(&["@key", "@tag"])
                    ),
                )],
                &[include(&["public"]), include(&["public", "internal"])],
            );
        }
    }

    // A guard against the two implementations of the tag filter drifting apart:
    // the subgraph transform (composeSchemaContract) and the supergraph state filter.
    // Sparse tags exercise `include` (most elements untagged, arguments inheriting field tags),
    // dense tags exercise types with all children excluded and the spec links.
    fn random_tags_on_a_real_world_schema(services: Vec<Service>) {
        for density in [0.1, 0.33, 0.8] {
            for seed in [1, 2, 3] {
                let mut random = create_random(seed);
                let tagged: Vec<Service> = services
                    .iter()
                    .map(|service| Service {
                        type_defs: add_random_tags(&service.type_defs, &mut random, density),
                        ..service.clone()
                    })
                    .collect();

                expect_same_as_composing_each_contract_or_throw(
                    &tagged,
                    &[
                        include(&["a"]),
                        exclude(&["b"]),
                        SchemaContract {
                            filter: contract_filter(&["a", "c"], &["b"]),
                            remove_unreachable_types: Some(false),
                        },
                    ],
                );
            }
        }
    }

    #[test]
    fn random_tags_on_a_real_world_schema_dgs() {
        random_tags_on_a_real_world_schema(get_subgraphs_of_dgs());
    }

    #[test]
    fn random_tags_on_a_real_world_schema_stars_stuff() {
        let stars = create_stars_stuff();
        random_tags_on_a_real_world_schema(vec![
            stars.inventory,
            stars.reviews,
            stars.pandas,
            stars.products,
            stars.users,
        ]);
    }
}

/// `createRandom(seed)`: a linear congruential generator.
fn create_random(mut seed: u32) -> impl FnMut() -> f64 {
    move || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        f64::from(seed) / 2f64.powi(32)
    }
}

/// `addRandomTags(typeDefs, random, density)`: adds `@tag(name: "a" | "b" | "c")` to a share
/// (`density`) of types, fields, arguments and enum values.
fn add_random_tags(
    type_defs: &hive_federation_composition::graphql_core::Document,
    random: &mut dyn FnMut() -> f64,
    density: f64,
) -> hive_federation_composition::graphql_core::Document {
    let tag_directive_name = extract_link_implementations(type_defs)
        .unwrap()
        .resolve_import_name("https://specs.apollo.dev/federation", "@tag");

    struct AddTags<'r> {
        random: &'r mut dyn FnMut() -> f64,
        density: f64,
        tag_directive_name: String,
    }

    impl EditVisitor for AddTags<'_> {
        fn enter(&mut self, node: NodeRef<'_>, _info: &VisitInfo<'_, '_>) -> EditAction {
            let taggable = matches!(
                node.kind(),
                Kind::ObjectTypeDefinition
                    | Kind::ObjectTypeExtension
                    | Kind::InterfaceTypeDefinition
                    | Kind::InputObjectTypeDefinition
                    | Kind::EnumTypeDefinition
                    | Kind::ScalarTypeDefinition
                    | Kind::UnionTypeDefinition
                    | Kind::FieldDefinition
                    | Kind::InputValueDefinition
                    | Kind::EnumValueDefinition
            );
            if !taggable || (self.random)() > self.density {
                return EditAction::Continue;
            }

            let mut tag = || {
                Directive::new(
                    self.tag_directive_name.clone(),
                    vec![Argument::new(
                        "name",
                        Value::string(["a", "b", "c"][((self.random)() * 3.0).floor() as usize]),
                    )],
                )
            };

            macro_rules! with_tag {
                ($n:expr) => {{
                    // `@tag` can't be applied to external fields
                    if $n.directives.iter().any(|d| d.name.value.ends_with("external")) {
                        return EditAction::Continue;
                    }
                    let mut n = $n.clone();
                    n.directives.push(tag());
                    EditAction::Replace(n.into())
                }};
            }

            match node {
                NodeRef::ObjectTypeDefinition(n) => with_tag!(n),
                NodeRef::ObjectTypeExtension(n) => with_tag!(n),
                NodeRef::InterfaceTypeDefinition(n) => with_tag!(n),
                NodeRef::InputObjectTypeDefinition(n) => with_tag!(n),
                NodeRef::EnumTypeDefinition(n) => with_tag!(n),
                NodeRef::ScalarTypeDefinition(n) => with_tag!(n),
                NodeRef::UnionTypeDefinition(n) => with_tag!(n),
                NodeRef::FieldDefinition(n) => with_tag!(n),
                NodeRef::InputValueDefinition(n) => with_tag!(n),
                NodeRef::EnumValueDefinition(n) => with_tag!(n),
                _ => EditAction::Continue,
            }
        }
    }

    visit_edit(
        type_defs,
        &mut AddTags {
            random,
            density,
            tag_directive_name,
        },
    )
    .into_document()
}
