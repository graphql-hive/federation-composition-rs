//! Port of `__tests__/contracts/compose-schema-contract.spec.ts`.

use crate::shared::*;

use hive_federation_composition::__internal::contracts::schema_contract::compose_schema_contract;
use hive_federation_composition::ComposeSchemaContractOptions;

// TS: the spec file's top-level `describe` block has the file's name.
#[allow(clippy::module_inception)]
mod compose_schema_contract {
    use super::*;

    #[test]
    fn can_compose_a_schema_contract() {
        // `include: new Set("a")` is the set of the characters of "a".
        let result = compose_schema_contract(
            vec![
                service(
                    "a",
                    parse(
                        r#"
            type Query {
              a: String @tag(name: "a")
            }
          "#,
                    )
                    .unwrap(),
                ),
                service(
                    "b",
                    parse(
                        r#"
            type Query {
              b: String @tag(name: "b")
            }
          "#,
                    )
                    .unwrap(),
                ),
            ],
            &contract_filter(&["a"], &[]),
            true,
            None,
        )
        .unwrap();

        assert_eq!(result.errors(), None);
        to_match_inline_snapshot(
            result.supergraph_sdl(),
            r#"
      "schema @link(url: "https://specs.apollo.dev/link/v1.0") @link(url: "https://specs.apollo.dev/join/v0.3", for: EXECUTION) @link(url: "https://specs.apollo.dev/inaccessible/v0.2", for: SECURITY) {
        query: Query
      }

      directive @join__enumValue(graph: join__Graph!) repeatable on ENUM_VALUE

      directive @join__graph(name: String!, url: String!) on ENUM_VALUE

      directive @join__field(
        graph: join__Graph
        requires: join__FieldSet
        provides: join__FieldSet
        type: String
        external: Boolean
        override: String
        usedOverridden: Boolean
      ) repeatable on FIELD_DEFINITION | INPUT_FIELD_DEFINITION

      directive @join__implements(graph: join__Graph!, interface: String!) repeatable on OBJECT | INTERFACE

      directive @join__type(
        graph: join__Graph!
        key: join__FieldSet
        extension: Boolean! = false
        resolvable: Boolean! = true
        isInterfaceObject: Boolean! = false
      ) repeatable on OBJECT | INTERFACE | UNION | ENUM | INPUT_OBJECT | SCALAR

      directive @join__unionMember(graph: join__Graph!, member: String!) repeatable on UNION

      scalar join__FieldSet

      directive @link(url: String, as: String, for: link__Purpose, import: [link__Import]) repeatable on SCHEMA

      scalar link__Import

      enum link__Purpose {
        """
        `SECURITY` features provide metadata necessary to securely resolve fields.
        """
        SECURITY
        """
        `EXECUTION` features provide metadata necessary for operation execution.
        """
        EXECUTION
      }

      directive @inaccessible on FIELD_DEFINITION | OBJECT | INTERFACE | UNION | ENUM | ENUM_VALUE | SCALAR | INPUT_OBJECT | INPUT_FIELD_DEFINITION | ARGUMENT_DEFINITION

      enum join__Graph {
        A @join__graph(name: "a", url: "")
        B @join__graph(name: "b", url: "")
      }

      type Query @join__type(graph: A) @join__type(graph: B) {
        a: String @join__field(graph: A)
        b: String @join__field(graph: B) @inaccessible
      }"
    "#,
        );
        to_match_inline_snapshot(
            result.public_sdl(),
            r#"
      "type Query {
        a: String
      }"
    "#,
        );
    }

    #[test]
    fn keeps_types_referenced_by_composed_directives_when_removing_unreachable_types() {
        let result = compose_schema_contract(
            vec![service_with_url(
                "products",
                "https://products.example.com/graphql",
                parse(
                    r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.5"
                import: ["@key", "@tag", "@composeDirective"]
              )
              @link(url: "https://myspecs.dev/meta/v1.0", import: ["@meta"])
              @composeDirective(name: "@meta")

            directive @meta(options: MetaOptions) repeatable on FIELD_DEFINITION

            scalar MetaOptions

            type Product @key(fields: "id") {
              id: ID!
              name: String @meta(options: {}) @tag(name: "internal")
              secret: String @tag(name: "internal")
            }

            type Query {
              product: Product
            }
          "#,
                )
                .unwrap(),
            )],
            &contract_filter(&[], &["internal"]),
            true,
            None,
        )
        .unwrap();

        assert_eq!(result.errors(), None);
        assert!(result
            .public_sdl()
            .unwrap()
            .contains("directive @meta(options: MetaOptions) repeatable on FIELD_DEFINITION"));
        assert!(result.public_sdl().unwrap().contains("scalar MetaOptions"));
    }

    #[test]
    fn contract_mutation_type_is_not_part_of_the_public_schema_if_all_fields_are_excluded() {
        let sdl = r#"
      schema
        @link(
          url: "https://specs.apollo.dev/federation/v2.3"
          import: ["@tag"]
        ) {
        query: Query
        mutation: Mutation
      }

      type Query {
        field1: String!
      }

      type Mutation {
        field1: ID! @tag(name: "exclude")
      }
    "#;

        let sdl2 = r#"
      schema
        @link(
          url: "https://specs.apollo.dev/federation/v2.3"
          import: ["@tag"]
        ) {
        query: Query
        mutation: Mutation
      }

      type Query {
        field2: String!
      }

      type Mutation {
        field2: ID! @tag(name: "exclude")
      }
    "#;

        let result = compose_schema_contract(
            vec![
                service_with_url("FOO_GRAPHQL", "https://lol.de", parse(sdl).unwrap()),
                service_with_url("FOO2_GRAPHQL", "https://trolol.de", parse(sdl2).unwrap()),
            ],
            &contract_filter(&[], &["exclude"]),
            true,
            None,
        )
        .unwrap();

        assert_eq!(result.errors(), None);
        to_match_inline_snapshot(
            result.public_sdl(),
            r#"
      "type Query {
        field1: String!
        field2: String!
      }"
    "#,
        );
        to_match_inline_snapshot(
            result.supergraph_sdl(),
            r#"
      "schema @link(url: "https://specs.apollo.dev/link/v1.0") @link(url: "https://specs.apollo.dev/join/v0.3", for: EXECUTION) @link(url: "https://specs.apollo.dev/inaccessible/v0.2", for: SECURITY) {
        query: Query
        mutation: Mutation
      }

      directive @join__enumValue(graph: join__Graph!) repeatable on ENUM_VALUE

      directive @join__graph(name: String!, url: String!) on ENUM_VALUE

      directive @join__field(
        graph: join__Graph
        requires: join__FieldSet
        provides: join__FieldSet
        type: String
        external: Boolean
        override: String
        usedOverridden: Boolean
      ) repeatable on FIELD_DEFINITION | INPUT_FIELD_DEFINITION

      directive @join__implements(graph: join__Graph!, interface: String!) repeatable on OBJECT | INTERFACE

      directive @join__type(
        graph: join__Graph!
        key: join__FieldSet
        extension: Boolean! = false
        resolvable: Boolean! = true
        isInterfaceObject: Boolean! = false
      ) repeatable on OBJECT | INTERFACE | UNION | ENUM | INPUT_OBJECT | SCALAR

      directive @join__unionMember(graph: join__Graph!, member: String!) repeatable on UNION

      scalar join__FieldSet

      directive @link(url: String, as: String, for: link__Purpose, import: [link__Import]) repeatable on SCHEMA

      scalar link__Import

      enum link__Purpose {
        """
        `SECURITY` features provide metadata necessary to securely resolve fields.
        """
        SECURITY
        """
        `EXECUTION` features provide metadata necessary for operation execution.
        """
        EXECUTION
      }

      directive @inaccessible on FIELD_DEFINITION | OBJECT | INTERFACE | UNION | ENUM | ENUM_VALUE | SCALAR | INPUT_OBJECT | INPUT_FIELD_DEFINITION | ARGUMENT_DEFINITION

      enum join__Graph {
        FOO_GRAPHQL @join__graph(name: "FOO_GRAPHQL", url: "https://lol.de")
        FOO2_GRAPHQL @join__graph(name: "FOO2_GRAPHQL", url: "https://trolol.de")
      }

      type Query @join__type(graph: FOO_GRAPHQL) @join__type(graph: FOO2_GRAPHQL) {
        field1: String! @join__field(graph: FOO_GRAPHQL)
        field2: String! @join__field(graph: FOO2_GRAPHQL)
      }

      type Mutation @join__type(graph: FOO_GRAPHQL) @join__type(graph: FOO2_GRAPHQL) @inaccessible {
        field1: ID! @join__field(graph: FOO_GRAPHQL) @inaccessible
        field2: ID! @join__field(graph: FOO2_GRAPHQL) @inaccessible
      }"
    "#,
        );
    }

    #[test]
    fn contract_mutation_type_is_part_of_the_public_schema_if_not_all_fields_are_excluded() {
        let sdl = r#"
      schema
        @link(
          url: "https://specs.apollo.dev/federation/v2.3"
          import: ["@tag"]
        ) {
        query: Query
        mutation: Mutation
      }

      type Query {
        field1: String!
      }

      type Mutation {
        field1: ID! @tag(name: "exclude")
      }
    "#;

        let sdl2 = r#"
      schema
        @link(
          url: "https://specs.apollo.dev/federation/v2.3"
          import: ["@tag"]
        ) {
        query: Query
        mutation: Mutation
      }

      type Query {
        field2: String!
      }

      type Mutation {
        field2: ID!
      }
    "#;

        let result = compose_schema_contract(
            vec![
                service_with_url("FOO_GRAPHQL", "https://lol.de", parse(sdl).unwrap()),
                service_with_url("FOO2_GRAPHQL", "https://trolol.de", parse(sdl2).unwrap()),
            ],
            &contract_filter(&[], &["exclude"]),
            true,
            None,
        )
        .unwrap();

        assert_eq!(result.errors(), None);
        to_match_inline_snapshot(
            result.public_sdl(),
            r#"
      "type Query {
        field1: String!
        field2: String!
      }

      type Mutation {
        field2: ID!
      }"
    "#,
        );
        to_match_inline_snapshot(
            result.supergraph_sdl(),
            r#"
      "schema @link(url: "https://specs.apollo.dev/link/v1.0") @link(url: "https://specs.apollo.dev/join/v0.3", for: EXECUTION) @link(url: "https://specs.apollo.dev/inaccessible/v0.2", for: SECURITY) {
        query: Query
        mutation: Mutation
      }

      directive @join__enumValue(graph: join__Graph!) repeatable on ENUM_VALUE

      directive @join__graph(name: String!, url: String!) on ENUM_VALUE

      directive @join__field(
        graph: join__Graph
        requires: join__FieldSet
        provides: join__FieldSet
        type: String
        external: Boolean
        override: String
        usedOverridden: Boolean
      ) repeatable on FIELD_DEFINITION | INPUT_FIELD_DEFINITION

      directive @join__implements(graph: join__Graph!, interface: String!) repeatable on OBJECT | INTERFACE

      directive @join__type(
        graph: join__Graph!
        key: join__FieldSet
        extension: Boolean! = false
        resolvable: Boolean! = true
        isInterfaceObject: Boolean! = false
      ) repeatable on OBJECT | INTERFACE | UNION | ENUM | INPUT_OBJECT | SCALAR

      directive @join__unionMember(graph: join__Graph!, member: String!) repeatable on UNION

      scalar join__FieldSet

      directive @link(url: String, as: String, for: link__Purpose, import: [link__Import]) repeatable on SCHEMA

      scalar link__Import

      enum link__Purpose {
        """
        `SECURITY` features provide metadata necessary to securely resolve fields.
        """
        SECURITY
        """
        `EXECUTION` features provide metadata necessary for operation execution.
        """
        EXECUTION
      }

      directive @inaccessible on FIELD_DEFINITION | OBJECT | INTERFACE | UNION | ENUM | ENUM_VALUE | SCALAR | INPUT_OBJECT | INPUT_FIELD_DEFINITION | ARGUMENT_DEFINITION

      enum join__Graph {
        FOO_GRAPHQL @join__graph(name: "FOO_GRAPHQL", url: "https://lol.de")
        FOO2_GRAPHQL @join__graph(name: "FOO2_GRAPHQL", url: "https://trolol.de")
      }

      type Query @join__type(graph: FOO_GRAPHQL) @join__type(graph: FOO2_GRAPHQL) {
        field1: String! @join__field(graph: FOO_GRAPHQL)
        field2: String! @join__field(graph: FOO2_GRAPHQL)
      }

      type Mutation @join__type(graph: FOO_GRAPHQL) @join__type(graph: FOO2_GRAPHQL) {
        field1: ID! @join__field(graph: FOO_GRAPHQL) @inaccessible
        field2: ID! @join__field(graph: FOO2_GRAPHQL)
      }"
    "#,
        );
    }

    #[test]
    fn contract_mutation_type_is_not_part_of_the_public_schema_if_no_fields_are_included() {
        let sdl = r#"
      schema
        @link(
          url: "https://specs.apollo.dev/federation/v2.3"
          import: ["@tag"]
        ) {
        query: Query
        mutation: Mutation
      }

      type Query {
        field1: String! @tag(name: "include")
      }

      type Mutation {
        field1: ID!
      }
    "#;

        let sdl2 = r#"
      schema
        @link(
          url: "https://specs.apollo.dev/federation/v2.3"
          import: ["@tag"]
        ) {
        query: Query
        mutation: Mutation
      }

      type Query {
        field2: String! @tag(name: "include")
      }

      type Mutation {
        field2: ID!
      }
    "#;

        let result = compose_schema_contract(
            vec![
                service_with_url("FOO_GRAPHQL", "https://lol.de", parse(sdl).unwrap()),
                service_with_url("FOO2_GRAPHQL", "https://trolol.de", parse(sdl2).unwrap()),
            ],
            &contract_filter(&["include"], &[]),
            true,
            None,
        )
        .unwrap();

        assert_eq!(result.errors(), None);
        to_match_inline_snapshot(
            result.public_sdl(),
            r#"
      "type Query {
        field1: String!
        field2: String!
      }"
    "#,
        );
        to_match_inline_snapshot(
            result.supergraph_sdl(),
            r#"
      "schema @link(url: "https://specs.apollo.dev/link/v1.0") @link(url: "https://specs.apollo.dev/join/v0.3", for: EXECUTION) @link(url: "https://specs.apollo.dev/inaccessible/v0.2", for: SECURITY) {
        query: Query
        mutation: Mutation
      }

      directive @join__enumValue(graph: join__Graph!) repeatable on ENUM_VALUE

      directive @join__graph(name: String!, url: String!) on ENUM_VALUE

      directive @join__field(
        graph: join__Graph
        requires: join__FieldSet
        provides: join__FieldSet
        type: String
        external: Boolean
        override: String
        usedOverridden: Boolean
      ) repeatable on FIELD_DEFINITION | INPUT_FIELD_DEFINITION

      directive @join__implements(graph: join__Graph!, interface: String!) repeatable on OBJECT | INTERFACE

      directive @join__type(
        graph: join__Graph!
        key: join__FieldSet
        extension: Boolean! = false
        resolvable: Boolean! = true
        isInterfaceObject: Boolean! = false
      ) repeatable on OBJECT | INTERFACE | UNION | ENUM | INPUT_OBJECT | SCALAR

      directive @join__unionMember(graph: join__Graph!, member: String!) repeatable on UNION

      scalar join__FieldSet

      directive @link(url: String, as: String, for: link__Purpose, import: [link__Import]) repeatable on SCHEMA

      scalar link__Import

      enum link__Purpose {
        """
        `SECURITY` features provide metadata necessary to securely resolve fields.
        """
        SECURITY
        """
        `EXECUTION` features provide metadata necessary for operation execution.
        """
        EXECUTION
      }

      directive @inaccessible on FIELD_DEFINITION | OBJECT | INTERFACE | UNION | ENUM | ENUM_VALUE | SCALAR | INPUT_OBJECT | INPUT_FIELD_DEFINITION | ARGUMENT_DEFINITION

      enum join__Graph {
        FOO_GRAPHQL @join__graph(name: "FOO_GRAPHQL", url: "https://lol.de")
        FOO2_GRAPHQL @join__graph(name: "FOO2_GRAPHQL", url: "https://trolol.de")
      }

      type Query @join__type(graph: FOO_GRAPHQL) @join__type(graph: FOO2_GRAPHQL) {
        field1: String! @join__field(graph: FOO_GRAPHQL)
        field2: String! @join__field(graph: FOO2_GRAPHQL)
      }

      type Mutation @join__type(graph: FOO_GRAPHQL) @join__type(graph: FOO2_GRAPHQL) @inaccessible {
        field1: ID! @join__field(graph: FOO_GRAPHQL) @inaccessible
        field2: ID! @join__field(graph: FOO2_GRAPHQL) @inaccessible
      }"
    "#,
        );
    }

    #[test]
    fn contract_mutation_type_is_part_of_the_public_schema_if_at_least_one_field_is_included() {
        let sdl = r#"
      schema
        @link(
          url: "https://specs.apollo.dev/federation/v2.3"
          import: ["@tag"]
        ) {
        query: Query
        mutation: Mutation
      }

      type Query {
        field1: String! @tag(name: "include")
      }

      type Mutation {
        field1: ID!
      }
    "#;

        let sdl2 = r#"
      schema
        @link(
          url: "https://specs.apollo.dev/federation/v2.3"
          import: ["@tag"]
        ) {
        query: Query
        mutation: Mutation
      }

      type Query {
        field2: String! @tag(name: "include")
      }

      type Mutation {
        field2: ID! @tag(name: "include")
      }
    "#;

        let result = compose_schema_contract(
            vec![
                service_with_url("FOO_GRAPHQL", "https://lol.de", parse(sdl).unwrap()),
                service_with_url("FOO2_GRAPHQL", "https://trolol.de", parse(sdl2).unwrap()),
            ],
            &contract_filter(&["include"], &[]),
            true,
            None,
        )
        .unwrap();

        assert_eq!(result.errors(), None);
        to_match_inline_snapshot(
            result.public_sdl(),
            r#"
      "type Query {
        field1: String!
        field2: String!
      }

      type Mutation {
        field2: ID!
      }"
    "#,
        );
        to_match_inline_snapshot(
            result.supergraph_sdl(),
            r#"
      "schema @link(url: "https://specs.apollo.dev/link/v1.0") @link(url: "https://specs.apollo.dev/join/v0.3", for: EXECUTION) @link(url: "https://specs.apollo.dev/inaccessible/v0.2", for: SECURITY) {
        query: Query
        mutation: Mutation
      }

      directive @join__enumValue(graph: join__Graph!) repeatable on ENUM_VALUE

      directive @join__graph(name: String!, url: String!) on ENUM_VALUE

      directive @join__field(
        graph: join__Graph
        requires: join__FieldSet
        provides: join__FieldSet
        type: String
        external: Boolean
        override: String
        usedOverridden: Boolean
      ) repeatable on FIELD_DEFINITION | INPUT_FIELD_DEFINITION

      directive @join__implements(graph: join__Graph!, interface: String!) repeatable on OBJECT | INTERFACE

      directive @join__type(
        graph: join__Graph!
        key: join__FieldSet
        extension: Boolean! = false
        resolvable: Boolean! = true
        isInterfaceObject: Boolean! = false
      ) repeatable on OBJECT | INTERFACE | UNION | ENUM | INPUT_OBJECT | SCALAR

      directive @join__unionMember(graph: join__Graph!, member: String!) repeatable on UNION

      scalar join__FieldSet

      directive @link(url: String, as: String, for: link__Purpose, import: [link__Import]) repeatable on SCHEMA

      scalar link__Import

      enum link__Purpose {
        """
        `SECURITY` features provide metadata necessary to securely resolve fields.
        """
        SECURITY
        """
        `EXECUTION` features provide metadata necessary for operation execution.
        """
        EXECUTION
      }

      directive @inaccessible on FIELD_DEFINITION | OBJECT | INTERFACE | UNION | ENUM | ENUM_VALUE | SCALAR | INPUT_OBJECT | INPUT_FIELD_DEFINITION | ARGUMENT_DEFINITION

      enum join__Graph {
        FOO_GRAPHQL @join__graph(name: "FOO_GRAPHQL", url: "https://lol.de")
        FOO2_GRAPHQL @join__graph(name: "FOO2_GRAPHQL", url: "https://trolol.de")
      }

      type Query @join__type(graph: FOO_GRAPHQL) @join__type(graph: FOO2_GRAPHQL) {
        field1: String! @join__field(graph: FOO_GRAPHQL)
        field2: String! @join__field(graph: FOO2_GRAPHQL)
      }

      type Mutation @join__type(graph: FOO_GRAPHQL) @join__type(graph: FOO2_GRAPHQL) {
        field1: ID! @join__field(graph: FOO_GRAPHQL) @inaccessible
        field2: ID! @join__field(graph: FOO2_GRAPHQL)
      }"
    "#,
        );
    }

    #[test]
    fn contract_scalar_is_inaccessible_despite_being_included_in_at_least_one_subraph() {
        let sdl2 = r#"
      schema
        @link(
          url: "https://specs.apollo.dev/federation/v2.3"
          import: ["@tag"]
        ) {
        query: Query
      }

      type Query {
        field1: Foo!
      }

      type Foo {
        field: Brr @tag(name: "include")
      }

      scalar Brr @tag(name: "include")
    "#;

        let sdl = r#"
      schema
        @link(
          url: "https://specs.apollo.dev/federation/v2.3"
          import: ["@tag"]
        ) {
        query: Query
      }

      type Query {
        c: Int @tag(name: "include")
      }

      scalar Brr
    "#;

        let result = compose_schema_contract(
            vec![
                service_with_url("FOO_GRAPHQL", "https://lol.de", parse(sdl).unwrap()),
                service_with_url("FOO2_GRAPHQL", "https://trolol.de", parse(sdl2).unwrap()),
            ],
            &contract_filter(&["include"], &[]),
            false,
            None,
        )
        .unwrap();

        assert_eq!(result.errors(), None);
        to_match_inline_snapshot(
            result.public_sdl(),
            r#"
      "scalar Brr

      type Query {
        c: Int
      }

      type Foo {
        field: Brr
      }"
    "#,
        );
        to_match_inline_snapshot(
            result.supergraph_sdl(),
            r#"
      "schema @link(url: "https://specs.apollo.dev/link/v1.0") @link(url: "https://specs.apollo.dev/join/v0.3", for: EXECUTION) @link(url: "https://specs.apollo.dev/inaccessible/v0.2", for: SECURITY) {
        query: Query
      }

      directive @join__enumValue(graph: join__Graph!) repeatable on ENUM_VALUE

      directive @join__graph(name: String!, url: String!) on ENUM_VALUE

      directive @join__field(
        graph: join__Graph
        requires: join__FieldSet
        provides: join__FieldSet
        type: String
        external: Boolean
        override: String
        usedOverridden: Boolean
      ) repeatable on FIELD_DEFINITION | INPUT_FIELD_DEFINITION

      directive @join__implements(graph: join__Graph!, interface: String!) repeatable on OBJECT | INTERFACE

      directive @join__type(
        graph: join__Graph!
        key: join__FieldSet
        extension: Boolean! = false
        resolvable: Boolean! = true
        isInterfaceObject: Boolean! = false
      ) repeatable on OBJECT | INTERFACE | UNION | ENUM | INPUT_OBJECT | SCALAR

      directive @join__unionMember(graph: join__Graph!, member: String!) repeatable on UNION

      scalar join__FieldSet

      directive @link(url: String, as: String, for: link__Purpose, import: [link__Import]) repeatable on SCHEMA

      scalar link__Import

      enum link__Purpose {
        """
        `SECURITY` features provide metadata necessary to securely resolve fields.
        """
        SECURITY
        """
        `EXECUTION` features provide metadata necessary for operation execution.
        """
        EXECUTION
      }

      directive @inaccessible on FIELD_DEFINITION | OBJECT | INTERFACE | UNION | ENUM | ENUM_VALUE | SCALAR | INPUT_OBJECT | INPUT_FIELD_DEFINITION | ARGUMENT_DEFINITION

      enum join__Graph {
        FOO_GRAPHQL @join__graph(name: "FOO_GRAPHQL", url: "https://lol.de")
        FOO2_GRAPHQL @join__graph(name: "FOO2_GRAPHQL", url: "https://trolol.de")
      }

      scalar Brr @join__type(graph: FOO_GRAPHQL) @join__type(graph: FOO2_GRAPHQL)

      type Query @join__type(graph: FOO_GRAPHQL) @join__type(graph: FOO2_GRAPHQL) {
        c: Int @join__field(graph: FOO_GRAPHQL)
        field1: Foo! @join__field(graph: FOO2_GRAPHQL) @inaccessible
      }

      type Foo @join__type(graph: FOO2_GRAPHQL) {
        field: Brr
      }"
    "#,
        );

        let line = result
            .supergraph_sdl()
            .and_then(|sdl| sdl.split('\n').find(|line| line.contains("scalar Brr")));
        assert_eq!(
            line,
            Some(r#"scalar Brr @join__type(graph: FOO_GRAPHQL) @join__type(graph: FOO2_GRAPHQL)"#),
        );
    }
    #[test]
    fn contract_required_arguments_of_an_included_field_are_included() {
        let result = compose_schema_contract(
            vec![service(
                "a",
                parse(
                    r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@tag"]
              )

            type Query {
              user(id: ID!): String @tag(name: "public")
            }
          "#,
                )
                .unwrap(),
            )],
            &contract_filter(&["public"], &[]),
            true,
            None,
        )
        .unwrap();

        assert_eq!(result.errors(), None);
        to_match_inline_snapshot(
            result.public_sdl(),
            r#"
      "type Query {
        user(id: ID!): String
      }"
    "#,
        );
    }

    #[test]
    fn contract_optional_arguments_of_an_included_field_are_included() {
        let result = compose_schema_contract(
            vec![service(
                "a",
                parse(
                    r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@tag"]
              )

            type Query {
              users(first: Int): [String] @tag(name: "public")
            }
          "#,
                )
                .unwrap(),
            )],
            &contract_filter(&["public"], &[]),
            true,
            None,
        )
        .unwrap();

        assert_eq!(result.errors(), None);
        to_match_inline_snapshot(
            result.public_sdl(),
            r#"
      "type Query {
        users(first: Int): [String]
      }"
    "#,
        );
    }

    #[test]
    fn contract_optional_argument_with_its_own_tag_that_is_not_included_is_hidden() {
        let result = compose_schema_contract(
            vec![service(
                "a",
                parse(
                    r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@tag"]
              )

            type Query {
              users(first: Int @tag(name: "internal"), after: String): [String]
                @tag(name: "public")
            }
          "#,
                )
                .unwrap(),
            )],
            &contract_filter(&["public"], &[]),
            true,
            None,
        )
        .unwrap();

        assert_eq!(result.errors(), None);
        to_match_inline_snapshot(
            result.public_sdl(),
            r#"
      "type Query {
        users(after: String): [String]
      }"
    "#,
        );
    }

    #[test]
    fn contract_untagged_argument_inherits_excluded_tag_of_its_field() {
        let result = compose_schema_contract(
            vec![service(
                "a",
                parse(
                    r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@tag"]
              )

            type Query {
              users(first: Int): [String] @tag(name: "internal")
              other: String
            }
          "#,
                )
                .unwrap(),
            )],
            &contract_filter(&[], &["internal"]),
            true,
            None,
        )
        .unwrap();

        assert_eq!(result.errors(), None);
        to_match_inline_snapshot(
            result.public_sdl(),
            r#"
      "type Query {
        other: String
      }"
    "#,
        );
    }

    #[test]
    fn contract_required_argument_with_a_tag_that_differs_from_the_field_tag_fails_composition() {
        let result = compose_schema_contract(
            vec![service(
                "a",
                parse(
                    r#"
            extend schema
              @link(
                url: "https://specs.apollo.dev/federation/v2.3"
                import: ["@tag"]
              )

            type Query {
              user(id: ID! @tag(name: "internal")): String @tag(name: "public")
            }
          "#,
                )
                .unwrap(),
            )],
            &contract_filter(&["public"], &[]),
            true,
            None,
        )
        .unwrap();

        to_match_inline_snapshot(
            result.errors(),
            r#"
      [
        [GraphQLError: Argument "Query.user(id:)" is @inaccessible but is a required argument of its field.],
      ]
    "#,
        );
    }
}

