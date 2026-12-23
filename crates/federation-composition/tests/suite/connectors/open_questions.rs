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

/// What: a connector on a type has to read `$this` or `$batch`, because otherwise it can't tell which
/// object to load. The spec requires connectors with `entity: true` to use their arguments, and does
/// not allow `entity: false` on a type.
///
/// How: only the connector of `Store` returns `openingHours`, and it always requests the same URL.
/// Every Connect version that allows connectors on types has to report `SATISFIABILITY_ERROR`. As a
/// control, the schema has to compose if the URL contains `$this.name`.
///
/// Why it fails: if the request reads no field of `$this`, `Service::build` in `expand.rs` reports
/// the error in v0.2 and v0.3, but uses `__typename` as the key in v0.4, so the schema composes. The
/// unit test `v04_field_without_input_paths_uses_typename_as_key` expects that key for a connector on
/// a field, but the code uses it for types too.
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
    let error = ErrorMatcher::new().code("SATISFIABILITY_ERROR");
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

/// What: the arguments of mapping methods are type-checked. In the spec, `->add` does math and
/// `->filter` takes a condition, but it doesn't say which error a wrong argument gives. This test
/// assumes `INVALID_URL`, the code for invalid URLs, because the mappings are part of a URL.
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

/// What: the text of a header value is checked. The spec has the code `INVALID_HEADER` for invalid
/// headers, but doesn't say which characters are valid. This test assumes visible ASCII characters,
/// spaces and tabs.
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
