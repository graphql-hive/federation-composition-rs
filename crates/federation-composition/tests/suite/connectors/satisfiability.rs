use super::*;

#[test]
fn a_sibling_connector_cannot_supply_a_missing_field() {
    // rover 2.14.1 rejects a { name }; both other connectors give the same no-key reason
    let posts = connector(
        "v2.13",
        "v0.4",
        "",
        r#"
        type Query {
          a: Product @connect(http: {GET: "https://example.com/a"}, selection: "id")
          b: Product @connect(http: {GET: "https://example.com/b"}, selection: "id name")
          c: Product @connect(http: {GET: "https://example.com/c"}, selection: "id name")
        }
        type Product { id: ID! name: String }
        "#,
    );
    let result = compose_services(&[posts], None);
    assert_errors_equal(&result, &[ErrorMatcher::new().code("SATISFIABILITY_ERROR").message(normalize_error_message!(r#"
        The following supergraph API query:
        {
          a {
            name
          }
        }
        cannot be satisfied by the subgraphs because:
        - from subgraph "posts":
          - cannot find field "Product.name".
          - cannot move to subgraph "posts", which has field "Product.name", because type "Product" has no @key defined in subgraph "posts".
    "#))]);
}

#[test]
fn entity_connectors_have_independent_keys() {
    // rover 2.14.1 rejects both sku and name: catalog can only reach the id connector
    let posts = connector(
        "v2.13",
        "v0.4",
        "",
        r#"
        type Product @federation__key(fields: "id") @federation__key(fields: "sku")
          @connect(http: {GET: "https://example.com/{$this.id}"}, selection: "id")
          @connect(http: {GET: "https://example.com/{$this.sku}"}, selection: "sku name") {
          id: ID!
          sku: String!
          name: String
        }
        "#,
    );
    let catalog = service(
        "catalog",
        graphql(
            r#"
        extend schema @link(url: "https://specs.apollo.dev/federation/v2.13", import: ["@key"])
        type Query { a: Product }
        type Product @key(fields: "id") { id: ID! }
    "#,
        ),
    );
    let result = compose_services(&[posts, catalog], None);
    let expected = ["sku", "name"].map(|field| ErrorMatcher::new().code("SATISFIABILITY_ERROR").message(format!(
        r#"The following supergraph API query:
{{
  a {{
    {field}
  }}
}}
cannot be satisfied by the subgraphs because:
- from subgraph "catalog":
  - cannot find field "Product.{field}".
  - cannot move to subgraph "posts" using @key(fields: "sku") of "Product", the key field(s) cannot be resolved from subgraph "catalog".
- from subgraph "posts":
  - cannot find field "Product.{field}".
  - cannot move to subgraph "posts" using @key(fields: "sku") of "Product", the key field(s) cannot be resolved from subgraph "posts"."#
    )));
    assert_errors_equal(&result, &expected);
}

#[test]
fn a_field_connector_can_use_a_key_selected_by_both_roots() {
    // rover 2.14.1 accepts both paths to name via the implicit id key without @shareable
    let posts = connector(
        "v2.13",
        "v0.4",
        "",
        r#"
        type Query {
          a: Product @connect(http: {GET: "https://example.com/a"}, selection: "id")
          b: Product @connect(http: {GET: "https://example.com/b"}, selection: "id")
        }
        type Product {
          id: ID!
          name: String @connect(http: {GET: "https://example.com/{$this.id}"}, selection: "$")
        }
        "#,
    );
    let result = compose_services(&[posts], None);
    let sdl = assert_composition_success(&result).supergraph_sdl();
    assert!(!sdl.contains("CONNECTOR_"));
    assert!(!sdl.contains("posts_Query_"));
}

#[test]
fn a_non_resolvable_root_cannot_supply_required_fields_after_an_entity_move() {
    // rover 2.14.1 accepts visible: the incoming representation can include color
    let posts = connector(
        "v2.13",
        "v0.4",
        "",
        r#"
        type Query { a: Product @connect(http: {GET: "https://example.com/a"}, selection: "id color") }
        type Product @federation__key(fields: "id", resolvable: false) { id: ID! color: String }
        "#,
    );
    let catalog = service(
        "catalog",
        graphql(
            r#"
        extend schema @link(url: "https://specs.apollo.dev/federation/v2.13")
        type Product @federation__key(fields: "id") {
          id: ID!
          color: String @federation__external
          visible: Boolean @federation__requires(fields: "color")
        }
        "#,
        ),
    );
    // apollo's v0.4 expander copies the key onto the root as resolvable. hive router
    // cannot use the root connector to fetch color for the catalog entity.
    let result = compose_services(&[posts, catalog], None);
    assert_errors_equal(
        &result,
        &[ErrorMatcher::new()
            .code("SATISFIABILITY_ERROR")
            .message_containing(r#"cannot satisfy @require conditions on field "Product.visible"."#)],
    );
}

#[test]
fn compilation_diagnostics_are_composition_errors() {
    // rover 2.14.1 rejects the methodless request and the ftp source with these codes
    for (body, code) in [
        (
            r#"type Query { a: String @connect(http: {}, selection: "$") }"#,
            "MISSING_HTTP_METHOD",
        ),
        (
            r#"@connect__source(name: "api", http: {baseURL: "ftp://example.com"})
            type Query { a: String @connect(source: "api", http: {GET: "/a"}, selection: "$") }"#,
            "INVALID_URL_SCHEME",
        ),
    ] {
        let result = compose_services(&[connector("v2.13", "v0.4", "", body)], None);
        assert_errors_equal(&result, &[ErrorMatcher::new().code(code).message_containing("[posts]")]);
    }
}
