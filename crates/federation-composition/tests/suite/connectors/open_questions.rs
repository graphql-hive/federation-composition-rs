//! Behavior that could be intended, although neither the code nor the README says so.
//!
//! These tests fail at `fe9a9fc`, because they assume that it is not intended. If it is, remove the
//! test and describe the behavior in the README.

use super::*;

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

/// What: a connector on a type does not have to read a field of `$this`. The spec does not ask for
/// that, and in Connect v0.4 such a connector composes.
///
/// How: the connector of `Store` always requests the same URL. The schema has to compose with every
/// Connect version that allows connectors on types.
///
/// Why it fails: `Service::build` in `expand.rs` derives the key of the type from the fields of
/// `$this` that the request reads. If there are none, it uses `__typename` in v0.4, but reports
/// `SATISFIABILITY_ERROR` (entity connector has no statically known key fields) in v0.2 and v0.3.
#[test]
fn a_connector_on_a_type_can_ignore_this() {
    let body = r#"
        type Query {
          store: Store @connect(http: {GET: "https://example.com/store"}, selection: "name openingHours")
        }
        type Store @connect(http: {GET: "https://example.com/hours"}, selection: "openingHours") {
          name: String
          openingHours: String
        }
    "#;
    assert_results(
        [("v2.11", "v0.2"), ("v2.12", "v0.3"), ("v2.13", "v0.4")].map(|(federation, version)| {
            let result = compose_services(&[connector(federation, version, "", body)], None);
            (version, result, None)
        }),
    );
}

/// What: the arguments of mapping methods are type-checked. In the spec, `->add` does math and
/// `->filter` takes a condition. A URL that uses them wrongly is an `INVALID_URL` error.
///
/// How: adds a string to a number, and filters a list with a number instead of a condition. As a
/// control, the same calls with valid arguments must compose.
///
/// Why it fails: `method_shape` in `mapping/shape.rs` returns a number for every `->add` and a list
/// for every `->filter`, whatever their arguments are. Both mistakes compose.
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

/// What: a header value can only contain visible ASCII characters, spaces and tabs. Others are an
/// `INVALID_HEADER` error, which is the spec's code for invalid headers.
///
/// How: sets a header to a value with an accent, and to one with a control character. As a control, a
/// plain value must compose.
///
/// Why it fails: `compile_headers` in `models.rs` parses the value as a template, but never checks the
/// text of that template. Both schemas compose, although `http::HeaderValue::from_str` refuses these
/// values.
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
    ]);
}