// TS: `describe("composeSchemaContract: errors introduced by the contract")`.
mod compose_schema_contract_errors_introduced_by_the_contract {
    use super::*;

    const LINK: &str = r#"
    extend schema
      @link(
        url: "https://specs.apollo.dev/federation/v2.3"
        import: ["@key", "@tag"]
      )
  "#;

    // These compose as a base graph but fail as a contract. They come from the
    // @inaccessible rules, which must keep running when satisfiability is skipped.

    /// `excluded type is still referenced by an included field`.
    const REFERENCED: &str = r#"
        type Query {
          a: A @tag(name: "public")
        }
        type A @tag(name: "internal") {
          id: ID!
        }
      "#;

    /// `required argument is excluded`.
    const REQUIRED: &str = r#"
        type Query {
          a(id: ID! @tag(name: "internal")): String @tag(name: "public")
        }
      "#;

    /// `every Query field is excluded`.
    const ONLY_CHILDREN: &str = r#"
        type Query {
          a: String @tag(name: "internal")
        }
      "#;

    /// The body of each `test`: `composeSchemaContract([{ name: "a", typeDefs: parse(link + sdl) }],
    /// excludeInternal, true, { skipSatisfiability })` reports `code`.
    fn check(sdl: &str, code: &str, skip_satisfiability: bool) {
        let result = compose_schema_contract(
            vec![service("a", parse(&format!("{LINK}{sdl}")).unwrap())],
            &contract_filter(&[], &["internal"]),
            true,
            Some(&ComposeSchemaContractOptions { skip_satisfiability }),
        )
        .unwrap();

        assert_errors_contain(result.errors(), &[ErrorMatcher::new().code(code)]);
    }

