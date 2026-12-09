//! Hive's `@cacheControl` (`cache-control.spec.md` in Hive Router). Not in upstream.

use hive_federation_composition::{compose_services, ServiceDefinition};

const FEDERATION: &str = r#"@link(url: "https://specs.apollo.dev/federation/v2.8", import: ["@key", "@shareable", "@interfaceObject", "@composeDirective"])"#;
const HIVE: &str = r#"@link(url: "https://specs.graphql-hive.com/cache/v0.1", import: ["@cacheControl"])"#;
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

    // A hint that says nothing (`scope: PUBLIC`) isn't a use either.
    let a =
        subgraph(r#"type Query { a: A @cacheControl(scope: PUBLIC) } type A @cacheControl(scope: PUBLIC) { id: ID }"#);
    let sdl = compose(&[("a", &a)]).unwrap();
    assert!(!sdl.contains("cacheControl"), "{sdl}");
}

#[test]
fn arguments_are_normalized() {
    let a = subgraph(
        r#"type Query {
          a: A @cacheControl(maxAge: 10, inheritMaxAge: true)
          b: A @cacheControl(scope: PUBLIC, inheritMaxAge: false)
          c: A @cacheControl(maxAge: 0)
        }
        type A @cacheControl(maxAge: 5, scope: PUBLIC) { id: ID }"#,
    );
    let sdl = compose(&[("a", &a)]).unwrap();
    assert!(
        sdl.contains(&format!("a: A {}", join("A", "inheritMaxAge: true"))),
        "{sdl}"
    );
    // `PUBLIC` changes nothing (`PRIVATE` always wins), so it's dropped on fields too.
    assert!(sdl.contains("b: A\n"), "{sdl}");
    assert!(sdl.contains(&format!("c: A {}", join("A", "maxAge: 0"))), "{sdl}");
    assert!(
        sdl.replace('\n', " ")
            .contains(&format!("type A @join__type(graph: A) {} {{", join("A", "maxAge: 5"))),
        "{sdl}"
    );
}

