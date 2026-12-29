//! Diagnostics for connector declarations and mappings.

use super::*;

/// Invalid abstract output types identify the failing connector, not just the subgraph.
#[test]
fn expansion_errors_name_the_connector() {
    let compose = |typename: &str| {
        let body = format!(
            r#"
            type Query {{
              book: Product
                @connect(http: {{GET: "https://example.com/book"}}, selection: """__typename: $("Book") id""")
              search: [Product]
                @connect(http: {{GET: "https://example.com/search"}}, selection: """__typename: {typename} id""")
            }}
            interface Product {{ id: ID! }}
            type Book implements Product {{ id: ID! }}
            "#
        );
        compose_services(&[connector("v2.13", "v0.4", "", &body)], None)
    };
    let error = ErrorMatcher::new().message_containing("Query.search");
    assert_results([
        ("from the response", compose("type"), Some(error.clone())),
        ("typo", compose(r#"$("Boook")"#), Some(error)),
    ]);
}

/// Report each invalid header at its own index.
#[test]
fn every_invalid_header_is_reported() {
    let body = r#"
        type Query {
          price: Int @connect(
            http: {
              GET: "https://example.com/price"
              headers: [{name: "x api key", value: "secret"}, {name: "x tenant id", value: "hive"}]
            }
            selection: "$"
          )
        }
    "#;
    let error = |header: &str| ErrorMatcher::new().code("INVALID_HEADER").message_containing(header);
    assert_errors_equal(
        compose_services(&[connector("v2.13", "v0.4", "", body)], None),
        &[error("http.headers[0]"), error("http.headers[1]")],
    );
}

/// A missing header name is a header error at the index of the incomplete declaration.
#[test]
fn a_header_without_a_name_is_an_invalid_header() {
    let body = r#"
        type Query {
          price: Int @connect(
            http: {
              GET: "https://example.com/price"
              headers: [{name: "x-api-key", value: "secret"}, {value: "hive"}]
            }
            selection: "$"
          )
        }
    "#;
    assert_errors_equal(
        compose_services(&[connector("v2.13", "v0.4", "", body)], None),
        &[ErrorMatcher::new()
            .code("INVALID_HEADER")
            .message_containing("http.headers[1]")],
    );
}

#[test]
fn header_errors_include_the_index_for_sources_and_single_headers() {
    let body = r#"
        @connect__source(name: "api", http: {baseURL: "https://example.com", headers: [
          {name: null, value: "value"}
          {name: 12, from: "x"}
          {name: "x-city", value: "Orléans"}
          {name: "x-id", value: "{$args.id}"}
        ]})
        type Query {
          price: Int @connect(source: "api", http: {GET: "/price", headers: {name: INVALID, value: "x"}}, selection: "$")
        }
    "#;
    let error = |path: &str| ErrorMatcher::new().code("INVALID_HEADER").message_containing(path);
    assert_errors_equal(
        compose_services(&[connector("v2.13", "v0.4", "", body)], None),
        &[
            error("http.headers[0].name"),
            error("http.headers[1].name"),
            error("http.headers[2].value"),
            error("http.headers[3].value"),
            error("`@connect` on `Query.price`: http.headers[0].name"),
        ],
    );
}

/// A group selection on a field of an unknown type identifies the missing type.
#[test]
fn a_misspelled_type_is_named() {
    let body = r#"
        type Query {
          product: Product @connect(http: {GET: "https://example.com/product"}, selection: "id author { name }")
        }
        type Product { id: ID! author: Persn }
        type Person { name: String }
    "#;
    assert_errors_contain(
        compose_services(&[connector("v2.13", "v0.4", "", body)], None),
        &[ErrorMatcher::new()
            .code("MISSING_SCHEMA_TYPE")
            .message_containing("Persn")],
    );
}

/// Composes a subgraph whose only connector is `Query.products`.
fn compose_products(arguments: &str, connect: &str, types: &str) -> CompositionResult {
    let body = format!(
        r#"
        type Query {{ products{arguments}: [ID] @connect({connect}, selection: "$") }}
        {types}
        "#
    );
    compose_services(&[connector("v2.13", "v0.4", "", &body)], None)
}

/// Method arguments in request expressions must fit their parameter types.
#[test]
fn method_arguments_are_type_checked() {
    let compose = |mapping: &str| {
        let connect = format!(r#"http: {{GET: "https://example.com/products/{{{mapping}}}"}}"#);
        compose_products("(page: Int!, ids: [ID!]!)", &connect, "")
    };
    let error = ErrorMatcher::new().code("INVALID_URL");
    assert_results(
        [
            ("$args.page->add('1')", Some(error.clone())),
            ("$args.page->add(1)", None),
            ("$args.ids->filter(1)->size", Some(error)),
            ("$args.ids->filter(@->eq('1'))->size", None),
        ]
        .map(|(mapping, expected)| (mapping, compose(mapping), expected)),
    );
}

/// What: a selection can only call methods that exist. The spec reports a mapping that is not valid as
/// `INVALID_SELECTION`.
///
/// How: misspells `->first` before a group selection, and `->trim` on a single field. In Connect v0.4,
/// composition must fail with an error that names the misspelled method. With the right names, both have
/// to compose. In v0.3, whose selections are not type-checked, the misspelled ones still compose.
///
/// Why it fails: `shape` in `connectors/mapping/shape.rs` returns `Unknown` for a method that does not
/// exist, and a selection accepts `Unknown`. Both mistakes compose, although the method always fails
/// when it is evaluated. In `http`, `errors` and `isSuccess`, an unknown method is already an error.
#[test]
fn unknown_methods_in_a_selection_are_reported() {
    let compose = |federation, version, selection: &str| {
        let body = format!(
            r#"
            type Query {{
              product: Product @connect(http: {{GET: "https://example.com/products"}}, selection: "{selection}")
            }}
            type Product {{ id: ID! name: String }}
            "#
        );
        compose_services(&[connector(federation, version, "", &body)], None)
    };
    let error = |method: &str| Some(ErrorMatcher::new().code("INVALID_SELECTION").message_containing(method));
    let mut cases = Vec::new();
    for (selection, expected) in [
        ("$.results->frist { id name }", error("->frist")),
        ("$.results->first { id name }", None),
        ("id name: name->tirm", error("->tirm")),
        ("id name: name->trim", None),
    ] {
        cases.push((format!("v0.3 {selection}"), compose("v2.12", "v0.3", selection), None));
        cases.push((
            format!("v0.4 {selection}"),
            compose("v2.13", "v0.4", selection),
            expected,
        ));
    }
    assert_results(cases);
}

/// Reading an input field with `->get` keeps its type, like `$args.filter.label` does.
#[test]
fn get_keeps_the_type_of_an_input_field() {
    let types = "input Filter { label: String! range: Range! } input Range { unit: String! }";
    let cases = [
        r#"errors: {message: "$args.filter->get('label')"}"#,
        r#"errors: {message: "$args.filter->get('range').unit"}"#,
        r#"errors: {extensions: "$args.filter->get('range')"}"#,
    ];
    assert_results(cases.map(|errors| {
        let connect = format!(r#"http: {{GET: "https://example.com"}}, {errors}"#);
        (errors, compose_products("(filter: Filter!)", &connect, types), None)
    }));
}

/// Literal header text must be valid in an outgoing HTTP header.
#[test]
fn header_values_are_checked() {
    let compose = |value: &str| {
        let connect = format!(
            r#"http: {{GET: "https://example.com/products", headers: [{{name: "x-city", value: "{value}"}}]}}"#
        );
        compose_products("", &connect, "")
    };
    let error = ErrorMatcher::new().code("INVALID_HEADER");
    assert_results([
        ("accent", compose("Orléans"), Some(error.clone())),
        ("control character", compose(r"Orleans\u0001"), Some(error)),
        ("plain text", compose("Orleans"), None),
        ("template whitespace", compose(r"Or\nle\tans"), None),
    ]);
}
