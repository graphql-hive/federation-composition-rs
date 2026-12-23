//! Errors that are reported, but don't tell the user what to fix.
//!
//! These tests fail at `fe9a9fc`.

use super::*;

/// What: an error found by the expansion names its connector, like every other connector error.
///
/// How: each schema has a valid connector and a broken one, `Query.search`, so the name of the
/// subgraph does not say which one to fix. One takes `__typename` from the response, the other has a
/// typo in it. The spec only allows a literal that names a possible type. So both have to be rejected,
/// with an error that contains `Query.search`.
///
/// Why it fails: `expand_subgraphs` in `satisfiablity/connectors.rs` ignores
/// `ExpansionError::connector_index`, and only prints the subgraph and the reason:
/// - `[posts] Product output needs a statically known __typename`
/// - `[posts] Boook is not a member of Product in the connector subgraph`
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

/// What: every invalid header of a connector is reported at once.
///
/// How: sets two headers whose names contain spaces, and expects one `INVALID_HEADER` for each.
///
/// Why it fails: `validate_headers` in `models.rs` collects the headers into a `Result`, which stops
/// at the first error. Only `http.headers[0]` is reported, and the second header fails on the next
/// run.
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

/// What: a header without a name is an `INVALID_HEADER` error, which is the spec's code for invalid
/// headers. Like the other header errors, it says which header is wrong.
///
/// How: the second of two headers has a `value` but no `name`.
///
/// Why it fails: `HeaderArguments` in `models.rs` requires `name`, so decoding the directive fails
/// before `validate_headers` runs. The user gets the decoder's own message, `GRAPHQL_ERROR` (missing
/// field `name`), which mentions neither `headers` nor the position.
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

/// What: the error for a misspelled type name contains that name.
///
/// How: `Product.author` has the type `Persn` instead of `Person`. The same mistake in a subgraph
/// without connectors gives `INVALID_GRAPHQL` (Unknown type Persn).
///
/// Why it fails: `validate_subgraph` runs connector validation first and returns if it finds errors.
/// The mapping selects fields of `author`, whose type is not a known object, so the only error is
/// `GROUP_SELECTION_IS_NOT_OBJECT` (Product.author is not an object and cannot have a group
/// selection).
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
        &[ErrorMatcher::new().message_containing("Persn")],
    );
}