#[test]
fn renamed_and_namespaced_imports() {
    let renamed = format!(
        r#"extend schema {FEDERATION} @link(url: "https://specs.graphql-hive.com/cache/v0.1", import: [{{ name: "@cacheControl", as: "@cache" }}])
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
    let matching = subgraph(
        r#"enum CacheControlScope { PUBLIC PRIVATE }
        directive @cacheControl(maxAge: Int, scope: CacheControlScope!, inheritMaxAge: Boolean) on FIELD_DEFINITION | OBJECT
        type Query { a: String @cacheControl(maxAge: 5, scope: PUBLIC) }"#,
    );
    let matching = matching.replace(
        r#"import: ["@cacheControl"]"#,
        r#"import: ["@cacheControl", "CacheControlScope"]"#,
    );
    let sdl = compose(&[("a", &matching)]).unwrap();
    assert!(sdl.contains(&format!("a: String {}", join("A", "maxAge: 5"))), "{sdl}");
    assert!(!sdl.contains("CacheControlScope"), "{sdl}");

    let different = subgraph(
        r#"directive @cacheControl(maxAge: Int, seconds: Int) on FIELD_DEFINITION
        type Query { a: String @cacheControl(maxAge: 5) }"#,
    );
    let errors = compose(&[("a", &different)]).unwrap_err();
    assert!(
        errors
            .iter()
            .any(|e| e.contains(r#"Invalid definition for "@cacheControl""#)),
        "{errors:?}"
    );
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
          @link(url: "https://specs.graphql-hive.com/cache/v0.1", import: ["@cacheControl"])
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
fn interfaces_get_their_implementations_hints() {
    let a = subgraph(
        r#"type Query { media: Media }
        interface Media { id: ID! title: String }
        type Book implements Media @cacheControl(maxAge: 300) { id: ID! title: String }
        type Movie implements Media @cacheControl(maxAge: 60, scope: PRIVATE) {
          id: ID!
          title: String @cacheControl(maxAge: 10)
        }"#,
    );
    let sdl = compose(&[("a", &a)]).unwrap();
    assert!(
        sdl.replace('\n', " ").contains(&format!(
            "interface Media @join__type(graph: A) {} {{",
            join("A", "maxAge: 60, scope: PRIVATE")
        )),
        "{sdl}"
    );
    assert!(has_lines(&sdl, &["interface Media @join__type(graph: A) @join__directive(graphs: [A], name: \"hive__cacheControl\", args: {maxAge: 60, scope: PRIVATE}) {", "id: ID!", &format!("title: String {}", join("A", "maxAge: 10"))]), "{sdl}");
    // Nothing moves down.
    assert!(
        sdl.replace('\n', " ").contains(&format!(
            "type Book implements Media @join__type(graph: A) @join__implements(graph: A, interface: \"Media\") {} {{",
            join("A", "maxAge: 300")
        )),
        "{sdl}"
    );
}

#[test]
fn interface_hints_from_implementations() {
    // One implementation without a hint: the interface gets none from them.
    let a = subgraph(
        r#"type Query { node: Node }
        interface Node { id: ID! }
        type A implements Node @cacheControl(maxAge: 30) { id: ID! }
        type B implements Node { id: ID! }"#,
    );
    let sdl = compose(&[("a", &a)]).unwrap();
    assert!(sdl.contains("interface Node @join__type(graph: A) {"), "{sdl}");

    // All inherit: the interface inherits. One inherits, one has a maxAge: the maxAge.
    let a = subgraph(
        r#"type Query { node: Node other: Other }
        interface Node { id: ID! }
        type A implements Node @cacheControl(inheritMaxAge: true) { id: ID! }
        interface Other { id: ID! }
        type B implements Other @cacheControl(maxAge: 20, scope: PRIVATE) { id: ID! }
        type C implements Other @cacheControl(inheritMaxAge: true) { id: ID! }"#,
    );
    let sdl = compose(&[("a", &a)]).unwrap();
    assert!(
        sdl.contains(&format!(
            "interface Node @join__type(graph: A) {} {{",
            join("A", "inheritMaxAge: true")
        )),
        "{sdl}"
    );
    assert!(
        sdl.contains(&format!(
            "interface Other @join__type(graph: A) {} {{",
            join("A", "maxAge: 20, scope: PRIVATE")
        )),
        "{sdl}"
    );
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
fn interfaces_and_unions_cannot_have_one() {
    for (sdl, error) in [
        (
            "interface I @cacheControl(maxAge: 5) { id: ID }",
            r#"[a] Directive "@cacheControl" may not be used on INTERFACE."#,
        ),
        (
            "interface I { id: ID @cacheControl(maxAge: 5) }",
            r#"[a] @cacheControl can't be used on the interface field "I.id": interfaces get their hints from their implementations"#,
        ),
        (
            "union U @cacheControl(maxAge: 5) = A",
            r#"[a] Directive "@cacheControl" may not be used on UNION."#,
        ),
    ] {
        let a = subgraph(&format!("type Query {{ a: A }} type A {{ id: ID }} {sdl}"));
        assert_eq!(compose(&[("a", &a)]).unwrap_err(), vec![error], "{sdl}");
    }
}

#[test]
fn definition_and_extensions_with_different_hints() {
    let a = subgraph(
        r#"type Query { user: User }
        type User @key(fields: "id") @cacheControl(maxAge: 60) { id: ID! foo: String }
        extend type User @cacheControl(maxAge: 10, scope: PRIVATE) {
          bar: String
          baz: String @cacheControl(maxAge: 100)
          qux: String @cacheControl(scope: PRIVATE)
        }"#,
    );
    let sdl = compose(&[("a", &a)]).unwrap();
    assert!(
        has_lines(
            &sdl,
            &[
                &format!(
                    r#"type User @join__type(graph: A, key: "id") {} {{"#,
                    join("A", "maxAge: 60")
                ),
                &format!("id: ID! {}", join("A", "maxAge: 60")),
                &format!("foo: String {}", join("A", "maxAge: 60")),
                &format!("bar: String {}", join("A", "maxAge: 10, scope: PRIVATE")),
                &format!("baz: String {}", join("A", "maxAge: 100, scope: PRIVATE")),
                &format!("qux: String {}", join("A", "maxAge: 10, scope: PRIVATE")),
            ]
        ),
        "{sdl}"
    );

    // Private only when every block is; inheritMaxAge when no block has a maxAge.
    let a = subgraph(
        r#"type Query { a: A }
        type A @cacheControl(inheritMaxAge: true, scope: PRIVATE) { x: String }
        extend type A @cacheControl(scope: PRIVATE) { y: String }"#,
    );
    let sdl = compose(&[("a", &a)]).unwrap();
    // On the type and on `x`; those lines are long enough to wrap.
    assert_eq!(
        sdl.matches("args: {scope: PRIVATE, inheritMaxAge: true}").count(),
        2,
        "{sdl}"
    );
    assert!(
        sdl.contains(&format!("y: String {}", join("A", "scope: PRIVATE"))),
        "{sdl}"
    );
}

#[test]
fn a_block_without_fields_cannot_differ() {
    for sdl in [
        r#"type User @key(fields: "id") @cacheControl(maxAge: 60) { id: ID! ssn: String }
        extend type User @cacheControl(scope: PRIVATE)"#,
        r#"type User @key(fields: "id") @cacheControl(maxAge: 60)
        extend type User @cacheControl(maxAge: 5) { id: ID! }"#,
    ] {
        let a = subgraph(&format!("type Query {{ me: User }} {sdl}"));
        assert_eq!(
            compose(&[("a", &a)]).unwrap_err(),
            vec![
                r#"[a] @cacheControl on "User" has different arguments on its definition and extensions, and one of them declares no fields: move it onto the fields, or give each one the same arguments"#
            ],
            "{sdl}"
        );
    }

    // With the same arguments it's the type's hint.
    let a = subgraph(
        r#"type Query { me: User }
        type User @key(fields: "id") @cacheControl(scope: PRIVATE) { id: ID! }
        extend type User @cacheControl(scope: PRIVATE)"#,
    );
    let sdl = compose(&[("a", &a)]).unwrap();
    assert!(
        sdl.replace('\n', " ").contains(&format!(
            r#"type User @join__type(graph: A, key: "id") {} {{"#,
            join("A", "scope: PRIVATE")
        )),
        "{sdl}"
    );
}

#[test]
fn definition_and_extensions_with_the_same_hint() {
    let a = subgraph(
        r#"type Query { a: A }
        type A @cacheControl(maxAge: 5) { x: String }
        extend type A @cacheControl(maxAge: 5) { y: String }
        extend type A { z: String }"#,
    );
    let sdl = compose(&[("a", &a)]).unwrap();
    assert!(
        has_lines(
            &sdl,
            &[
                &format!("type A @join__type(graph: A) {} {{", join("A", "maxAge: 5")),
                "x: String",
                "y: String",
                "z: String",
            ]
        ),
        "{sdl}"
    );

    // The same directive twice on one block is still an error.
    let a = subgraph(r#"type Query { a: A } type A @cacheControl(maxAge: 5) @cacheControl(maxAge: 6) { x: String }"#);
    let errors = compose(&[("a", &a)]).unwrap_err();
    assert!(
        errors
            .iter()
            .any(|e| e.contains(r#"The directive "@cacheControl" can only be used once at this location."#)),
        "{errors:?}"
    );
}
