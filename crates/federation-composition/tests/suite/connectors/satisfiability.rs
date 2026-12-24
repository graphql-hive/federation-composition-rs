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
fn failed_expansion_does_not_suppress_auth_errors() {
    let posts = connector(
        "v2.13",
        "v0.4",
        "",
        r#"type Query { a: Int @connect(selection: "$(1)") }"#,
    );
    let catalog = service(
        "catalog",
        graphql(
            r#"
        extend schema @link(url: "https://specs.apollo.dev/federation/v2.13", import: ["@key", "@authenticated"])
        type Query { product: Product }
        type Product @key(fields: "id") { id: ID! color: String @authenticated }
    "#,
        ),
    );
    // this graph's name collides with the synthetic graph for query.a
    let inventory = service(
        "posts_Query_a_0",
        graphql(
            r#"
        extend schema @link(url: "https://specs.apollo.dev/federation/v2.13", import: ["@key", "@external", "@requires"])
        type Product @key(fields: "id") {
          id: ID!
          color: String @external
          visible: Boolean @requires(fields: "color")
        }
    "#,
        ),
    );
    let result = compose_services(&[posts, catalog, inventory], None);
    assert_errors_equal(
        &result,
        &[
            ErrorMatcher::new()
                .code("SATISFIABILITY_ERROR")
                .message_containing("connector subgraph name collision"),
            ErrorMatcher::new()
                .code("MISSING_TRANSITIVE_AUTH_REQUIREMENTS")
                .message_containing("Product.visible"),
        ],
    );
}

#[test]
fn compilation_reports_each_directive_without_satisfiability() {
    // rover 2.14.1 reports the source first, then both methodless requests
    let posts = connector(
        "v2.13",
        "v0.4",
        "",
        r#"
        @connect__source(name: "api", http: {baseURL: "ftp://example.com"})
        type Query {
          a: String @connect(http: {}, selection: "$")
          b: String @connect(http: {}, selection: "$")
        }
    "#,
    );
    let expected = [
        ErrorMatcher::new()
            .code("INVALID_URL_SCHEME")
            .message_containing(r#"[posts] `@connect__source(name: "api")`"#),
        ErrorMatcher::new()
            .code("MISSING_HTTP_METHOD")
            .message_containing("[posts] `@connect` on `Query.a`"),
        ErrorMatcher::new()
            .code("MISSING_HTTP_METHOD")
            .message_containing("[posts] `@connect` on `Query.b`"),
    ];
    let errors = hive_federation_composition::__internal::validate::validate_subgraph(posts.clone()).unwrap();
    assert_errors_equal(errors, &expected);
    let result = compose_services(
        &[posts],
        Some(InternalOptions {
            disable_validation_rules: Some(vec!["SatisfiabilityRule".into()]),
        }),
    );
    assert_errors_equal(&result, &expected);
}

#[test]
fn runtime_errors_use_local_directive_names_and_source_order() {
    let posts = connector(
        "v2.13",
        "v0.4",
        r#", as: "rest""#,
        r#"
        @rest__source(name: "api", http: {baseURL: "api/{$config.version}"})
        type Query {
          a: String @rest(source: "api", selection: "$", http: {
            GET: "/a", headers: [{name: "proxy-connection", value: "close"}]
          })
        }
        "#,
    );
    assert_errors_equal(
        compose_services(&[posts], None),
        &[
            ErrorMatcher::new()
                .code("INVALID_URL")
                .message_containing(r#"`@rest__source(name: "api")` on schema: http.baseURL"#),
            ErrorMatcher::new()
                .code("INVALID_HEADER")
                .message_containing("`@rest` on `Query.a`: http.headers[0].name"),
        ],
    );
}

#[test]
fn connector_errors_precede_ordinary_errors_across_subgraphs() {
    let posts = connector(
        "v2.13",
        "v0.4",
        r#", import: [{name: "@connect", as: "@fetch"}]"#,
        r#"
        schema { query: Root }
        type Root { a: Int @fetch(source: "api", http: {GET: "/a"}, selection: "$") }
        "#,
    );
    let catalog = service("catalog", graphql("type Query { product: Missing }"));
    let mut reviews = connector("v2.13", "v0.4", "", "type Query { rating: Int }");
    reviews.name = "reviews".into();
    // rover reports both connector errors but not the missing type or the source import warning
    for graphs in [
        [catalog.clone(), posts.clone(), reviews.clone()],
        [posts, reviews, catalog],
    ] {
        assert_errors_equal(
            compose_services(&graphs, None),
            &[
                ErrorMatcher::new()
                    .code("NO_SOURCES_DEFINED")
                    .message_containing("[posts] `@fetch` on `Root.a`"),
                ErrorMatcher::new()
                    .code("CONNECTORS_UNRESOLVED_FIELD")
                    .message_containing("[reviews] `Query.rating`"),
            ],
        );
    }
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

/// A type connector must read a field of `$this` or `$batch` to identify the object to load.
#[test]
fn a_connector_on_a_type_needs_an_input() {
    let compose = |federation, version, url: &str| {
        let body = format!(
            r#"
            type Query {{
              store: Store @connect(http: {{GET: "https://example.com/store"}}, selection: "name")
            }}
            type Store @connect(http: {{GET: "{url}"}}, selection: "openingHours") {{
              name: String
              openingHours: String
            }}
            "#
        );
        compose_services(&[connector(federation, version, "", &body)], None)
    };
    let error = ErrorMatcher::new()
        .code("SATISFIABILITY_ERROR")
        .message_containing("`@connect` on `Store`");
    let mut cases = Vec::new();
    for (federation, version) in [("v2.11", "v0.2"), ("v2.12", "v0.3"), ("v2.13", "v0.4")] {
        cases.push((
            format!("{version} same URL"),
            compose(federation, version, "https://example.com/hours"),
            Some(error.clone()),
        ));
        cases.push((
            format!("{version} with $this.name"),
            compose(federation, version, "https://example.com/hours/{$this.name}"),
            None,
        ));
    }
    assert_results(cases);
}

#[test]
fn a_type_connector_can_read_its_key_in_the_selection() {
    let body = r#"
        type Query {
          store: Store @connect(http: {GET: "https://example.com/store"}, selection: "name")
        }
        type Store @connect(http: {GET: "https://example.com/hours"}, selection: "name: $this.name openingHours") {
          name: String
          openingHours: String
        }
    "#;
    assert_composition_success(&compose_services(&[connector("v2.13", "v0.4", "", body)], None));
}