    // TS: `excluded type is still referenced by an included field (skipSatisfiability: false)`.
    #[test]
    fn excluded_type_is_still_referenced_by_an_included_field_skip_satisfiability_false() {
        check(REFERENCED, "REFERENCED_INACCESSIBLE", false);
    }

    // TS: `excluded type is still referenced by an included field (skipSatisfiability: true)`.
    #[test]
    fn excluded_type_is_still_referenced_by_an_included_field_skip_satisfiability_true() {
        check(REFERENCED, "REFERENCED_INACCESSIBLE", true);
    }

    // TS: `required argument is excluded (skipSatisfiability: false)`.
    #[test]
    fn required_argument_is_excluded_skip_satisfiability_false() {
        check(REQUIRED, "REQUIRED_INACCESSIBLE", false);
    }

    // TS: `required argument is excluded (skipSatisfiability: true)`.
    #[test]
    fn required_argument_is_excluded_skip_satisfiability_true() {
        check(REQUIRED, "REQUIRED_INACCESSIBLE", true);
    }

    // TS: `every Query field is excluded (skipSatisfiability: false)`.
    #[test]
    fn every_query_field_is_excluded_skip_satisfiability_false() {
        check(ONLY_CHILDREN, "ONLY_INACCESSIBLE_CHILDREN", false);
    }

