//! Hive's `@cacheControl` (`docs/cache-control.spec.md`). Not in upstream.

use hive_federation_composition::{compose_services, ServiceDefinition};

const FEDERATION: &str = r#"@link(url: "https://specs.apollo.dev/federation/v2.8", import: ["@key", "@shareable", "@interfaceObject", "@composeDirective"])"#;
const HIVE: &str =
    r#"@link(url: "https://specs.graphql-hive.com/cache/v0.1", import: ["@cacheControl", "CacheControlScope"])"#;
const SUPERGRAPH_LINK: &str = r#"@link(url: "https://specs.graphql-hive.com/cache/v0.1", for: EXECUTION)"#;

fn compose(subgraphs: &[(&str, &str)]) -> Result<String, Vec<String>> {
    let services: Vec<ServiceDefinition> = subgraphs
        .iter()
        .map(|(name, sdl)| ServiceDefinition {
            name: name.to_string(),
            sdl: sdl.to_string(),
            url: None,
        })
        .collect();
    let result = compose_services(&services).expect("composition does not throw");
    match result.supergraph_sdl() {
        Some(sdl) => Ok(sdl.to_string()),
        None => Err(result.errors().unwrap().iter().map(|e| e.message.clone()).collect()),
    }
}

/// A subgraph with the federation and cache links.
fn subgraph(sdl: &str) -> String {
    format!("extend schema {FEDERATION} {HIVE}\n{sdl}")
}

