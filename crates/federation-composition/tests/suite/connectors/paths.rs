use super::*;

fn compose(posts: &str, others: &[(&str, &str)]) -> CompositionResult {
    let services: Vec<_> = (!posts.is_empty()).then_some(("posts", posts)).into_iter()
        .chain(others.iter().copied())
        .map(|(name, body)| {
            let connect = if name == "posts" {
                r#"@link(url: "https://specs.apollo.dev/connect/v0.4", import: ["@connect"])"#
            } else {
                ""
            };
            service(name, graphql(&format!(r#"
                extend schema @link(url: "https://specs.apollo.dev/federation/v2.13",
                  import: ["@key", "@shareable", "@external", "@requires", "@provides", "@override", "@interfaceObject"])
                {connect}
                {body}
            "#)))
        })
        .collect();
    compose_services(&services, None)
}

fn unreachable(path: &str) -> ErrorMatcher {
    ErrorMatcher::new()
        .code("SATISFIABILITY_ERROR")
        .message_containing(path)
}

#[test]
fn root_connectors_do_not_resolve_representations() {
    // rover 2.14.1 accepts this because apollo's v0.4 expander copies keys as resolvable.
    // hive router cannot fetch b's product for a's representation.
    let result = compose(
        r#"
        type Query {
          a: Product @connect(http: {GET: "https://example.com/a"}, selection: "id")
          b: Product @connect(http: {GET: "https://example.com/b"}, selection: "id color")
        }
        type Product @key(fields: "id", resolvable: false) { id: ID! color: String }
    "#,
        &[],
    );
    assert_errors_equal(&result, &[unreachable("a {\n    color")]);
}

#[test]
fn nested_provides_are_local_to_each_landing() {
    // rover 2.14.1 accepts nested_prov, but hive router cannot use left's color on right
    for fields in ["left: Item right: Item", "right: Item left: Item"] {
        for (selection, extra) in [
            ("left { id color } right { id }", ""),
            ("left { id color } right { id name }", "name: String"),
        ] {
            let result = compose(
                &format!(
                    r#"
                type Query {{ a: Pair @connect(http: {{GET: "https://example.com/a"}}, selection: "{selection}") }}
                type Pair {{ {fields} }}
                type Item {{ id: ID! color: String {extra} }}
            "#
                ),
                &[],
            );
            let mut errors = vec![unreachable("right {\n      color")];
            if !extra.is_empty() {
                errors.push(unreachable("left {\n      name"));
            }
            assert_errors_equal(&result, &errors);
        }
    }
}

#[test]
fn nested_provides_in_a_regular_subgraph_of_a_connector_composition() {
    let regular = [
        (
            "a",
            r#"
            type Query { compareStock: StockComparison @provides(fields: "early { color }") }
            type StockComparison { early: Stock late: Stock }
            type Stock @key(fields: "id") { id: ID! color: String @external }
        "#,
        ),
        (
            "b",
            r#"
            type Stock @key(fields: "id", resolvable: false) { id: ID! color: String @shareable }
            type Query { x: Stock }
        "#,
        ),
    ];
    // NOTE(port): keep upstream's visited-path behavior for ordinary subgraphs
    assert_composition_success(&compose("", &regular));
    let result = compose(r#"type Query { ping: Int @connect(selection: "$(1)") }"#, &regular);
    assert_errors_equal(&result, &[unreachable("late {\n      color")]);
}

#[test]
fn requires_needs_a_resolvable_return_path() {
    // rover 2.14.1 and hive router both reject req_nokey and req_two_hops
    let no_key = compose(
        r#"
        type Query { a: Product @connect(http: {GET: "https://example.com/a"}, selection: "id color") }
        type Product { id: ID! @shareable color: String }
    "#,
        &[(
            "catalog",
            r#"
        type Product @key(fields: "id") { id: ID! @shareable color: String @external visible: Boolean @requires(fields: "color") }
    "#,
        )],
    );
    let two_hops = compose(
        r#"
        type Query { a: Product @connect(http: {GET: "https://example.com/a"}, selection: "id color") }
        type Product @key(fields: "id", resolvable: false) { id: ID! color: String }
    "#,
        &[
            (
                "catalog",
                r#"type Product @key(fields: "id") { id: ID! sku: String @shareable }"#,
            ),
            (
                "third",
                r#"type Product @key(fields: "sku") { sku: String! @shareable color: String @external visible: Boolean @requires(fields: "color") }"#,
            ),
        ],
    );
    for result in [no_key, two_hops] {
        assert_errors_equal(
            &result,
            &[unreachable(
                r#"cannot satisfy @require conditions on field "Product.visible"."#,
            )],
        );
    }
}

#[test]
fn connector_errors_list_failed_keys_before_missing_keys() {
    // rover 2.14.1 lists the field connector's name before its implicit sku key
    let result = compose(
        r#"
        type Query {
          a: Product @connect(http: {GET: "https://example.com/a"}, selection: "id")
          b: Product @connect(http: {GET: "https://example.com/b"}, selection: "id sku")
        }
        type Product {
          id: ID!
          sku: String!
          name: String @connect(http: {GET: "https://example.com/{$this.sku}"}, selection: "$")
        }
    "#,
        &[],
    );
    assert_errors_equal(
        &result,
        &[
            unreachable("a {\n    name"),
            unreachable(
                r#"cannot find field "Product.sku".
  - cannot move to subgraph "posts" using @key(fields: "sku") of "Product", the key field(s) cannot be resolved from subgraph "posts".
  - cannot move to subgraph "posts", which has field "Product.sku", because type "Product" has no @key defined in subgraph "posts"."#,
            ),
        ],
    );
}

#[test]
fn no_input_field_connector_uses_typename() {
    // rover 2.14.1 and hive router resolve extra with the v0.4 singleton key
    assert_composition_success(&compose(
        r#"
        type Query { a: Product @connect(http: {GET: "https://example.com/a"}, selection: "id") }
        type Product { id: ID! extra: String @connect(http: {GET: "https://example.com/static"}, selection: "$") }
    "#,
        &[],
    ));
}

#[test]
fn batch_entity_connector() {
    // rover 2.14.1 and hive router resolve name via $batch.id
    assert_composition_success(&compose(
        r#"
        type Product @key(fields: "id")
          @connect(http: {POST: "https://example.com/batch", body: "ids: $batch.id"}, selection: "id name") {
          id: ID! name: String
        }
    "#,
        &[(
            "catalog",
            r#"type Query { a: Product } type Product @key(fields: "id") { id: ID! }"#,
        )],
    ));
}

#[test]
fn interface_object_entity_connector() {
    // rover 2.14.1 and hive router resolve views on book through media
    assert_composition_success(&compose(
        r#"
        type Media @key(fields: "id") @interfaceObject
          @connect(http: {GET: "https://example.com/m/{$this.id}"}, selection: "id views") { id: ID! views: Int }
    "#,
        &[(
            "catalog",
            r#"
        type Query { media: [Media] }
        interface Media @key(fields: "id") { id: ID! title: String }
        type Book implements Media @key(fields: "id") { id: ID! title: String }
    "#,
        )],
    ));
}

#[test]
fn literal_typename_identifies_an_interface_implementation() {
    // rover 2.14.1 and hive router reach book's price via the literal typename
    assert_composition_success(&compose(
        r#"
        type Query { node: Node @connect(http: {GET: "https://example.com/n"}, selection: "__typename: $(\"Book\") id title") }
        interface Node { id: ID! }
        type Book implements Node @key(fields: "id", resolvable: false) { id: ID! title: String }
    "#,
        &[("catalog", r#"type Book @key(fields: "id") { id: ID! price: Int }"#)],
    ));
}

#[test]
fn several_graphs_can_reach_one_entity_connector() {
    // rover 2.14.1 and hive router resolve name from either product root
    assert_composition_success(&compose(
        r#"
        type Product @key(fields: "id")
          @connect(http: {GET: "https://example.com/p/{$this.id}"}, selection: "id name") { id: ID! name: String }
    "#,
        &[
            (
                "catalog",
                r#"type Query { a: Product } type Product @key(fields: "id") { id: ID! price: Int }"#,
            ),
            (
                "third",
                r#"type Query { b: Product } type Product @key(fields: "id") { id: ID! stock: Int }"#,
            ),
        ],
    ));
}

#[test]
fn connectors_can_override_a_regular_graph() {
    // rover 2.14.1 and hive router accept both immediate and progressive overrides
    for label in ["", r#", label: "percent(50)""#] {
        assert_composition_success(&compose(
            &format!(
                r#"
            type Query {{ a: Product @connect(http: {{GET: "https://example.com/a"}}, selection: "id name") }}
            type Product @key(fields: "id")
              @connect(http: {{GET: "https://example.com/p/{{$this.id}}"}}, selection: "id name") {{
              id: ID! name: String @override(from: "catalog"{label})
            }}
        "#
            ),
            &[(
                "catalog",
                r#"type Query { b: Product } type Product @key(fields: "id") { id: ID! name: String }"#,
            )],
        ));
    }
}