    // TS: `every Query field is excluded (skipSatisfiability: true)`.
    #[test]
    fn every_query_field_is_excluded_skip_satisfiability_true() {
        check(ONLY_CHILDREN, "ONLY_INACCESSIBLE_CHILDREN", true);
    }
}

// TS: `describe("composeSchemaContract: skipSatisfiability")`.
mod compose_schema_contract_skip_satisfiability {
    use super::*;

    // An unsatisfiable graph: "feed" requires User.name, but cannot reach "users"
    // because the key includes a field "feed" only has as @external.
    fn services() -> Vec<ServiceDefinition> {
        vec![
            service(
                "users",
                parse(
                    r#"
        extend schema
          @link(
            url: "https://specs.apollo.dev/federation/v2.3"
            import: ["@key"]
          )

        type Query {
          users: [User]
        }

        type User @key(fields: "id name") {
          id: ID!
          name: String!
        }
      "#,
                )
                .unwrap(),
            ),
            service(
                "feed",
                parse(
                    r#"
        extend schema
          @link(
            url: "https://specs.apollo.dev/federation/v2.3"
            import: ["@key", "@external", "@requires"]
          )

        type Query {
          usersByIds(ids: [ID!]!): [User!]!
        }

        extend type User @key(fields: "id") {
          id: ID @external
          name: String! @external
          comments: [String] @requires(fields: "name")
        }
      "#,
                )
                .unwrap(),
            ),
        ]
    }

    #[test]
    fn runs_satisfiability_by_default() {
        let result = compose_schema_contract(services(), &contract_filter(&[], &[]), true, None).unwrap();

        assert_errors_contain(result.errors(), &[ErrorMatcher::new().code("SATISFIABILITY_ERROR")]);
    }

    #[test]
    fn skips_satisfiability_when_asked() {
        // Only safe when the base graph already passed composition.
        // This graph does not, which is how the test can see the check was skipped.
        let result = compose_schema_contract(
            services(),
            &contract_filter(&[], &[]),
            true,
            Some(&ComposeSchemaContractOptions {
                skip_satisfiability: true,
            }),
        )
        .unwrap();

        assert_eq!(result.errors(), None);
    }
}
