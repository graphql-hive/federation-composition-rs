//! `@cacheTag` (Apollo Federation v2.12). Not in upstream, so not part of the ported suite:
//! the supergraphs are what Apollo's composition (2.13.2) gives, minus Apollo's ordering, and
//! the errors have Apollo's codes with this crate's own messages.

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

// The rules and codes shared with Apollo's composition.

#[test]
fn error_codes() {
    assert_eq!(
        codes(
            r#"
            type Product @key(fields: "upc") @cacheTag(format: "{ namedField }") @cacheTag(format: "{$args.upc}") {
                upc: String!
                name: String
            }
            type Query {
                topProducts(first: Int = 5): [Product] @cacheTag(format: "{$this.first}") @cacheTag(format: "{$key.first}")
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
fn valid_formats() {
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
fn nullable_arguments_and_key_fields() {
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
fn paths_ending_on_lists() {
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
            r#"cacheTag format "product-{$key.upc}-{$key.names}" on type "Product" is invalid: "$key.names" ends on "names", which is a list"#,
            r#"cacheTag format "topProducts-{$args.groups}" on field "Query.topProducts" is invalid: "$args.groups" ends on "groups", which is a list"#,
        ]
    );
}

#[test]
fn wrong_namespaces() {
    assert_eq!(
        errors(
            r#"
            type Product @key(fields: "upc") @cacheTag(format: "{$args.upc}") {
                upc: String!
                name: String
            }
            type Query {
                topProducts(first: Int = 5): [Product] @cacheTag(format: "{$this.first}") @cacheTag(format: "{$key.first}")
            }"#
        ),
        [
            r#"cacheTag format "{$args.upc}" on type "Product" is invalid: "$args.upc" uses "$args", but entities can only reference their @key fields, with "$key""#,
            r#"cacheTag format "{$this.first}" on field "Query.topProducts" is invalid: "$this.first" uses "$this", but root fields can only reference their arguments, with "$args""#,
            r#"cacheTag format "{$key.first}" on field "Query.topProducts" is invalid: "$key.first" uses "$key", but root fields can only reference their arguments, with "$args""#,
        ]
    );
}

#[test]
fn invalid_paths() {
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
                         @cacheTag(format: "product-{$key.test.d}")
                         @cacheTag(format: "product-{$key.upc.a}")
            {
                upc: String!
                test: Test!
                name: String
            }
            type Query {
                topProducts(first: Int = 5): [Product]
                    @cacheTag(format: "topProducts")
                    @cacheTag(format: "topProducts-{$args.second}")
            }"#
        ),
        [
            r#"cacheTag format "product-{$key.somethingElse}" on type "Product" is invalid: "$key.somethingElse" references "somethingElse", which is not a field of "Product""#,
            r#"cacheTag format "product-{$key.test}" on type "Product" is invalid: "$key.test" ends on "test" of type "Test", which is not a scalar or enum"#,
            r#"cacheTag format "product-{$key.test.b}" on type "Product" is invalid: "$key.test.b" is not part of every @key"#,
            r#"cacheTag format "product-{$key.test.d}" on type "Product" is invalid: "$key.test.d" references "d", which is not a field of "Test""#,
            r#"cacheTag format "product-{$key.upc.a}" on type "Product" is invalid: "$key.upc.a" goes through "upc" of type "String", which is not an object or interface type"#,
            r#"cacheTag format "topProducts-{$args.second}" on field "Query.topProducts" is invalid: "$args.second" references "second", which is not an argument of "Query.topProducts""#,
        ]
    );
}

#[test]
fn invalid_formats() {
    assert_eq!(
        errors(
            r#"
            type Product @key(fields: "upc name") @cacheTag(format: "product-{$key { upc name }}") @cacheTag(format: "product-{$key}") {
                upc: String!
                name: String
            }
            type Query {
                topProducts(first: Int): [Product] @cacheTag(format: "{ namedField }") @cacheTag(format: "p-{$args.first")
            }"#
        ),
        [
            r#"cacheTag format "product-{$key { upc name }}" is invalid: "{" inside a value: write a path such as "{$key.id}", not a selection set"#,
            r#"cacheTag format "product-{$key}" is invalid: "{$key}" is not a path such as "{$key.id}": write "$", a namespace and one or more field names, joined by "." without spaces"#,
            r#"cacheTag format "{ namedField }" is invalid: "{ namedField }" is not a path such as "{$key.id}": write "$", a namespace and one or more field names, joined by "." without spaces"#,
            r#"cacheTag format "p-{$args.first" is invalid: "{" without a matching "}""#,
        ]
    );
}

#[test]
fn a_field_in_every_key() {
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
fn a_field_missing_from_a_key() {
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
        [r#"cacheTag format "product-{$key.x}" on type "Product" is invalid: "$key.x" is not part of every @key"#]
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

// What Apollo accepts and Hive Router can't use.

#[test]
fn only_paths() {
    let invalid = |format: &str, reason: &str| format!(r#"cacheTag format "{format}" is invalid: {reason}"#);
    let not_a_path = |format: &str, value: &str| {
        invalid(
            format,
            &format!(
                r#""{value}" is not a path such as "{{$key.id}}": write "$", a namespace and one or more field names, joined by "." without spaces"#
            ),
        )
    };
    let selection_set = r#""{" inside a value: write a path such as "{$key.id}", not a selection set"#;
    // Selection sets.
    assert_eq!(
        errors(r#"type Query { p: P } type P @key(fields: "upc") @cacheTag(format: "p-{$key { upc }}") { upc: ID! }"#),
        [invalid("p-{$key { upc }}", selection_set)]
    );
    assert_eq!(
        errors(
            r#"type Query { p: P } type C { name: String! }
            type P @key(fields: "country { name }") @cacheTag(format: "p-{$key.country { name }}") { country: C! }"#
        ),
        [invalid("p-{$key.country { name }}", selection_set)]
    );
    // Spaces inside a path.
    assert_eq!(
        errors(
            r#"type Query { p(id: ID!): Int @cacheTag(format: "p-{$args . id}") @cacheTag(format: "q-{$args.\nid}") }"#
        ),
        [
            not_a_path("p-{$args . id}", "{$args . id}"),
            not_a_path("q-{$args.\nid}", "{$args.\nid}")
        ]
    );
    // A `}` outside a value.
    assert_eq!(
        errors(r#"type Query { p(id: ID!): Int @cacheTag(format: "p}-{$args.id}") }"#),
        [invalid("p}-{$args.id}", r#""}" without a matching "{""#)]
    );
    // Spaces around a path are fine.
    let a = format!(
        r#"{}
      type Query {{ p(id: ID!): Int @cacheTag(format: "p-{{ $args.id }}") }}"#,
        link("v2.12", r#"["@cacheTag"]"#)
    );
    compose(&[("a", &a)]).unwrap();
}

#[test]
fn only_tags_a_cdn_header_takes() {
    let invalid = |format: &str, reason: &str| format!(r#"cacheTag format "{format}" is invalid: {reason}"#);
    let unsendable = |character: &str| {
        format!("fixed text has {character}: Hive Router sends cache tags in a CDN header, which takes only printable ASCII characters other than space")
    };
    assert_eq!(
        errors(
            r#"type Query { p(id: ID!): Int @cacheTag(format: "") @cacheTag(format: "p {$args.id}") @cacheTag(format: "p-{$args.id}\t") @cacheTag(format: "p\n") @cacheTag(format: "ü-{$args.id}") }"#
        ),
        [
            invalid("", "it is empty, and Hive Router can't send an empty cache tag"),
            invalid("p {$args.id}", &unsendable("a space")),
            invalid("p-{$args.id}\t", &unsendable(r#""\t" (U+0009)"#)),
            invalid("p\n", &unsendable(r#""\n" (U+000A)"#)),
            invalid("ü-{$args.id}", &unsendable(r#""ü" (U+00FC)"#)),
        ]
    );
    assert_eq!(
        codes(r#"type Query { p: P } type P @key(fields: "id") @cacheTag(format: "p {$key.id}") { id: ID! }"#),
        ["CACHE_TAG_INVALID_FORMAT"]
    );
    // Any other printable ASCII is fine: some CDN header takes it, and values are runtime data.
    let a = format!(
        r#"{}
      type Query {{ p(id: ID!): Int @cacheTag(format: "p,q;r=s/t:u~!#{{ $args.id }}") }}"#,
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

#[test]
fn args_go_through_input_objects() {
    let a = format!(
        r#"{}
      input Filter {{ id: ID! page: Page }}
      extend input Filter {{ owner: Page }}
      input Page {{ size: Int }}
      type Query {{ item(filter: Filter!): String @cacheTag(format: "item-{{$args.filter.id}}-{{$args.filter.page.size}}-{{$args.filter.owner.size}}") }}"#,
        link("v2.12", r#"["@key", "@cacheTag"]"#)
    );
    let sdl = compose(&[("a", &a)]).unwrap();
    assert!(
        sdl.contains("item-{$args.filter.id}-{$args.filter.page.size}-{$args.filter.owner.size}"),
        "{sdl}"
    );

    assert_eq!(
        errors(
            r#"
            input Filter { id: ID! page: Page }
            input Page { size: Int }
            type Query {
                item(filter: Filter!): String
                    @cacheTag(format: "a-{$args.filter.nope}")
                    @cacheTag(format: "b-{$args.filter.page}")
                    @cacheTag(format: "c-{$args.filter.id.x}")
            }"#
        ),
        [
            r#"cacheTag format "a-{$args.filter.nope}" on field "Query.item" is invalid: "$args.filter.nope" references "nope", which is not a field of "Filter""#,
            r#"cacheTag format "b-{$args.filter.page}" on field "Query.item" is invalid: "$args.filter.page" ends on "page" of type "Page", which is not a scalar or enum"#,
            r#"cacheTag format "c-{$args.filter.id.x}" on field "Query.item" is invalid: "$args.filter.id.x" goes through "id" of type "ID", which is not an input object type"#,
        ]
    );
}

/// Hive Router can't read a field from a list, so such a tag would never be built.
#[test]
fn paths_do_not_go_through_lists() {
    let sdl = r#"
        type Loc { id: ID! }
        input Filter { id: ID! }
        type Item @key(fields: "locs { id }") @cacheTag(format: "item-{$key.locs.id}") { locs: [Loc!]! }
        type Query { item(filters: [Filter!]): Item @cacheTag(format: "items-{$args.filters.id}") }"#;
    assert_eq!(
        errors(sdl),
        [
            r#"cacheTag format "item-{$key.locs.id}" on type "Item" is invalid: "$key.locs.id" goes through "locs", which is a list"#,
            r#"cacheTag format "items-{$args.filters.id}" on field "Query.item" is invalid: "$args.filters.id" goes through "filters", which is a list"#,
        ]
    );
    assert_eq!(
        codes(sdl),
        [
            "CACHE_TAG_INVALID_FORMAT_ARGUMENT_ON_ENTITY",
            "CACHE_TAG_INVALID_FORMAT_ARGUMENT_ON_ROOT_FIELD",
        ]
    );
}
