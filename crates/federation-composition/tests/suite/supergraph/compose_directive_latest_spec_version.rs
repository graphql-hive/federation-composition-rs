//! Port of `__tests__/supergraph/compose-directive-latest-spec-version.spec.ts`.

use crate::shared::*;

/// `expect(result.supergraphSdl).toContain(substring)`; `undefined` fails, as in vitest.
#[track_caller]
fn assert_supergraph_contains(result: &CompositionResult, substring: &str) {
    let sdl = result.supergraph_sdl().expect("supergraphSdl is undefined");
    assert!(
        sdl.contains(substring),
        "expected supergraphSdl to contain:\n{substring}\nsupergraphSdl:\n{sdl}"
    );
}

test_implementations! {
    fn subgraphs_on_the_latest_spec_version_do_not_all_need_to_define_every_composed_directive(api) {
        let result = api.compose_services(&[
            service("a", graphql!(r#"
          extend schema
            @link(
              url: "https://specs.apollo.dev/federation/v2.3"
              import: ["@key", "@composeDirective"]
            )
            @link(
              url: "https://myspecs.dev/myspec/v1.0"
              import: ["@foo", "@bar"]
            )
            @composeDirective(name: "@foo")
            @composeDirective(name: "@bar")

          directive @foo(name: String!) on FIELD_DEFINITION | OBJECT
          directive @bar on FIELD_DEFINITION

          type Query {
            a: String @foo(name: "a") @bar
          }
        "#)),
            service("b", graphql!(r#"
          extend schema
            @link(
              url: "https://specs.apollo.dev/federation/v2.3"
              import: ["@key", "@composeDirective"]
            )
            @link(url: "https://myspecs.dev/myspec/v1.0", import: ["@foo"])
            @composeDirective(name: "@foo")

          directive @foo(name: String!) on FIELD_DEFINITION | OBJECT

          type Query {
            b: String @foo(name: "b")
          }
        "#)),
        ]);

        assert_composition_success(&result);

        to_contain_graphql(result.supergraph_sdl(), r#"
      directive @foo(name: String!) on FIELD_DEFINITION | OBJECT
    "#);
        to_contain_graphql(result.supergraph_sdl(), r#"
      directive @bar on FIELD_DEFINITION
    "#);
        assert_supergraph_contains(
            &result,
            r#"@link(url: "https://myspecs.dev/myspec/v1.0", import: ["@foo", "@bar"])"#,
        );
        assert_supergraph_contains(&result, r#"@foo(name: "a") @bar"#);
        assert_supergraph_contains(&result, r#"@foo(name: "b")"#);
    }

    fn a_composed_directive_defined_in_only_one_of_several_subgraphs_on_the_latest_spec_version(api) {
        let result = api.compose_services(&[
            service("a", graphql!(r#"
          extend schema
            @link(
              url: "https://specs.apollo.dev/federation/v2.3"
              import: ["@key", "@composeDirective"]
            )
            @link(
              url: "https://myspecs.dev/myspec/v1.0"
              import: ["@foo", "@bar"]
            )
            @composeDirective(name: "@foo")
            @composeDirective(name: "@bar")

          directive @foo(name: String!) on FIELD_DEFINITION | OBJECT
          directive @bar on FIELD_DEFINITION

          type Query {
            a: String @foo(name: "a") @bar
          }
        "#)),
            service("b", graphql!(r#"
          extend schema
            @link(
              url: "https://specs.apollo.dev/federation/v2.3"
              import: ["@key", "@composeDirective"]
            )
            @link(url: "https://myspecs.dev/myspec/v1.0", import: ["@foo"])
            @composeDirective(name: "@foo")

          directive @foo(name: String!) on FIELD_DEFINITION | OBJECT

          type Query {
            b: String @foo(name: "b")
          }
        "#)),
            service("c", graphql!(r#"
          extend schema
            @link(
              url: "https://specs.apollo.dev/federation/v2.3"
              import: ["@key", "@composeDirective"]
            )
            @link(url: "https://myspecs.dev/myspec/v1.0", import: ["@foo"])
            @composeDirective(name: "@foo")

          directive @foo(name: String!) on FIELD_DEFINITION | OBJECT

          type Query {
            c: String @foo(name: "c")
          }
        "#)),
        ]);

        assert_composition_success(&result);

        to_contain_graphql(result.supergraph_sdl(), r#"
      directive @bar on FIELD_DEFINITION
    "#);
    }

    fn a_subgraph_on_the_latest_spec_version_may_define_a_directive_that_only_an_older_version_subgraph_composes(api) {
        let result = api.compose_services(&[
            service("a", graphql!(r#"
          extend schema
            @link(
              url: "https://specs.apollo.dev/federation/v2.3"
              import: ["@key", "@composeDirective"]
            )
            @link(
              url: "https://myspecs.dev/myspec/v1.1"
              import: ["@foo", "@bar"]
            )
            @composeDirective(name: "@foo")

          directive @foo(name: String!) on FIELD_DEFINITION | OBJECT
          directive @bar on FIELD_DEFINITION

          type Query {
            a: String @foo(name: "a")
          }
        "#)),
            service("b", graphql!(r#"
          extend schema
            @link(
              url: "https://specs.apollo.dev/federation/v2.3"
              import: ["@key", "@composeDirective"]
            )
            @link(
              url: "https://myspecs.dev/myspec/v1.0"
              import: ["@foo", "@bar"]
            )
            @composeDirective(name: "@foo")
            @composeDirective(name: "@bar")

          directive @foo(name: String!) on FIELD_DEFINITION | OBJECT
          directive @bar on FIELD_DEFINITION

          type Query {
            b: String @foo(name: "b") @bar
          }
        "#)),
        ]);

        assert_composition_success(&result);

        assert_supergraph_contains(
            &result,
            r#"@link(url: "https://myspecs.dev/myspec/v1.1", import: ["@foo", "@bar"])"#,
        );
        to_contain_graphql(result.supergraph_sdl(), r#"
      directive @bar on FIELD_DEFINITION
    "#);
    }

    fn subgraphs_on_an_older_spec_version_do_not_need_to_define_directives_composed_by_the_latest_version(api) {
        let result = api.compose_services(&[
            service("a", graphql!(r#"
          extend schema
            @link(
              url: "https://specs.apollo.dev/federation/v2.3"
              import: ["@key", "@composeDirective"]
            )
            @link(
              url: "https://myspecs.dev/myspec/v1.1"
              import: ["@foo", "@bar"]
            )
            @composeDirective(name: "@foo")
            @composeDirective(name: "@bar")

          directive @foo(name: String!) on FIELD_DEFINITION | OBJECT
          directive @bar on FIELD_DEFINITION

          type Query {
            a: String @foo(name: "a") @bar
          }
        "#)),
            service("b", graphql!(r#"
          extend schema
            @link(
              url: "https://specs.apollo.dev/federation/v2.3"
              import: ["@key", "@composeDirective"]
            )
            @link(url: "https://myspecs.dev/myspec/v1.0", import: ["@foo"])
            @composeDirective(name: "@foo")

          directive @foo(name: String!) on FIELD_DEFINITION | OBJECT

          type Query {
            b: String @foo(name: "b")
          }
        "#)),
        ]);

        assert_composition_success(&result);

        assert_supergraph_contains(
            &result,
            r#"@link(url: "https://myspecs.dev/myspec/v1.1", import: ["@foo", "@bar"])"#,
        );
    }

    fn error_when_no_subgraph_on_the_latest_spec_version_defines_a_composed_directive(api) {
        let result = api.compose_services(&[
            service("a", graphql!(r#"
          extend schema
            @link(
              url: "https://specs.apollo.dev/federation/v2.3"
              import: ["@key", "@composeDirective"]
            )
            @link(url: "https://myspecs.dev/myspec/v1.1", import: ["@foo"])
            @composeDirective(name: "@foo")

          directive @foo(name: String!) on FIELD_DEFINITION | OBJECT

          type Query {
            a: String @foo(name: "a")
          }
        "#)),
            service("b", graphql!(r#"
          extend schema
            @link(
              url: "https://specs.apollo.dev/federation/v2.3"
              import: ["@key", "@composeDirective"]
            )
            @link(
              url: "https://myspecs.dev/myspec/v1.0"
              import: ["@foo", "@bar"]
            )
            @composeDirective(name: "@foo")
            @composeDirective(name: "@bar")

          directive @foo(name: String!) on FIELD_DEFINITION | OBJECT
          directive @bar on FIELD_DEFINITION

          type Query {
            b: String @foo(name: "b") @bar
          }
        "#)),
        ]);

        assert_composition_failure(&result);
        assert_errors_equal(
            result.errors(),
            &[ErrorMatcher::new()
                .message(r#"Core feature "https://myspecs.dev/myspec/v1.1" in subgraph "a" does not have a directive definition for "@bar""#)
                .code("DIRECTIVE_COMPOSITION_ERROR")],
        );
    }

    fn error_lists_every_subgraph_on_the_latest_spec_version_when_none_defines_a_composed_directive(api) {
        let result = api.compose_services(&[
            service("z", graphql!(r#"
          extend schema
            @link(
              url: "https://specs.apollo.dev/federation/v2.3"
              import: ["@key", "@composeDirective"]
            )
            @link(url: "https://myspecs.dev/myspec/v1.1", import: ["@foo"])
            @composeDirective(name: "@foo")

          directive @foo(name: String!) on FIELD_DEFINITION | OBJECT

          type Query {
            z: String @foo(name: "z")
          }
        "#)),
            service("a", graphql!(r#"
          extend schema
            @link(
              url: "https://specs.apollo.dev/federation/v2.3"
              import: ["@key", "@composeDirective"]
            )
            @link(url: "https://myspecs.dev/myspec/v1.1", import: ["@foo"])
            @composeDirective(name: "@foo")

          directive @foo(name: String!) on FIELD_DEFINITION | OBJECT

          type Query {
            a: String @foo(name: "a")
          }
        "#)),
            service("b", graphql!(r#"
          extend schema
            @link(
              url: "https://specs.apollo.dev/federation/v2.3"
              import: ["@key", "@composeDirective"]
            )
            @link(
              url: "https://myspecs.dev/myspec/v1.0"
              import: ["@foo", "@bar"]
            )
            @composeDirective(name: "@foo")
            @composeDirective(name: "@bar")

          directive @foo(name: String!) on FIELD_DEFINITION | OBJECT
          directive @bar on FIELD_DEFINITION

          type Query {
            b: String @foo(name: "b") @bar
          }
        "#)),
        ]);

        assert_composition_failure(&result);
        assert_errors_equal(
            result.errors(),
            &[ErrorMatcher::new()
                .message(r#"Core feature "https://myspecs.dev/myspec/v1.1" in subgraphs "z" and "a" do not have a directive definition for "@bar""#)
                .code("DIRECTIVE_COMPOSITION_ERROR")],
        );
    }

    fn error_lists_every_subgraph_on_the_latest_spec_version_in_reverse_alphabetical_order(api) {
        let result = api.compose_services(&[
            service("m", graphql!(r#"
          extend schema
            @link(
              url: "https://specs.apollo.dev/federation/v2.3"
              import: ["@key", "@composeDirective"]
            )
            @link(url: "https://myspecs.dev/myspec/v1.1", import: ["@foo"])
            @composeDirective(name: "@foo")

          directive @foo(name: String!) on FIELD_DEFINITION | OBJECT

          type Query {
            m: String @foo(name: "m")
          }
        "#)),
            service("z", graphql!(r#"
          extend schema
            @link(
              url: "https://specs.apollo.dev/federation/v2.3"
              import: ["@key", "@composeDirective"]
            )
            @link(url: "https://myspecs.dev/myspec/v1.1", import: ["@foo"])
            @composeDirective(name: "@foo")

          directive @foo(name: String!) on FIELD_DEFINITION | OBJECT

          type Query {
            z: String @foo(name: "z")
          }
        "#)),
            service("a", graphql!(r#"
          extend schema
            @link(
              url: "https://specs.apollo.dev/federation/v2.3"
              import: ["@key", "@composeDirective"]
            )
            @link(url: "https://myspecs.dev/myspec/v1.1", import: ["@foo"])
            @composeDirective(name: "@foo")

          directive @foo(name: String!) on FIELD_DEFINITION | OBJECT

          type Query {
            a: String @foo(name: "a")
          }
        "#)),
            service("b", graphql!(r#"
          extend schema
            @link(
              url: "https://specs.apollo.dev/federation/v2.3"
              import: ["@key", "@composeDirective"]
            )
            @link(
              url: "https://myspecs.dev/myspec/v1.0"
              import: ["@foo", "@bar"]
            )
            @composeDirective(name: "@foo")
            @composeDirective(name: "@bar")

          directive @foo(name: String!) on FIELD_DEFINITION | OBJECT
          directive @bar on FIELD_DEFINITION

          type Query {
            b: String @foo(name: "b") @bar
          }
        "#)),
        ]);

        assert_composition_failure(&result);
        assert_errors_equal(
            result.errors(),
            &[ErrorMatcher::new()
                .message(r#"Core feature "https://myspecs.dev/myspec/v1.1" in subgraphs "z", "m" and "a" do not have a directive definition for "@bar""#)
                .code("DIRECTIVE_COMPOSITION_ERROR")],
        );
    }

    fn error_when_a_subgraph_composes_a_directive_it_does_not_define(api) {
        let result = api.compose_services(&[
            service("a", graphql!(r#"
          extend schema
            @link(
              url: "https://specs.apollo.dev/federation/v2.3"
              import: ["@key", "@composeDirective"]
            )
            @link(
              url: "https://myspecs.dev/myspec/v1.0"
              import: ["@foo", "@bar"]
            )
            @composeDirective(name: "@foo")
            @composeDirective(name: "@bar")

          directive @foo(name: String!) on FIELD_DEFINITION | OBJECT

          type Query {
            a: String @foo(name: "a")
          }
        "#)),
            service("b", graphql!(r#"
          extend schema
            @link(
              url: "https://specs.apollo.dev/federation/v2.3"
              import: ["@key", "@composeDirective"]
            )
            @link(url: "https://myspecs.dev/myspec/v1.0", import: ["@foo"])
            @composeDirective(name: "@foo")

          directive @foo(name: String!) on FIELD_DEFINITION | OBJECT

          type Query {
            b: String @foo(name: "b")
          }
        "#)),
        ]);

        assert_composition_failure(&result);
        assert_errors_contain(
            result.errors(),
            &[ErrorMatcher::new()
                .message_containing(r#"Could not find matching directive definition for argument to @composeDirective "@bar" in subgraph "a"."#)
                .code("DIRECTIVE_COMPOSITION_ERROR")],
        );
    }

    fn only_the_major_version_mismatch_is_reported_when_a_feature_is_linked_with_different_major_versions(api) {
        let result = api.compose_services(&[
            service("a", graphql!(r#"
          extend schema
            @link(
              url: "https://specs.apollo.dev/federation/v2.3"
              import: ["@key", "@composeDirective"]
            )
            @link(url: "https://myspecs.dev/casing/v1.1", import: ["@lowercase"])
            @composeDirective(name: "@lowercase")

          directive @lowercase on FIELD_DEFINITION

          type Query {
            a: String @lowercase
          }
        "#)),
            service("b", graphql!(r#"
          extend schema
            @link(
              url: "https://specs.apollo.dev/federation/v2.3"
              import: ["@key", "@composeDirective"]
            )
            @link(url: "https://myspecs.dev/casing/v2.3", import: ["@uppercase"])
            @composeDirective(name: "@uppercase")

          directive @uppercase on FIELD_DEFINITION

          type Query {
            b: String @uppercase
          }
        "#)),
        ]);

        assert_composition_failure(&result);
        assert_errors_equal(
            result.errors(),
            &[ErrorMatcher::new()
                .message(r#"Core feature "https://myspecs.dev/casing" requested to be merged has major version mismatch across subgraphs"#)
                .code("DIRECTIVE_COMPOSITION_ERROR")],
        );
    }
}