fn join(graphs: &str, args: &str) -> String {
    format!(r#"@join__directive(graphs: [{graphs}], name: "hive__cacheControl", args: {{{args}}})"#)
}

/// The printed lines of `sdl`, trimmed, for matching one definition's lines in order.
fn has_lines(sdl: &str, expected: &[&str]) -> bool {
    let lines: Vec<&str> = sdl.lines().map(str::trim).collect();
    lines.windows(expected.len()).any(|w| w == expected)
}

#[test]
fn spec_example_keeps_one_hint_per_subgraph() {
    let a = subgraph(
        r#"type Query { user: User }
        type User @key(fields: "id") @cacheControl(maxAge: 30) {
          id: ID!
          name: String @shareable
          email: String @cacheControl(scope: PRIVATE)
        }"#,
    );
    let b = subgraph(
        r#"type User @key(fields: "id") @cacheControl(maxAge: 30) {
          id: ID!
          name: String @shareable
          friends: [User] @cacheControl(inheritMaxAge: true)
        }"#,
    );
    let c = subgraph(
        r#"type User @key(fields: "id") @cacheControl(maxAge: 60, scope: PRIVATE) {
          id: ID!
          plan: Plan
        }
        type Plan { tier: String }"#,
    );
    let sdl = compose(&[("a", &a), ("b", &b), ("c", &c)]).unwrap();

    assert!(sdl.contains(SUPERGRAPH_LINK), "{sdl}");
    assert!(sdl.contains(r#"@link(url: "https://specs.apollo.dev/join/v0.5", for: EXECUTION)"#));
    assert!(sdl.contains("directive @join__directive(graphs: [join__Graph!], name: String!, args: join__DirectiveArguments) repeatable on SCHEMA | OBJECT | INTERFACE | FIELD_DEFINITION"));
    let user_type = format!(
        r#"@join__type(graph: C, key: "id") {} {} {{"#,
        join("A, B", "maxAge: 30"),
        join("C", "maxAge: 60, scope: PRIVATE")
    );
    assert!(sdl.replace('\n', " ").contains(&user_type), "{sdl}");
    assert!(
        sdl.contains(&format!(
            "email: String @join__field(graph: A) {}",
            join("A", "scope: PRIVATE")
        )),
        "{sdl}"
    );
    assert!(
        sdl.contains(&format!(
            "friends: [User] @join__field(graph: B) {}",
            join("B", "inheritMaxAge: true")
        )),
        "{sdl}"
    );
    assert!(sdl.contains("plan: Plan @join__field(graph: C)\n"), "{sdl}");

    // Nothing of the subgraphs' own `@cacheControl` reaches the supergraph.
    assert_eq!(sdl.matches("specs.graphql-hive.com/cache").count(), 1, "{sdl}");
    assert!(!sdl.contains("CacheControlScope"), "{sdl}");
    assert!(!sdl.contains("@cacheControl"), "{sdl}");
}

#[test]
fn supergraph_without_hints_is_unchanged() {
    let a = subgraph(r#"type Query { a: String }"#);
    let sdl = compose(&[("a", &a)]).unwrap();
    assert!(!sdl.contains("cacheControl"), "{sdl}");
    assert!(!sdl.contains("join__directive"), "{sdl}");

    // A hint without arguments says nothing, so it isn't a use either.
    let a = subgraph(r#"type Query { a: A @cacheControl } type A @cacheControl { id: ID }"#);
    let sdl = compose(&[("a", &a)]).unwrap();
    assert!(!sdl.contains("cacheControl"), "{sdl}");
}

#[test]
fn arguments_are_read_as_apollo_server_reads_them() {
    let a = subgraph(
        r#"type Query {
          a: A @cacheControl(maxAge: 10, inheritMaxAge: true)
          b: A @cacheControl(scope: PUBLIC, inheritMaxAge: false)
          c: A @cacheControl(maxAge: 0)
          d: A @cacheControl(inheritMaxAge: true, scope: PRIVATE)
        }
        type A @cacheControl(maxAge: 5, scope: PRIVATE) { id: ID }"#,
    );
    let sdl = compose(&[("a", &a)]).unwrap();
    // `inheritMaxAge: true` drops `maxAge`.
    assert!(
        sdl.contains(&format!("a: A {}", join("A", "inheritMaxAge: true"))),
        "{sdl}"
    );
    // `PUBLIC` is kept: a router needs to know it was written.
    assert!(sdl.contains(&format!("b: A {}", join("A", "scope: PUBLIC"))), "{sdl}");
    assert!(sdl.contains(&format!("c: A {}", join("A", "maxAge: 0"))), "{sdl}");
    // (Printed over several lines: it's long.)
    assert!(
        has_lines(
            &sdl,
            &[
                "d: A @join__directive(",
                "graphs: [A]",
                r#"name: "hive__cacheControl""#,
                "args: {scope: PRIVATE, inheritMaxAge: true}",
            ]
        ),
        "{sdl}"
    );
    assert!(
        sdl.replace('\n', " ").contains(&format!(
            "type A @join__type(graph: A) {} {{",
            join("A", "maxAge: 5, scope: PRIVATE")
        )),
        "{sdl}"
    );
}

#[test]
fn renamed_and_namespaced_imports() {
    let renamed = format!(
        r#"extend schema {FEDERATION} @link(url: "https://specs.graphql-hive.com/cache/v0.1", import: [{{ name: "@cacheControl", as: "@cache" }}, "CacheControlScope"])
        type Query {{ a: String @cache(maxAge: 5) }}"#
    );
    let sdl = compose(&[("a", &renamed)]).unwrap();
    assert!(sdl.contains(&format!("a: String {}", join("A", "maxAge: 5"))), "{sdl}");

    // Linking without the import doesn't opt in: neither name is defined.
    for directive in ["cache__cacheControl", "cacheControl"] {
        let unimported = format!(
            r#"extend schema {FEDERATION} @link(url: "https://specs.graphql-hive.com/cache/v0.1")
            type Query {{ a: String @{directive}(maxAge: 5) }}"#
        );
        let errors = compose(&[("a", &unimported)]).unwrap_err();
        assert!(
            errors
                .iter()
                .any(|e| e.contains(&format!(r#"Unknown directive "@{directive}""#))),
            "{errors:?}"
        );
    }
}

#[test]
fn own_definitions_must_match() {
    for definitions in [
        // Apollo Server 6's, with `scope` non-null.
        "enum CacheControlScope { PUBLIC PRIVATE }
        directive @cacheControl(maxAge: Int, scope: CacheControlScope!, inheritMaxAge: Boolean) on FIELD_DEFINITION | OBJECT | INTERFACE | UNION",
        // Fewer locations are fine.
        "enum CacheControlScope { PUBLIC PRIVATE }
        directive @cacheControl(maxAge: Int, scope: CacheControlScope, inheritMaxAge: Boolean) on FIELD_DEFINITION | OBJECT",
    ] {
        let a = subgraph(&format!(
            "{definitions}\ntype Query {{ a: String @cacheControl(maxAge: 5, scope: PUBLIC) }}"
        ));
        let sdl = compose(&[("a", &a)]).unwrap();
        assert!(
            sdl.contains(&format!("a: String {}", join("A", "maxAge: 5, scope: PUBLIC"))),
            "{sdl}"
        );
        assert!(!sdl.contains("CacheControlScope"), "{sdl}");
    }

    // Each error says what differs and what the definition must be.
    let expected = "It must be: enum CacheControlScope { PUBLIC PRIVATE } directive @cacheControl(maxAge: Int, scope: CacheControlScope, inheritMaxAge: Boolean) on FIELD_DEFINITION | OBJECT | INTERFACE | UNION";
    for (definitions, problem) in [
        (
            "enum CacheControlScope { PUBLIC PRIVATE }
            directive @cacheControl(maxAge: Int, scope: CacheControlScope, inheritMaxAge: Boolean) on FIELD_DEFINITION | OBJECT | SCALAR",
            r#""@cacheControl": it can also go on SCALAR"#,
        ),
        (
            "directive @cacheControl(maxAge: Int, seconds: Int) on FIELD_DEFINITION",
            r#""@cacheControl": it has an argument "seconds""#,
        ),
        (
            "enum Scope { PUBLIC PRIVATE }
            directive @cacheControl(maxAge: Int, scope: Scope, inheritMaxAge: Boolean) on FIELD_DEFINITION | OBJECT",
            r#""@cacheControl": its "scope" argument isn't of type CacheControlScope"#,
        ),
        (
            "enum CacheControlScope { PUBLIC PRIVATE SHARED }",
            r#""CacheControlScope": its values aren't exactly PUBLIC and PRIVATE"#,
        ),
    ] {
        let a = subgraph(&format!("{definitions}\ntype Query {{ a: String @cacheControl(maxAge: 5) }}"));
        assert_eq!(
            compose(&[("a", &a)]).unwrap_err(),
            vec![format!("[a] Invalid definition for {problem}. {expected}")],
            "{definitions}"
        );
    }
}

#[test]
fn the_scope_enum_must_be_imported_to_use_scope() {
    let subgraph = |body: &str| {
        format!(
            r#"extend schema {FEDERATION} @link(url: "https://specs.graphql-hive.com/cache/v0.1", import: ["@cacheControl"])
            {body}"#
        )
    };
    // reported once
    let a = subgraph(
        "type Query { a: String @cacheControl(maxAge: 5, scope: PRIVATE) b: String @cacheControl(scope: PUBLIC) }",
    );
    assert_eq!(
        compose(&[("a", &a)]).unwrap_err(),
        vec![
            r#"[a] @cacheControl(scope:) is used, but the https://specs.graphql-hive.com/cache/v0.1 @link doesn't import CacheControlScope: import both, as in import: ["@cacheControl", "CacheControlScope"]"#
        ]
    );

    // not needed otherwise, whether or not the subgraph has the definitions its server needs
    for definitions in [
        "",
        "enum CacheControlScope { PUBLIC PRIVATE }
        directive @cacheControl(maxAge: Int, scope: CacheControlScope, inheritMaxAge: Boolean) on FIELD_DEFINITION | OBJECT | INTERFACE | UNION",
    ] {
        let a = subgraph(&format!("{definitions}\ntype Query {{ a: String @cacheControl(maxAge: 5) }}"));
        let sdl = compose(&[("a", &a)]).unwrap();
        assert!(has_lines(&sdl, &[&format!("a: String {}", join("A", "maxAge: 5"))]), "{sdl}");
        assert!(!sdl.contains("CacheControlScope"), "{sdl}");
    }
}

#[test]
fn unknown_spec_versions_are_errors() {
    for (path, problem) in [
        ("cache/v0.2", "Schema uses unknown version v0.2 of the cache spec"),
        ("cache/v9.0", "Schema uses unknown version v9.0 of the cache spec"),
        ("cache", "Schema links the cache spec without a version"),
    ] {
        let error = format!("[a] {problem}: link https://specs.graphql-hive.com/cache/v0.1");
        for import in [r#", import: ["@cacheControl"]"#, ""] {
            let used = if import.is_empty() {
                ""
            } else {
                "@cacheControl(maxAge: 5)"
            };
            let a = format!(
                r#"extend schema {FEDERATION} @link(url: "https://specs.graphql-hive.com/{path}"{import})
                type Query {{ a: String {used} }}"#
            );
            assert_eq!(compose(&[("a", &a)]).unwrap_err(), vec![error.clone()], "{a}");
        }
    }
}

#[test]
fn compose_directive_is_an_ordinary_directive() {
    let a = format!(
        r#"extend schema {FEDERATION}
          @link(url: "https://myspecs.dev/cache/v1.0", import: ["@cacheControl"])
          @composeDirective(name: "@cacheControl")
        enum CacheControlScope {{ PUBLIC PRIVATE }}
        directive @cacheControl(maxAge: Int, scope: CacheControlScope, inheritMaxAge: Boolean) on FIELD_DEFINITION | OBJECT
        type Query {{ a: String @cacheControl(maxAge: 5) }}"#
    );
    let sdl = compose(&[("a", &a)]).unwrap();
    assert!(sdl.contains("a: String @cacheControl(maxAge: 5)"), "{sdl}");
    assert!(!sdl.contains("hive__cacheControl"), "{sdl}");
    assert!(!sdl.contains(SUPERGRAPH_LINK), "{sdl}");
}

#[test]
fn compose_directive_with_another_definition_stays_a_composed_directive() {
    let a = format!(
        r#"extend schema {FEDERATION}
          @link(url: "https://myspecs.dev/cache/v1.0", import: ["@cacheControl"])
          @composeDirective(name: "@cacheControl")
        directive @cacheControl(maxAge: Int) on FIELD_DEFINITION
        type Query {{ a: String @cacheControl(maxAge: 5) }}"#
    );
    let sdl = compose(&[("a", &a)]).unwrap();
    assert!(sdl.contains("a: String @cacheControl(maxAge: 5)"), "{sdl}");
    assert!(!sdl.contains("hive__cacheControl"), "{sdl}");
}

#[test]
fn needs_federation_v2_8() {
    let a = r#"extend schema
          @link(url: "https://specs.apollo.dev/federation/v2.7", import: ["@key"])
          @link(url: "https://specs.graphql-hive.com/cache/v0.1", import: ["@cacheControl", "CacheControlScope"])
        type Query { a: String @cacheControl(maxAge: 5) b: String @cacheControl(maxAge: 5) }"#;
    let errors = compose(&[("a", a)]).unwrap_err();
    assert_eq!(
        errors,
        vec!["[a] @cacheControl needs Federation v2.8 or later, the first that composes with join v0.5"]
    );
}

#[test]
fn invalid_arguments() {
    for (args, argument, expected) in [
        ("maxAge: -1", "maxAge", "a non-negative Int"),
        ("maxAge: 1.5", "maxAge", "a non-negative Int"),
        ("scope: SHARED", "scope", "PUBLIC or PRIVATE"),
    ] {
        let a = subgraph(&format!("type Query {{ a: String @cacheControl({args}) }}"));
        let errors = compose(&[("a", &a)]).unwrap_err();
        let message = format!(r#"[a] Invalid @cacheControl({argument}:) on "Query.a": expected {expected}"#);
        assert!(errors.contains(&message), "{args}: {errors:?}");
    }
}

#[test]
fn interface_hints_are_kept_as_written() {
    let a = subgraph(
        r#"type Query { media: Media }
        interface Media @cacheControl(maxAge: 20) { id: ID! title: String }
        type Book implements Media @cacheControl(maxAge: 300) { id: ID! title: String }
        type Movie implements Media @cacheControl(maxAge: 60, scope: PRIVATE) {
          id: ID!
          title: String @cacheControl(maxAge: 10)
        }"#,
    );
    let sdl = compose(&[("a", &a)]).unwrap();
    // Nothing is derived from the implementations, and nothing moves between them.
    assert!(
        has_lines(
            &sdl,
            &[
                &format!("interface Media @join__type(graph: A) {} {{", join("A", "maxAge: 20")),
                "id: ID!",
                "title: String",
            ]
        ),
        "{sdl}"
    );
    assert!(
        sdl.replace('\n', " ").contains(&format!(
            "type Book implements Media @join__type(graph: A) @join__implements(graph: A, interface: \"Media\") {} {{",
            join("A", "maxAge: 300")
        )),
        "{sdl}"
    );
    assert!(sdl.contains("  title: String\n}"), "{sdl}");

    // Without its own hint, an interface has none.
    let a = subgraph(
        r#"type Query { media: Media }
        interface Media { id: ID! }
        type Book implements Media @cacheControl(maxAge: 300) { id: ID! }"#,
    );
    let sdl = compose(&[("a", &a)]).unwrap();
    assert!(sdl.contains("interface Media @join__type(graph: A) {"), "{sdl}");
}

#[test]
fn interface_object_hints_stay_on_the_interface() {
    let a = subgraph(
        r#"type Query { media: Media }
        interface Media @key(fields: "id") { id: ID! }
        type Book implements Media @key(fields: "id") { id: ID! }"#,
    );
    let b = subgraph(
        r#"type Media @key(fields: "id") @interfaceObject @cacheControl(maxAge: 30) {
          id: ID!
          rating: Int @cacheControl(maxAge: 5)
        }"#,
    );
    let sdl = compose(&[("a", &a), ("b", &b)]).unwrap();
    assert!(
        sdl.replace('\n', " ").contains(&format!(
            r#"@join__type(graph: B, key: "id", isInterfaceObject: true) {} {{"#,
            join("B", "maxAge: 30")
        )),
        "{sdl}"
    );
    assert!(
        sdl.contains(&format!(
            "rating: Int @join__field(graph: B) {}",
            join("B", "maxAge: 5")
        )),
        "{sdl}"
    );
}

#[test]
fn interface_fields_cannot_have_one() {
    let a = subgraph("type Query { a: A } type A { id: ID } interface I { id: ID @cacheControl(maxAge: 5) }");
    assert_eq!(
        compose(&[("a", &a)]).unwrap_err(),
        vec![
            r#"[a] @cacheControl can't be used on the interface field "I.id": put it on that field of the types implementing "I""#
        ]
    );
}

#[test]
fn unions_cannot_have_one() {
    for sdl in [
        "union U @cacheControl(maxAge: 5) = A",
        "union U = A\nextend union U @cacheControl(maxAge: 5)",
    ] {
        let a = subgraph(&format!("type Query {{ a: U }} type A {{ id: ID }} {sdl}"));
        assert_eq!(
            compose(&[("a", &a)]).unwrap_err(),
            vec![
                r#"[a] @cacheControl can't be used on the union "U": put it on the fields that return it, or on its members"#
            ],
            "{sdl}"
        );
    }
}

#[test]
fn a_type_has_one_hint() {
    let conflict = |ty: &str| {
        vec![format!(
            r#"[a] @cacheControl on "{ty}" has different arguments on its definition and extensions: a type has one hint, so give each one the same arguments, or move the hint onto the fields"#
        )]
    };
    for (ty, sdl) in [
        ("A", "type A @cacheControl(maxAge: 30) { x: String }\nextend type A @cacheControl(maxAge: 15) { y: String }"),
        // a third block doesn't report it again
        ("A", "type A @cacheControl(maxAge: 30) { x: String }\nextend type A @cacheControl(scope: PRIVATE)\nextend type A @cacheControl(maxAge: 1) { y: String }"),
        ("I", "interface I @cacheControl(maxAge: 5) { x: String }\nextend interface I @cacheControl(maxAge: 6)\ntype A implements I { x: String }"),
    ] {
        let a = subgraph(&format!("type Query {{ a: A }} {sdl}"));
        assert_eq!(compose(&[("a", &a)]).unwrap_err(), conflict(ty), "{sdl}");
    }

    // Twice on one block is the usual error.
    let a = subgraph("type Query { a: A } type A @cacheControl(maxAge: 5) @cacheControl(maxAge: 5) { x: String }");
    let errors = compose(&[("a", &a)]).unwrap_err();
    assert!(
        errors
            .iter()
            .any(|e| e.contains(r#"The directive "@cacheControl" can only be used once at this location."#)),
        "{errors:?}"
    );

    // Repeated or on an extension alone, it's the type's hint, and nothing moves to the fields.
    for definition in ["type A", "type A @cacheControl(maxAge: 15)"] {
        let a = subgraph(&format!(
            "type Query {{ a: A }}
            {definition} {{ x: String }}
            extend type A @cacheControl(maxAge: 15) {{ y: String @cacheControl(maxAge: 100) }}"
        ));
        let sdl = compose(&[("a", &a)]).unwrap();
        assert!(
            has_lines(
                &sdl,
                &[
                    &format!("type A @join__type(graph: A) {} {{", join("A", "maxAge: 15")),
                    "x: String",
                    &format!("y: String {}", join("A", "maxAge: 100")),
                ]
            ),
            "{sdl}"
        );
    }
}

#[test]
fn the_specs_example_schemas_compose() {
    let spec = include_str!("../../../docs/cache-control.spec.md");
    let (_, examples) = spec.split_once("## 5. Examples").unwrap();
    let schemas: Vec<&str> = examples
        .split("```graphql\n")
        .skip(1)
        .map(|rest| rest.split("```").next().unwrap())
        .collect();
    assert!(schemas.len() >= 9, "only {} schemas were read", schemas.len());
    for schema in schemas {
        let sdl = compose(&[("a", &subgraph(schema))]).unwrap_or_else(|errors| panic!("{errors:?}\n{schema}"));
        let hints = schema.matches("@cacheControl(").count();
        assert_eq!(sdl.matches("hive__cacheControl").count(), hints, "{schema}");
    }
}

/// A default would be an argument no hint carries: `scope = PRIVATE` would be dropped.
#[test]
fn own_definitions_have_no_argument_defaults() {
    for (argument, arguments) in [
        (
            "maxAge",
            "maxAge: Int = 60, scope: CacheControlScope, inheritMaxAge: Boolean",
        ),
        (
            "scope",
            "maxAge: Int, scope: CacheControlScope = PRIVATE, inheritMaxAge: Boolean",
        ),
        (
            "inheritMaxAge",
            "maxAge: Int, scope: CacheControlScope, inheritMaxAge: Boolean = false",
        ),
    ] {
        let a = subgraph(&format!(
            "enum CacheControlScope {{ PUBLIC PRIVATE }}
            directive @cacheControl({arguments}) on FIELD_DEFINITION
            type Query {{ me: String @cacheControl(maxAge: 60) }}"
        ));
        let errors = compose(&[("a", &a)]).unwrap_err();
        let expected = format!(
            r#"Invalid definition for "@cacheControl": its "{argument}" argument has a default value. It must be: "#
        );
        assert!(errors.iter().any(|e| e.contains(&expected)), "{errors:?}");
    }
}

/// `maxAge` is a GraphQL `Int`, a signed 32-bit number.
#[test]
fn max_age_is_a_graphql_int() {
    let a = subgraph(r#"type Query { a: String @cacheControl(maxAge: 2147483647) }"#);
    let sdl = compose(&[("a", &a)]).unwrap();
    assert!(
        sdl.contains(&format!("a: String {}", join("A", "maxAge: 2147483647"))),
        "{sdl}"
    );

    for max_age in ["2147483648", "4294967295", "99999999999999999999", "-1"] {
        let a = subgraph(&format!("type Query {{ a: String @cacheControl(maxAge: {max_age}) }}"));
        let errors = compose(&[("a", &a)]).unwrap_err();
        assert!(
            errors
                .iter()
                .any(|e| e.contains(r#"Invalid @cacheControl(maxAge:) on "Query.a": expected a non-negative Int"#)),
            "{max_age}: {errors:?}"
        );
    }
}

/// As for the federation and connect links, a name the spec doesn't have is an error.
#[test]
fn only_the_specs_elements_can_be_imported() {
    for (imports, unknown) in [
        (r#"["cacheControl", "CacheControlScope"]"#, "cacheControl"),
        (r#"[{ name: "cacheControl", as: "cache" }]"#, "cacheControl"),
        (r#"["@cacheControl", "@CacheControlScope"]"#, "@CacheControlScope"),
        (r#"["@cacheControl", "Nope"]"#, "Nope"),
    ] {
        let a = format!(
            r#"extend schema {FEDERATION} @link(url: "https://specs.graphql-hive.com/cache/v0.1", import: {imports})
            type Query {{ a: String }}"#
        );
        let errors = compose(&[("a", &a)]).unwrap_err();
        assert_eq!(errors, [format!(r#"[a] Cannot import unknown element "{unknown}"."#)]);
    }
}
