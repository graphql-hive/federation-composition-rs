//! Port of `__tests__/subgraph/link-name-conflicts.spec.ts`.

use crate::shared::*;

mod conflicting_feature_namespaces {
    use super::*;

    test_implementations! {
        fn two_features_with_the_same_name(api) {
            let result = api.compose_services(&[
                service("a", graphql!(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key"]
              )
              @link(url: "https://a.dev/foo/v1.0")
              @link(url: "https://b.dev/foo/v1.0")

            type Query {
              a: String
            }
          "#)),
            ]);

            assert_composition_failure(&result);
            assert_errors_equal(
                result.errors(),
                &[ErrorMatcher::new()
                    .message(r#"[a] Cannot link feature https://b.dev/foo as "foo" since another feature "https://a.dev/foo" already uses that alias. Please rename the feature to avoid conflicts via "as"."#)
                    .code("INVALID_LINK_DIRECTIVE_USAGE")],
            );
        }

        fn a_feature_renamed_with_as_to_the_name_of_another_feature(api) {
            let result = api.compose_services(&[
                service("a", graphql!(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key"]
              )
              @link(url: "https://a.dev/foo/v1.0")
              @link(url: "https://b.dev/bar/v1.0", as: "foo")

            type Query {
              a: String
            }
          "#)),
            ]);

            assert_composition_failure(&result);
            assert_errors_equal(
                result.errors(),
                &[ErrorMatcher::new()
                    .message(r#"[a] Cannot link feature https://b.dev/bar as "foo" since another feature "https://a.dev/foo" already uses that alias. Please rename the feature to avoid conflicts via "as"."#)
                    .code("INVALID_LINK_DIRECTIVE_USAGE")],
            );
        }

        fn a_feature_with_the_same_name_as_the_federation_spec(api) {
            let result = api.compose_services(&[
                service("a", graphql!(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key"]
              )
              @link(url: "https://a.dev/federation/v1.0")

            type Query {
              a: String
            }
          "#)),
            ]);

            assert_composition_failure(&result);
            assert_errors_equal(
                result.errors(),
                &[ErrorMatcher::new()
                    .message(r#"[a] Cannot link feature https://a.dev/federation as "federation" since another feature "https://specs.apollo.dev/federation" already uses that alias. Please rename the feature to avoid conflicts via "as"."#)
                    .code("INVALID_LINK_DIRECTIVE_USAGE")],
            );
        }

        fn a_feature_with_the_same_name_as_the_implicitly_linked_link_spec(api) {
            let result = api.compose_services(&[
                service("a", graphql!(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key"]
              )
              @link(url: "https://a.dev/link/v1.0")

            type Query {
              a: String
            }
          "#)),
            ]);

            assert_composition_failure(&result);
            assert_errors_equal(
                result.errors(),
                &[ErrorMatcher::new()
                    .message(r#"[a] Cannot link feature https://a.dev/link as "link" since another feature "https://specs.apollo.dev/link" already uses that alias. Please rename the feature to avoid conflicts via "as"."#)
                    .code("INVALID_LINK_DIRECTIVE_USAGE")],
            );
        }

        fn renaming_one_of_the_features_with_as_resolves_the_conflict(api) {
            let result = api.compose_services(&[
                service("a", graphql!(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key"]
              )
              @link(url: "https://a.dev/foo/v1.0")
              @link(url: "https://b.dev/foo/v1.0", as: "bfoo")

            type Query {
              a: String
            }
          "#)),
            ]);

            assert_composition_success(&result);
        }
    }
}

mod conflicting_imports {
    use super::*;

    test_implementations! {
        fn the_same_directive_imported_from_two_features(api) {
            let result = api.compose_services(&[
                service("a", graphql!(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key"]
              )
              @link(url: "https://a.dev/aspec/v1.0", import: ["@bar"])
              @link(url: "https://b.dev/bspec/v1.0", import: ["@bar"])

            directive @bar on FIELD_DEFINITION
            type Query {
              a: String
            }
          "#)),
            ]);

            assert_composition_failure(&result);
            assert_errors_equal(
                result.errors(),
                &[ErrorMatcher::new()
                    .message(r#"[a] Cannot import "@bar" from feature "https://b.dev/bspec" since it was previously imported from feature "https://a.dev/aspec". Please rename the import to avoid conflicts via "as"."#)
                    .code("INVALID_LINK_DIRECTIVE_USAGE")],
            );
        }

        fn the_same_type_imported_from_two_features(api) {
            let result = api.compose_services(&[
                service("a", graphql!(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key"]
              )
              @link(url: "https://a.dev/aspec/v1.0", import: ["Baz"])
              @link(url: "https://b.dev/bspec/v1.0", import: ["Baz"])

            scalar Baz
            type Query {
              a: Baz
            }
          "#)),
            ]);

            assert_composition_failure(&result);
            assert_errors_equal(
                result.errors(),
                &[ErrorMatcher::new()
                    .message(r#"[a] Cannot import "Baz" from feature "https://b.dev/bspec" since it was previously imported from feature "https://a.dev/aspec". Please rename the import to avoid conflicts via "as"."#)
                    .code("INVALID_LINK_DIRECTIVE_USAGE")],
            );
        }

        fn an_import_renamed_with_as_to_a_name_imported_from_another_feature(api) {
            let result = api.compose_services(&[
                service("a", graphql!(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key"]
              )
              @link(url: "https://a.dev/aspec/v1.0", import: ["@bar"])
              @link(
                url: "https://b.dev/bspec/v1.0"
                import: [{ name: "@qux", as: "@bar" }]
              )

            directive @bar on FIELD_DEFINITION
            type Query {
              a: String
            }
          "#)),
            ]);

            assert_composition_failure(&result);
            assert_errors_equal(
                result.errors(),
                &[ErrorMatcher::new()
                    .message(r#"[a] Cannot import "@qux" as "@bar" from feature "https://b.dev/bspec" since it was previously imported from feature "https://a.dev/aspec". Please rename the import to avoid conflicts via "as"."#)
                    .code("INVALID_LINK_DIRECTIVE_USAGE")],
            );
        }

        fn a_directive_also_imported_from_the_federation_spec(api) {
            let result = api.compose_services(&[
                service("a", graphql!(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key"]
              )
              @link(url: "https://a.dev/aspec/v1.0", import: ["@key"])

            type Query {
              a: String
            }
          "#)),
            ]);

            assert_composition_failure(&result);
            assert_errors_equal(
                result.errors(),
                &[ErrorMatcher::new()
                    .message(r#"[a] Cannot import "@key" from feature "https://a.dev/aspec" since it was previously imported from feature "https://specs.apollo.dev/federation". Please rename the import to avoid conflicts via "as"."#)
                    .code("INVALID_LINK_DIRECTIVE_USAGE")],
            );
        }

        fn a_type_also_imported_from_the_link_spec(api) {
            let result = api.compose_services(&[
                service("a", graphql!(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/link/v1.0"
                import: ["Import"]
              )
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key"]
              )
              @link(url: "https://a.dev/aspec/v1.0", import: ["Import"])

            scalar Import
            type Query {
              a: String
            }
          "#)),
            ]);

            assert_composition_failure(&result);
            assert_errors_equal(
                result.errors(),
                &[ErrorMatcher::new()
                    .message(r#"[a] Cannot import "Import" from feature "https://a.dev/aspec" since it was previously imported from feature "https://specs.apollo.dev/link". Please rename the import to avoid conflicts via "as"."#)
                    .code("INVALID_LINK_DIRECTIVE_USAGE")],
            );
        }

        fn renaming_one_of_the_imports_with_as_resolves_the_conflict(api) {
            let result = api.compose_services(&[
                service("a", graphql!(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key"]
              )
              @link(url: "https://a.dev/aspec/v1.0", import: ["@bar"])
              @link(
                url: "https://b.dev/bspec/v1.0"
                import: [{ name: "@bar", as: "@bbar" }]
              )

            directive @bar on FIELD_DEFINITION
            directive @bbar on FIELD_DEFINITION
            type Query {
              a: String
            }
          "#)),
            ]);

            assert_composition_success(&result);
        }

        fn a_federation_directive_that_is_not_imported_from_the_federation_spec_can_be_imported_from_another_feature(api) {
            let result = api.compose_services(&[
                service("a", graphql!(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key"]
              )
              @link(url: "https://a.dev/aspec/v1.0", import: ["@shareable"])

            directive @shareable on FIELD_DEFINITION
            type Query {
              a: String
            }
          "#)),
            ]);

            assert_composition_success(&result);
        }

        fn a_directive_and_a_type_with_the_same_name_can_be_imported_from_different_features(api) {
            let result = api.compose_services(&[
                service("a", graphql!(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key"]
              )
              @link(url: "https://a.dev/aspec/v1.0", import: ["@baz"])
              @link(url: "https://b.dev/bspec/v1.0", import: ["Baz"])

            scalar Baz
            directive @baz on FIELD_DEFINITION
            type Query {
              a: Baz
            }
          "#)),
            ]);

            assert_composition_success(&result);
        }

        fn the_same_directive_can_be_imported_from_different_features_in_different_subgraphs(api) {
            let result = api.compose_services(&[
                service("a", graphql!(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key"]
              )
              @link(url: "https://a.dev/aspec/v1.0", import: ["@bar"])

            directive @bar on FIELD_DEFINITION
            type Query {
              a: String
            }
          "#)),
                service("b", graphql!(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key"]
              )
              @link(url: "https://b.dev/bspec/v1.0", import: ["@bar"])

            directive @bar on FIELD_DEFINITION
            type Query {
              b: String
            }
          "#)),
            ]);

            assert_composition_success(&result);

            // Neither directive is composed, so the supergraph links neither feature.
            assert_not_to_match_string(result.supergraph_sdl(), "https://a.dev/aspec");
            assert_not_to_match_string(result.supergraph_sdl(), "https://b.dev/bspec");
        }
    }
}

mod imports_confused_with_namespaced_names_of_another_feature {
    use super::*;

    test_implementations! {
        fn a_directive_with_the_name_of_another_feature_s_root_directive(api) {
            let result = api.compose_services(&[
                service("a", graphql!(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key"]
              )
              @link(url: "https://a.dev/aspec/v1.0", import: ["@foo"])
              @link(url: "https://b.dev/foo/v1.0")

            directive @foo on FIELD_DEFINITION
            type Query {
              a: String
            }
          "#)),
            ]);

            assert_composition_failure(&result);
            assert_errors_equal(
                result.errors(),
                &[ErrorMatcher::new()
                    .message(r#"[a] Cannot import "@foo" from feature "https://a.dev/aspec" since it can be confused with a namespaced name from another linked feature "https://b.dev/foo". Please rename the import or feature to avoid conflicts via "as"."#)
                    .code("INVALID_LINK_DIRECTIVE_USAGE")],
            );
        }

        fn a_directive_with_the_name_of_the_root_directive_of_a_feature_linked_earlier(api) {
            let result = api.compose_services(&[
                service("a", graphql!(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key"]
              )
              @link(url: "https://b.dev/foo/v1.0")
              @link(url: "https://a.dev/aspec/v1.0", import: ["@foo"])

            directive @foo on FIELD_DEFINITION
            type Query {
              a: String
            }
          "#)),
            ]);

            assert_composition_failure(&result);
            assert_errors_equal(
                result.errors(),
                &[ErrorMatcher::new()
                    .message(r#"[a] Cannot import "@foo" from feature "https://a.dev/aspec" since it can be confused with a namespaced name from another linked feature "https://b.dev/foo". Please rename the import or feature to avoid conflicts via "as"."#)
                    .code("INVALID_LINK_DIRECTIVE_USAGE")],
            );
        }

        fn a_directive_with_the_name_of_the_root_directive_of_a_feature_renamed_with_as(api) {
            let result = api.compose_services(&[
                service("a", graphql!(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key"]
              )
              @link(url: "https://a.dev/aspec/v1.0", import: ["@bar"])
              @link(url: "https://b.dev/bspec/v1.0", as: "bar")

            directive @bar on FIELD_DEFINITION
            type Query {
              a: String
            }
          "#)),
            ]);

            assert_composition_failure(&result);
            assert_errors_equal(
                result.errors(),
                &[ErrorMatcher::new()
                    .message(r#"[a] Cannot import "@bar" from feature "https://a.dev/aspec" since it can be confused with a namespaced name from another linked feature "https://b.dev/bspec". Please rename the import or feature to avoid conflicts via "as"."#)
                    .code("INVALID_LINK_DIRECTIVE_USAGE")],
            );
        }

        fn an_import_renamed_with_as_to_another_feature_s_root_directive(api) {
            let result = api.compose_services(&[
                service("a", graphql!(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key"]
              )
              @link(
                url: "https://a.dev/aspec/v1.0"
                import: [{ name: "@bar", as: "@foo" }]
              )
              @link(url: "https://b.dev/foo/v1.0")

            directive @foo on FIELD_DEFINITION
            type Query {
              a: String
            }
          "#)),
            ]);

            assert_composition_failure(&result);
            assert_errors_equal(
                result.errors(),
                &[ErrorMatcher::new()
                    .message(r#"[a] Cannot import "@bar" as "@foo" from feature "https://a.dev/aspec" since it can be confused with a namespaced name from another linked feature "https://b.dev/foo". Please rename the import or feature to avoid conflicts via "as"."#)
                    .code("INVALID_LINK_DIRECTIVE_USAGE")],
            );
        }

        fn a_directive_with_another_feature_s_namespace_prefix(api) {
            let result = api.compose_services(&[
                service("a", graphql!(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key"]
              )
              @link(url: "https://a.dev/aspec/v1.0", import: ["@foo__x"])
              @link(url: "https://b.dev/foo/v1.0")

            directive @foo__x on FIELD_DEFINITION
            type Query {
              a: String
            }
          "#)),
            ]);

            assert_composition_failure(&result);
            assert_errors_equal(
                result.errors(),
                &[ErrorMatcher::new()
                    .message(r#"[a] Cannot import "@foo__x" from feature "https://a.dev/aspec" since it can be confused with a namespaced name from another linked feature "https://b.dev/foo". Please rename the import or feature to avoid conflicts via "as"."#)
                    .code("INVALID_LINK_DIRECTIVE_USAGE")],
            );
        }

        fn a_type_with_another_feature_s_namespace_prefix(api) {
            let result = api.compose_services(&[
                service("a", graphql!(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key"]
              )
              @link(url: "https://a.dev/aspec/v1.0", import: ["foo__Bar"])
              @link(url: "https://b.dev/foo/v1.0")

            scalar foo__Bar
            type Query {
              a: foo__Bar
            }
          "#)),
            ]);

            assert_composition_failure(&result);
            assert_errors_equal(
                result.errors(),
                &[ErrorMatcher::new()
                    .message(r#"[a] Cannot import "foo__Bar" from feature "https://a.dev/aspec" since it can be confused with a namespaced name from another linked feature "https://b.dev/foo". Please rename the import or feature to avoid conflicts via "as"."#)
                    .code("INVALID_LINK_DIRECTIVE_USAGE")],
            );
        }

        fn link_imported_from_another_feature(api) {
            let result = api.compose_services(&[
                service("a", graphql!(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key"]
              )
              @link(url: "https://a.dev/aspec/v1.0", import: ["@link"])

            type Query {
              a: String
            }
          "#)),
            ]);

            assert_composition_failure(&result);
            assert_errors_equal(
                result.errors(),
                &[ErrorMatcher::new()
                    .message(r#"[a] Cannot import "@link" from feature "https://a.dev/aspec" since it can be confused with a namespaced name from another linked feature "https://specs.apollo.dev/link". Please rename the import or feature to avoid conflicts via "as"."#)
                    .code("INVALID_LINK_DIRECTIVE_USAGE")],
            );
        }

        fn federation_imported_from_another_feature(api) {
            let result = api.compose_services(&[
                service("a", graphql!(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key"]
              )
              @link(url: "https://a.dev/aspec/v1.0", import: ["@federation"])

            directive @federation on FIELD_DEFINITION
            type Query {
              a: String
            }
          "#)),
            ]);

            assert_composition_failure(&result);
            assert_errors_equal(
                result.errors(),
                &[ErrorMatcher::new()
                    .message(r#"[a] Cannot import "@federation" from feature "https://a.dev/aspec" since it can be confused with a namespaced name from another linked feature "https://specs.apollo.dev/federation". Please rename the import or feature to avoid conflicts via "as"."#)
                    .code("INVALID_LINK_DIRECTIVE_USAGE")],
            );
        }

        fn a_feature_can_import_its_own_root_directive(api) {
            let result = api.compose_services(&[
                service("a", graphql!(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key"]
              )
              @link(url: "https://a.dev/foo/v1.0", import: ["@foo"])

            directive @foo on FIELD_DEFINITION
            type Query {
              a: String @foo
            }
          "#)),
            ]);

            assert_composition_success(&result);
        }

        fn a_type_with_the_name_of_another_feature_s_namespace(api) {
            let result = api.compose_services(&[
                service("a", graphql!(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key"]
              )
              @link(url: "https://a.dev/aspec/v1.0", import: ["foo"])
              @link(url: "https://b.dev/foo/v1.0")

            scalar foo
            type Query {
              a: foo
            }
          "#)),
            ]);

            assert_composition_success(&result);
        }
    }
}

mod standalone_tag_and_inaccessible_specs {
    use super::*;

    test_implementations! {
        fn tag_imported_from_both_the_federation_spec_and_the_tag_spec(api) {
            let result = api.compose_services(&[
                service("a", graphql!(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key", "@tag"]
              )
              @link(url: "https://specs.apollo.dev/tag/v0.2", import: ["@tag"])

            type Query {
              a: String @tag(name: "x")
            }
          "#)),
            ]);

            assert_composition_failure(&result);
            assert_errors_equal(
                result.errors(),
                &[ErrorMatcher::new()
                    .message(r#"[a] Please import "@tag" from the feature "https://specs.apollo.dev/federation" instead of using "https://specs.apollo.dev/tag" to avoid potential unexpected behavior in the future."#)
                    .code("INVALID_LINK_DIRECTIVE_USAGE")],
            );
        }

        fn tag_imported_from_the_federation_spec_while_the_tag_spec_is_linked(api) {
            let result = api.compose_services(&[
                service("a", graphql!(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key", "@tag"]
              )
              @link(url: "https://specs.apollo.dev/tag/v0.2")

            type Query {
              a: String @tag(name: "x")
            }
          "#)),
            ]);

            assert_composition_failure(&result);
            assert_errors_equal(
                result.errors(),
                &[ErrorMatcher::new()
                    .message(r#"[a] Please import "@tag" from the feature "https://specs.apollo.dev/federation" instead of using "https://specs.apollo.dev/tag" to avoid potential unexpected behavior in the future."#)
                    .code("INVALID_LINK_DIRECTIVE_USAGE")],
            );
        }

        fn tag_imported_from_the_federation_spec_while_the_tag_spec_is_linked_earlier(api) {
            let result = api.compose_services(&[
                service("a", graphql!(r#"
            extend schema
              @link(url: "https://specs.apollo.dev/tag/v0.2", import: ["@tag"])
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key", "@tag"]
              )

            type Query {
              a: String @tag(name: "x")
            }
          "#)),
            ]);

            assert_composition_failure(&result);
            assert_errors_equal(
                result.errors(),
                &[ErrorMatcher::new()
                    .message(r#"[a] Please import "@tag" from the feature "https://specs.apollo.dev/federation" instead of using "https://specs.apollo.dev/tag" to avoid potential unexpected behavior in the future."#)
                    .code("INVALID_LINK_DIRECTIVE_USAGE")],
            );
        }

        fn tag_imported_from_the_federation_spec_and_from_the_tag_spec_renamed_with_as(api) {
            let result = api.compose_services(&[
                service("a", graphql!(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key", "@tag"]
              )
              @link(
                url: "https://specs.apollo.dev/tag/v0.2"
                as: "t"
                import: ["@tag"]
              )

            type Query {
              a: String @tag(name: "x")
            }
          "#)),
            ]);

            assert_composition_failure(&result);
            assert_errors_equal(
                result.errors(),
                &[ErrorMatcher::new()
                    .message(r#"[a] Please import "@tag" from the feature "https://specs.apollo.dev/federation" instead of using "https://specs.apollo.dev/tag" to avoid potential unexpected behavior in the future."#)
                    .code("INVALID_LINK_DIRECTIVE_USAGE")],
            );
        }

        fn inaccessible_imported_from_the_federation_spec_while_the_inaccessible_spec_is_linked(api) {
            let result = api.compose_services(&[
                service("a", graphql!(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key", "@inaccessible"]
              )
              @link(url: "https://specs.apollo.dev/inaccessible/v0.2")

            type Query {
              a: String
              b: String @inaccessible
            }
          "#)),
            ]);

            assert_composition_failure(&result);
            assert_errors_equal(
                result.errors(),
                &[ErrorMatcher::new()
                    .message(r#"[a] Please import "@inaccessible" from the feature "https://specs.apollo.dev/federation" instead of using "https://specs.apollo.dev/inaccessible" to avoid potential unexpected behavior in the future."#)
                    .code("INVALID_LINK_DIRECTIVE_USAGE")],
            );
        }

        fn inaccessible_imported_from_both_the_federation_spec_and_the_inaccessible_spec(api) {
            let result = api.compose_services(&[
                service("a", graphql!(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key", "@inaccessible"]
              )
              @link(
                url: "https://specs.apollo.dev/inaccessible/v0.2"
                import: ["@inaccessible"]
              )

            type Query {
              a: String
              b: String @inaccessible
            }
          "#)),
            ]);

            assert_composition_failure(&result);
            assert_errors_equal(
                result.errors(),
                &[ErrorMatcher::new()
                    .message(r#"[a] Please import "@inaccessible" from the feature "https://specs.apollo.dev/federation" instead of using "https://specs.apollo.dev/inaccessible" to avoid potential unexpected behavior in the future."#)
                    .code("INVALID_LINK_DIRECTIVE_USAGE")],
            );
        }

        fn the_standalone_spec_linked_first_is_reported_when_both_are_linked(api) {
            let result = api.compose_services(&[
                service("a", graphql!(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key", "@tag", "@inaccessible"]
              )
              @link(url: "https://specs.apollo.dev/inaccessible/v0.2")
              @link(url: "https://specs.apollo.dev/tag/v0.2")

            type Query {
              a: String @tag(name: "x")
              b: String @inaccessible
            }
          "#)),
            ]);

            assert_composition_failure(&result);
            assert_errors_equal(
                result.errors(),
                &[ErrorMatcher::new()
                    .message(r#"[a] Please import "@inaccessible" from the feature "https://specs.apollo.dev/federation" instead of using "https://specs.apollo.dev/inaccessible" to avoid potential unexpected behavior in the future."#)
                    .code("INVALID_LINK_DIRECTIVE_USAGE")],
            );
        }

        fn tag_imported_from_the_federation_spec_while_the_tag_spec_is_renamed_with_as(api) {
            let result = api.compose_services(&[
                service("a", graphql!(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key", "@tag"]
              )
              @link(url: "https://specs.apollo.dev/tag/v0.2", as: "t")

            type Query {
              a: String @tag(name: "x")
            }
          "#)),
            ]);

            assert_composition_success(&result);
        }
    }
}

mod reporting {
    use super::*;

    test_implementations! {
        fn only_the_first_conflict_of_a_subgraph_is_reported(api) {
            let result = api.compose_services(&[
                service("a", graphql!(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key"]
              )
              @link(url: "https://a.dev/foo/v1.0", import: ["@bar"])
              @link(url: "https://b.dev/foo/v1.0", import: ["@bar"])

            directive @bar on FIELD_DEFINITION
            type Query {
              a: String
            }
          "#)),
            ]);

            assert_composition_failure(&result);
            assert_errors_equal(
                result.errors(),
                &[ErrorMatcher::new()
                    .message(r#"[a] Cannot link feature https://b.dev/foo as "foo" since another feature "https://a.dev/foo" already uses that alias. Please rename the feature to avoid conflicts via "as"."#)
                    .code("INVALID_LINK_DIRECTIVE_USAGE")],
            );
        }

        fn conflicts_are_reported_in_the_order_of_the_link_directives(api) {
            let result = api.compose_services(&[
                service("a", graphql!(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key"]
              )
              @link(url: "https://a.dev/aspec/v1.0", import: ["@bar"])
              @link(url: "https://b.dev/bspec/v1.0", import: ["@bar"])
              @link(url: "https://c.dev/foo/v1.0")
              @link(url: "https://d.dev/foo/v1.0")

            directive @bar on FIELD_DEFINITION
            type Query {
              a: String
            }
          "#)),
            ]);

            assert_composition_failure(&result);
            assert_errors_equal(
                result.errors(),
                &[ErrorMatcher::new()
                    .message(r#"[a] Cannot import "@bar" from feature "https://b.dev/bspec" since it was previously imported from feature "https://a.dev/aspec". Please rename the import to avoid conflicts via "as"."#)
                    .code("INVALID_LINK_DIRECTIVE_USAGE")],
            );
        }

        fn every_subgraph_reports_its_own_conflict(api) {
            let result = api.compose_services(&[
                service("b", graphql!(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key"]
              )
              @link(url: "https://a.dev/foo/v1.0")
              @link(url: "https://b.dev/foo/v1.0")

            type Query {
              b: String
            }
          "#)),
                service("a", graphql!(r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@key"]
              )
              @link(url: "https://a.dev/aspec/v1.0", import: ["@bar"])
              @link(url: "https://b.dev/bspec/v1.0", import: ["@bar"])

            directive @bar on FIELD_DEFINITION
            type Query {
              a: String
            }
          "#)),
            ]);

            assert_composition_failure(&result);
            assert_eq!(result.errors().expect("errors").len(), 2);
            assert_errors_contain(
                result.errors(),
                &[ErrorMatcher::new()
                    .message(r#"[b] Cannot link feature https://b.dev/foo as "foo" since another feature "https://a.dev/foo" already uses that alias. Please rename the feature to avoid conflicts via "as"."#)
                    .code("INVALID_LINK_DIRECTIVE_USAGE")],
            );
            assert_errors_contain(
                result.errors(),
                &[ErrorMatcher::new()
                    .message(r#"[a] Cannot import "@bar" from feature "https://b.dev/bspec" since it was previously imported from feature "https://a.dev/aspec". Please rename the import to avoid conflicts via "as"."#)
                    .code("INVALID_LINK_DIRECTIVE_USAGE")],
            );
        }
    }
}
