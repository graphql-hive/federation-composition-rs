//! `@cacheTag` (Apollo Federation v2.12). Not in upstream, so not part of the ported suite:
//! the expected output is what Apollo's composition (2.13.2) gives, minus Apollo's ordering.

use hive_federation_composition::{compose_services, ServiceDefinition};

fn link(version: &str, imports: &str) -> String {
    format!(r#"extend schema @link(url: "https://specs.apollo.dev/federation/{version}", import: {imports})"#)
}

fn public_sdl(subgraphs: &[(&str, &str)]) -> String {
    let services: Vec<ServiceDefinition> = subgraphs
        .iter()
        .map(|(name, sdl)| ServiceDefinition {
            name: name.to_string(),
            sdl: sdl.to_string(),
            url: None,
        })
        .collect();
    let result = compose_services(&services).unwrap();
    result.as_success().unwrap().public_sdl().unwrap().to_string()
}

const CACHE_TAG_LINK: &str = r#"@link(url: "https://specs.apollo.dev/cacheTag/v0.1", for: EXECUTION)"#;

fn join(graphs: &str, format: &str) -> String {
    format!(r#"@join__directive(graphs: [{graphs}], name: "federation__cacheTag", args: {{format: "{format}"}})"#)
}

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

#[test]
fn root_fields_and_entities() {
    let a = format!(
        r#"{}
      type Query {{
        users: [User!]! @cacheTag(format: "users-list") @cacheTag(format: "x")
        user(id: ID!): User @cacheTag(format: "user-{{$args.id}}")
      }}
      type User @key(fields: "id") @cacheTag(format: "user-{{$key.id}}") {{ id: ID! name: String! }}"#,
        link("v2.12", r#"["@key", "@cacheTag"]"#)
    );
    let b = format!(
        r#"{}
      type User @key(fields: "id") {{ id: ID! age: Int }}"#,
        link("v2.3", r#"["@key"]"#)
    );
    let sdl = compose(&[("a", &a), ("b", &b)]).unwrap();

    assert!(sdl.contains(r#"@link(url: "https://specs.apollo.dev/join/v0.5", for: EXECUTION)"#));
    assert!(sdl.contains(CACHE_TAG_LINK));
    assert!(sdl.contains("directive @join__directive(graphs: [join__Graph!], name: String!, args: join__DirectiveArguments) repeatable on SCHEMA | OBJECT | INTERFACE | FIELD_DEFINITION"));
    assert!(sdl.contains("scalar join__DirectiveArguments"));
    assert!(sdl.contains(&format!(
        "users: [User!]! @join__field(graph: A) {} {}",
        join("A", "users-list"),
        join("A", "x")
    )));
    assert!(sdl.contains(&format!(
        "user(id: ID!): User @join__field(graph: A) {}",
        join("A", "user-{$args.id}")
    )));
    assert!(sdl.contains(&format!(
        r#"type User @join__type(graph: A, key: "id") @join__type(graph: B, key: "id") {} {{"#,
        join("A", "user-{$key.id}")
    )));

    let public = public_sdl(&[("a", &a), ("b", &b)]);
    assert!(!public.contains("join__"), "{public}");
    assert!(!public.contains("cacheTag"), "{public}");
}

#[test]
fn same_format_in_several_subgraphs_is_one_directive() {
    let subgraph = |extra: &str| {
        format!(
            r#"{}
          type Query {{ p: P @shareable @cacheTag(format: "same") {extra} }}
          type P @key(fields: "id") @cacheTag(format: "p-{{$key.id}}") {{ id: ID! }}"#,
            link("v2.12", r#"["@key", "@cacheTag", "@shareable"]"#)
        )
    };
    let a = subgraph(r#"@cacheTag(format: "onlyA")"#);
    let b = subgraph("");
    let sdl = compose(&[("a", &a), ("b", &b)]).unwrap();

    assert!(
        sdl.contains(&format!("p: P {} {}", join("A, B", "same"), join("A", "onlyA"))),
        "{sdl}"
    );
    assert!(sdl.contains(&join("A, B", "p-{$key.id}")), "{sdl}");
}

#[test]
fn namespaced_and_renamed() {
    let a = format!(
        r#"{}
      type Query {{ p: Int @federation__cacheTag(format: "ns") }}"#,
        link("v2.12", r#"["@key"]"#)
    );
    let b = format!(
        r#"{}
      type Query {{ q: Int @ct(format: "renamed") }}"#,
        link("v2.12", r#"[{name: "@cacheTag", as: "@ct"}]"#)
    );
    let sdl = compose(&[("a", &a), ("b", &b)]).unwrap();

    assert!(sdl.contains(&join("A", "ns")), "{sdl}");
    assert!(sdl.contains(&join("B", "renamed")), "{sdl}");
    assert!(!sdl.contains("@ct("), "{sdl}");
}

#[test]
fn interface_objects() {
    let a = format!(
        r#"{}
      type Query {{ p: I }}
      interface I @key(fields: "id") {{ id: ID! x: Int }}
      type T implements I @key(fields: "id") {{ id: ID! x: Int }}"#,
        link("v2.12", r#"["@key"]"#)
    );
    let b = format!(
        r#"{}
      type I @key(fields: "id") @interfaceObject @cacheTag(format: "io-{{$key.id}}") {{ id: ID! y: Int }}"#,
        link("v2.12", r#"["@key", "@cacheTag", "@interfaceObject"]"#)
    );
    let sdl = compose(&[("a", &a), ("b", &b)]).unwrap();

    assert!(
        sdl.contains(&format!(
            r#"interface I @join__type(graph: A, key: "id") @join__type(graph: B, key: "id", isInterfaceObject: true) {} {{"#,
            join("B", "io-{$key.id}")
        )),
        "{sdl}"
    );
}

/// Errors of a single subgraph at v2.12, without the `[a] ` prefix.
fn errors(sdl: &str) -> Vec<String> {
    let subgraph = format!(
        "{}\n{sdl}",
        link("v2.12", r#"["@key", "@cacheTag", "@interfaceObject"]"#)
    );
    compose(&[("a", &subgraph)])
        .expect_err("composition fails")
        .into_iter()
        .map(|m| m.strip_prefix("[a] ").unwrap_or(&m).to_string())
        .collect()
}

fn codes(sdl: &str) -> Vec<String> {
    let subgraph = format!("{}\n{sdl}", link("v2.12", r#"["@key", "@cacheTag"]"#));
    let services = [ServiceDefinition {
        name: "a".into(),
        sdl: subgraph,
        url: None,
    }];
    let result = compose_services(&services).unwrap();
    result
        .errors()
        .expect("composition fails")
        .iter()
        .map(|e| e.code().unwrap_or_default().to_string())
        .collect()
}

#[test]
fn only_on_root_fields_and_resolvable_entities() {
    assert_eq!(
        errors(r#"type Query { t: T } type T @key(fields: "id") { id: ID! x: Int @cacheTag(format: "x") }"#),
        [r#"error on field "x" on type "T": cacheTag can only apply on root fields or entity types"#]
    );
    assert_eq!(
        errors(r#"type Query { t: T } type T @cacheTag(format: "t") { x: Int }"#),
        [
            r#"Object "T" is not an entity. cacheTag can only apply on resolvable entities, object containing at least 1 @key directive and resolvable"#
        ]
    );
    assert_eq!(
        errors(
            r#"type Query { t: T } type T @key(fields: "id", resolvable: false) @cacheTag(format: "t") { id: ID! }"#
        ),
        [
            r#"Object "T" is not an entity. cacheTag can only apply on resolvable entities, object containing at least 1 @key directive and resolvable"#
        ]
    );
    assert_eq!(
        errors(
            r#"type Query { i: I } interface I @key(fields: "id") { id: ID! x: Int @cacheTag(format: "x") }
            type T implements I @key(fields: "id") { id: ID! x: Int }"#
        ),
        [r#"error on field "x" on type "I": cacheTag can only apply on root fields or entity types"#]
    );
    assert_eq!(
        errors(
            r#"type Query { i: I } type I @key(fields: "id") @interfaceObject { id: ID! y: Int @cacheTag(format: "y") }"#
        )[0],
        r#"error on field "y" on type "I": cacheTag can only apply on root fields or entity types"#
    );
    assert_eq!(
        errors(
            r#"type Query { i: I } interface I @key(fields: "id") @cacheTag(format: "i") { id: ID! } type T implements I @key(fields: "id") { id: ID! }"#
        ),
        [r#"Directive "@cacheTag" may not be used on INTERFACE."#]
    );

    let a = format!(
        r#"{}
      type Query {{ a: Int }}
      type Mutation {{ m(id: ID!): Int @cacheTag(format: "m-{{$args.id}}") }}"#,
        link("v2.12", r#"["@cacheTag"]"#)
    );
    assert!(compose(&[("a", &a)]).unwrap().contains(&join("A", "m-{$args.id}")));
}

// The tests of Apollo's validator (`apollo-federation/src/schema/validators/cache_tag.rs`), with
// a `Query` type where theirs has none (a supergraph needs one).

#[test]
fn apollo_api_test() {
    assert_eq!(
        codes(
            r#"
            type Product @key(fields: "upc") @cacheTag(format: "{ namedField }") @cacheTag(format: "{$args}") {
                upc: String!
                name: String
            }
            type Query {
                topProducts(first: Int = 5): [Product] @cacheTag(format: "{$this}") @cacheTag(format: "{$key}")
            }"#
        ),
        [
            "CACHE_TAG_INVALID_FORMAT",
            "CACHE_TAG_INVALID_FORMAT_ARGUMENT_ON_ENTITY",
            "CACHE_TAG_INVALID_FORMAT_ARGUMENT_ON_ROOT_FIELD",
            "CACHE_TAG_INVALID_FORMAT_ARGUMENT_ON_ROOT_FIELD",
        ]
    );
}

#[test]
fn apollo_valid_format_string() {
    let a = format!(
        r#"{}
        type Product @key(fields: "upc age") @cacheTag(format: "product-{{$key.upc}}") {{
            upc: String!
            age: Int!
            name: String
        }}
        enum Country {{ BE FR }}
        type Query {{
            topProducts(first: Int! = 5): [Product]
                @cacheTag(format: "topProducts")
                @cacheTag(format: "topProducts-{{$args.first}}")
            topProductsByCountry(first: Int! = 5, country: Country!): [Product]
                @cacheTag(format: "topProducts")
                @cacheTag(format: "topProducts-{{$args.first}}-{{$args.country}}")
        }}
        type Test @key(fields: "id country") @cacheTag(format: "test-{{$key.id}}-{{$key.country}}") {{
            id: ID!
            country: Country!
        }}"#,
        link("v2.12", r#"["@key", "@cacheTag"]"#)
    );
    compose(&[("a", &a)]).unwrap();
}

#[test]
fn apollo_valid_format_string_nullable_args() {
    let a = format!(
        r#"{}
        type Product @key(fields: "upc name") @cacheTag(format: "product-{{$key.upc}}-{{$key.name}}") {{
            upc: String!
            name: String
        }}
        type Query {{
            topProducts(first: Int): [Product] @cacheTag(format: "topProducts") @cacheTag(format: "topProducts-{{$args.first}}")
        }}"#,
        link("v2.12", r#"["@key", "@cacheTag"]"#)
    );
    compose(&[("a", &a)]).unwrap();
}

#[test]
fn apollo_invalid_format_string_list_args() {
    assert_eq!(
        errors(
            r#"
            type Product @key(fields: "upc names") @cacheTag(format: "product-{$key.upc}-{$key.names}") {
                upc: String!
                names: [String!]!
            }
            type Query {
                topProducts(groups: [Int!]!): [Product] @cacheTag(format: "topProducts") @cacheTag(format: "topProducts-{$args.groups}")
            }"#
        ),
        [
            r#"cacheTag format is invalid: invalid path ending at "names", which is a list type"#,
            r#"cacheTag format is invalid: invalid path ending at "groups", which is a list type"#,
        ]
    );
}

#[test]
fn apollo_invalid_format_selection() {
    assert_eq!(
        errors(
            r#"
            type Product @key(fields: "upc") @cacheTag(format: "{ namedField }") @cacheTag(format: "{$args}") {
                upc: String!
                name: String
            }
            type Query {
                topProducts(first: Int = 5): [Product] @cacheTag(format: "{$this}") @cacheTag(format: "{$key}")
            }"#
        ),
        [
            r#"cacheTag format is invalid: "namedField""#,
            "cacheTag applied on types can only reference arguments in format using $key",
            "cacheTag applied on root fields can only reference arguments in format using $args",
            "cacheTag applied on root fields can only reference arguments in format using $args",
        ]
    );
}

#[test]
fn apollo_invalid_format_path_selection() {
    assert_eq!(
        errors(
            r#"
            type Test {
                a: Int!
                b: Int!
                c: Int
            }
            type Product @key(fields: "upc test { a c }")
                         @cacheTag(format: "product-{$key.somethingElse}")
                         @cacheTag(format: "product-{$key.test}")
                         @cacheTag(format: "product-{$key.test.a}")
                         @cacheTag(format: "product-{$key.test.b}")
                         @cacheTag(format: "product-{$key.test.c}")
            {
                upc: String!
                test: Test!
                name: String
            }
            type Query {
                topProducts(first: Int = 5): [Product]
                    @cacheTag(format: "topProducts")
                    @cacheTag(format: "topProducts-{$args { second }}")
            }"#
        ),
        [
            r#"cacheTag format is invalid: cannot create selection set with "somethingElse""#,
            r#"cacheTag format is invalid: invalid path ending at "test", which is not a scalar type or an enum"#,
            "cacheTag applied on types can only reference arguments in format using $key",
            r#"cacheTag format is invalid: unknown field "second""#,
        ]
    );
}

#[test]
fn apollo_invalid_format_string_multiple_selections() {
    assert_eq!(
        errors(
            r#"
            type Product @key(fields: "upc name") @cacheTag(format: "product-{$key { upc name }}") @cacheTag(format: "product-{$key {}}") {
                upc: String!
                name: String
            }
            type Query {
                topProducts(first: Int): [Product] @cacheTag(format: "topProducts") @cacheTag(format: "topProducts-{$args { first country }}")
            }"#
        ),
        [
            r#"cacheTag format is invalid: invalid path element at "name upc", which is not a single selection"#,
            r#"cacheTag format is invalid: invalid path element at "", which is not a single selection"#,
            r#"cacheTag format is invalid: invalid path element at "country first", which is not a single selection"#,
        ]
    );
}

#[test]
fn apollo_valid_format_string_multiple_keys() {
    let a = format!(
        r#"{}
        type Product @key(fields: "upc x") @key(fields: "upc y") @cacheTag(format: "product-{{$key.upc}}") {{
            upc: String!
            x: Int!
            y: Int!
            name: String
        }}
        type Query {{ p: Product }}"#,
        link("v2.12", r#"["@key", "@cacheTag"]"#)
    );
    compose(&[("a", &a)]).unwrap();
}

#[test]
fn apollo_invalid_format_string_multiple_keys() {
    assert_eq!(
        errors(
            r#"
            type Product @key(fields: "upc x") @key(fields: "upc y") @cacheTag(format: "product-{$key.x}") {
                upc: String!
                x: Int!
                y: Int!
                name: String
            }
            type Query { p: Product }"#
        ),
        ["cacheTag applied on types can only reference arguments in format using $key"]
    );
}

#[test]
fn unclosed_expression() {
    assert_eq!(
        errors(r#"type Query { p(id: ID): Int @cacheTag(format: "p-{$args.id") }"#),
        ["cacheTag format is invalid: Invalid expression, missing closing }"]
    );
}

#[test]
fn not_used() {
    let a = format!("{}\n type Query {{ p: Int }}", link("v2.12", r#"["@key"]"#));
    let sdl = compose(&[("a", &a)]).unwrap();

    assert!(sdl.contains(r#"@link(url: "https://specs.apollo.dev/join/v0.5", for: EXECUTION)"#));
    assert!(!sdl.contains("cacheTag"), "{sdl}");
    assert!(!sdl.contains("join__directive"), "{sdl}");
}

#[test]
fn not_available_before_v2_12() {
    let a = format!(
        r#"{}
      type Query {{ p: Int @cacheTag(format: "r") }}"#,
        link("v2.11", r#"["@cacheTag"]"#)
    );
    assert!(compose(&[("a", &a)]).is_err());
}

/// `v2.10` is above `v2.9` (upstream compares versions as floats).
#[test]
fn versions_after_v2_9() {
    for version in ["v2.10", "v2.11", "v2.12"] {
        let a = format!(
            r#"{}
          type Query {{ p: Int @override(from: "b", label: "percent(50)") }}"#,
            link(version, r#"["@override"]"#)
        );
        let b = format!("{}\n type Query {{ p: Int q: Int }}", link("v2.9", "[]"));
        let sdl = compose(&[("a", &a), ("b", &b)]).unwrap_or_else(|e| panic!("{version}: {e:?}"));
        assert!(sdl.contains(r#"overrideLabel: "percent(50)""#), "{version}: {sdl}");
    }
}

// What Apollo accepts and Hive Router can't use.

#[test]
fn hive_router_rejects_selection_sets() {
    assert_eq!(
        errors(r#"type Query { p: P } type P @key(fields: "upc") @cacheTag(format: "p-{$key { upc }}") { upc: ID! }"#),
        [
            r#"cacheTag format is invalid: Hive Router only reads paths without spaces or selection sets, use "{$key.upc}""#
        ]
    );
    assert_eq!(
        errors(
            r#"type Query { p: P } type C { name: String! }
            type P @key(fields: "country { name }") @cacheTag(format: "p-{$key.country { name }}") { country: C! }"#
        ),
        [
            r#"cacheTag format is invalid: Hive Router only reads paths without spaces or selection sets, use "{$key.country.name}""#
        ]
    );
}

#[test]
fn hive_router_rejects_spaced_paths() {
    assert_eq!(
        errors(
            r#"type Query { p(id: ID!): Int @cacheTag(format: "p-{$args . id}") @cacheTag(format: "q-{$args.\nid}") }"#
        ),
        [
            r#"cacheTag format is invalid: Hive Router only reads paths without spaces or selection sets, use "{$args.id}""#,
            r#"cacheTag format is invalid: Hive Router only reads paths without spaces or selection sets, use "{$args.id}""#,
        ]
    );
    // Spaces inside the braces are fine.
    let a = format!(
        r#"{}
      type Query {{ p(id: ID!): Int @cacheTag(format: "p-{{ $args.id }}") }}"#,
        link("v2.12", r#"["@cacheTag"]"#)
    );
    compose(&[("a", &a)]).unwrap();
}

#[test]
fn hive_router_reserved_prefixes() {
    assert_eq!(
        errors(r#"type Query { p: Int @cacheTag(format: "subgraph-products") }"#),
        [
            r#"cacheTag format "subgraph-products" starts with "subgraph-", which Hive Router uses for its own CDN cache tags"#
        ]
    );
    assert_eq!(
        codes(r#"type Query { p: P } type P @key(fields: "id") @cacheTag(format: "type-{$key.id}") { id: ID! }"#),
        ["CACHE_TAG_RESERVED_PREFIX"]
    );
    // Only fixed text at the start: values are the router's to guard.
    let a = format!(
        r#"{}
      type Query {{ p(slug: String!): Int @cacheTag(format: "{{$args.slug}}") @cacheTag(format: "my-subgraph-") @cacheTag(format: "typed") }}"#,
        link("v2.12", r#"["@cacheTag"]"#)
    );
    compose(&[("a", &a)]).unwrap();
}
