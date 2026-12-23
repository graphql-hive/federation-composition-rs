//! Mappings with alternatives: `->match`, `??`, and spreads of them.
//!
//! These tests fail at `fe9a9fc`.

use super::*;

/// Composes a subgraph whose only connector is `Query.item`.
fn compose_item(output: &str, selection: &str, types: &str) -> CompositionResult {
    let body = format!(
        r#"
        type Query {{
          item: {output} @connect(http: {{GET: "https://example.com/item"}}, selection: """{selection}""")
        }}
        {types}
        "#
    );
    compose_services(&[connector("v2.13", "v0.4", "", &body)], None)
}

/// What: a field that only some `->match` arms select is still part of the connector's output. For
/// the other arms it is null, as the spec says for a nullable field without a value.
///
/// How: `product` maps `price` only for active products. `products` always maps it, so composition
/// has to check that `{ product { price } }` can be fetched.
///
/// Why it fails: validation and expansion follow different rules. `walk_selection` in
/// `validation/selection.rs` counts `price` as resolved if any arm selects it. `add_output` in
/// `expand.rs` keeps it only if every arm does, so the synthetic subgraph of `Query.product` has no
/// `Product.price`. Composition reports `SATISFIABILITY_ERROR` (cannot find field "Product.price").
///
/// Without `products` the schema composes and the missing field goes unnoticed. The unit test
/// `a_field_of_some_alternatives_is_in_the_output` in `expand/tests.rs` covers that.
#[test]
fn a_field_can_be_missing_from_some_alternatives() {
    let body = r#"
        type Query {
          product: Product @connect(http: {GET: "https://example.com/product"}, selection: """
            id
            ... status->match(["active", $ { price }], [@, {}])
          """)
          products: [Product] @connect(http: {GET: "https://example.com/products"}, selection: "id price")
        }
        type Product { id: ID! price: Int }
    "#;
    let result = compose_services(&[connector("v2.13", "v0.4", "", body)], None);
    assert_composition_success(&result);
}

/// What: every `->match` arm has to fit the type its `__typename` names. The spec lists this as a
/// check of composition.
///
/// How: the `Book` arm selects `titel`, a typo. Composition must fail with an error that names it.
///
/// Why it fails: `walk_selection` in `validation/selection.rs` checks every arm against every
/// possible type, and accepts a type as soon as one arm fits. The `Film` arm also fits `Book`, so
/// the error of the `Book` arm is dropped. The schema composes, although no synthetic subgraph has
/// `Book.title`.
///
/// The test does not check the error code. The corpus case `oneof_two_bad` expects a bad arm without a
/// `__typename` to compose. A fix that rejects those arms too has to change that case.
#[test]
fn every_alternative_must_fit_the_type_it_names() {
    let result = compose_item(
        "Product",
        r#"
        id
        ... kind->match(
          ["book", $ { __typename: $("Book") titel: title }],
          ["film", $ { __typename: $("Film") title }]
        )
        "#,
        "
        interface Product { id: ID! }
        type Book implements Product { id: ID! title: String }
        type Film implements Product { id: ID! title: String }
        ",
    );
    assert_errors_contain(result, &[ErrorMatcher::new().message_containing("titel")]);
}

/// What: a mapping can only select the fields of an interface's implementations or a union's members
/// if it also says which type the object is. The spec requires a `__typename` for that.
///
/// How: both mappings select `title`, which only `Book` and `Film` declare, and have no
/// `__typename`. Composition must fail with an error that names `title`.
///
/// Why it fails: `selection` in `validation/selection.rs` checks the mapping against `Book` and
/// `Film`, which both have a `title`. `add_output` in `expand.rs` then keeps only the fields of the
/// interface itself, and nothing for a union. Both schemas compose, although no synthetic subgraph
/// has `Book.title` or `Film.title`.
///
/// The test does not check the error code.
#[test]
fn member_fields_need_a_typename() {
    let interface = "
        interface Product { id: ID! }
        type Book implements Product { id: ID! title: String }
        type Film implements Product { id: ID! title: String }
    ";
    let union = "
        union Product = Book | Film
        type Book { title: String }
        type Film { title: String }
    ";
    let error = ErrorMatcher::new().message_containing("title");
    assert_results([
        (
            "interface",
            compose_item("Product", "id title", interface),
            Some(error.clone()),
        ),
        ("union", compose_item("Product", "title", union), Some(error)),
    ]);
}

/// What: several spreads can name a type, and each adds its fields only to that type. The spec
/// forbids spreads whose `__typename`s conflict. This test assumes that these don't: an object is
/// either a book or a film, and the two spreads for books agree.
///
/// How: the first mapping has one spread for books and one for films. The second selects both types
/// in one spread, and adds `isbn` to books in another.
///
/// Why it fails: `merge_shape` in `mapping/shape.rs` merges every arm of a spread into every arm of
/// the next without looking at their `__typename`, and the last name wins. The first mapping becomes
/// a single `Film` with the fields of both types: `SELECTED_FIELD_NOT_FOUND` (Book.director is not
/// declared). In the second, films get `isbn` too: `GRAPHQL_ERROR` (no selection alternative matches
/// Film).
#[test]
fn several_spreads_can_name_a_type() {
    let types = "
        interface Product { id: ID! }
        type Book implements Product { id: ID! title: String isbn: String }
        type Film implements Product { id: ID! title: String director: String }
    ";
    let one_spread_per_type = r#"
        id
        ... kind->match(["book", $ { __typename: $("Book") title isbn }])
        ... kind->match(["film", $ { __typename: $("Film") title director }])
    "#;
    let two_spreads_for_books = r#"
        id
        ... kind->match(
          ["book", $ { __typename: $("Book") title }],
          ["film", $ { __typename: $("Film") title director }]
        )
        ... kind->match(["book", $ { __typename: $("Book") isbn }])
    "#;
    assert_results([
        (
            "one spread per type",
            compose_item("Product", one_spread_per_type, types),
            None,
        ),
        (
            "two spreads for books",
            compose_item("Product", two_spreads_for_books, types),
            None,
        ),
    ]);
}

/// What: `value ?? default` is not null when the default isn't, so it can be used where null is not
/// allowed. The spec defines `??` for such defaults.
///
/// How: gives a nullable argument a default in each place that checks the type of a mapping, in both
/// Connect versions that have `??`. As a control, the same argument without a default must still be
/// rejected.
///
/// Why it fails: `shape` in `mapping/shape.rs` keeps every alternative of the left side of `??`,
/// including the null that the operator replaces. `compatible` in `validation/mappings.rs` needs
/// every alternative to fit, so it reports for example `INVALID_ERRORS_MESSAGE` (errors.message:
/// expected a string). For `path`, `compatible` also rejects the empty list.
#[test]
fn a_default_replaces_a_nullable_value() {
    let compose = |federation, version, arguments| {
        let body = format!(
            r#"
            type Query {{
              products(label: String, strict: Boolean, ids: [ID!], filter: Filter): [ID]
                @connect({arguments}, selection: "$")
            }}
            input Filter {{ inStock: Boolean }}
            "#
        );
        compose_services(&[connector(federation, version, "", &body)], None)
    };
    let mut cases = Vec::new();
    for (federation, version) in [("v2.12", "v0.3"), ("v2.13", "v0.4")] {
        for arguments in [
            r#"http: {GET: "https://example.com"}, errors: {message: "$($args.label ?? 'unknown')"}"#,
            r#"http: {GET: "https://example.com"}, errors: {extensions: "$($args.filter ?? {inStock: true})"}"#,
            r#"http: {GET: "https://example.com"}, isSuccess: "$($args.strict ?? true)""#,
            r#"http: {GET: "https://example.com", path: "$($args.ids ?? [])"}"#,
            r#"http: {GET: "https://example.com", queryParams: "$($args.filter ?? {inStock: true})"}"#,
        ] {
            let result = compose(federation, version, arguments);
            cases.push((format!("{version} {arguments}"), result, None));
        }
        cases.push((
            format!("{version} without a default"),
            compose(
                federation,
                version,
                r#"http: {GET: "https://example.com"}, errors: {message: "$args.label"}"#,
            ),
            Some(ErrorMatcher::new().code("INVALID_ERRORS_MESSAGE")),
        ));
    }
    assert_results(cases);
}

/// What: selected fields stay resolved however many arms a mapping has. The spec sets no limit.
///
/// How: two spreads, one with an arm for each of 9 categories and one with an arm for each of 8
/// carriers. Every arm selects a field of its own, and the mapping selects every field of `Parcel`.
///
/// Why it fails: `merge_shape` in `mapping/shape.rs` gives up above 64 combinations of arms (here
/// 9 * 8 = 72) and returns an unknown shape for the whole mapping. Composition then reports
/// `CONNECTORS_UNRESOLVED_FIELD` (no @connect directive or selection resolves this field) for all 18
/// fields, including `id`. Neither the error nor the README mentions the limit.
#[test]
fn a_mapping_with_many_arms_keeps_its_fields() {
    let categories = [
        "book", "film", "food", "game", "garden", "music", "office", "tool", "toy",
    ];
    let carriers = ["dhl", "dpd", "fedex", "gls", "hermes", "royalMail", "tnt", "ups"];
    let arms = |names: &[&str]| {
        let arms: Vec<_> = names
            .iter()
            .map(|name| format!(r#"["{name}", $ {{ {name} }}]"#))
            .collect();
        arms.join(", ")
    };
    let selection = format!(
        "id ... category->match({}) ... carrier->match({})",
        arms(&categories),
        arms(&carriers)
    );
    let fields = [&categories[..], &carriers[..]].concat().join(": String ");
    let result = compose_item(
        "Parcel",
        &selection,
        &format!("type Parcel {{ id: ID! {fields}: String }}"),
    );
    assert_composition_success(&result);
}

/// What: if a mapping is too large to validate, the error has to say so. It must not claim that a
/// selected field is unresolved.
///
/// How: maps an interface with 25 implementations of 80 fields each, and selects every field.
/// Composing it or rejecting it with an error about the size both pass.
///
/// Why it fails: evaluating the mapping needs more than the 10,000 steps that `shape_with_variables`
/// in `mapping/shape.rs` allows, so its shape is unknown. `walk_selection` in
/// `validation/selection.rs` ignores an unknown shape, and all 2,025 fields are reported as
/// `CONNECTORS_UNRESOLVED_FIELD`.
#[test]
fn a_mapping_that_is_too_large_does_not_blame_its_fields() {
    let fields: Vec<_> = (0..80).map(|i| format!("field{i}")).collect();
    let arms: Vec<_> = (0..25)
        .map(|i| format!(r#"["{i}", $ {{ __typename: $("Product{i}") {} }}]"#, fields.join(" ")))
        .collect();
    let types: String = (0..25)
        .map(|i| {
            format!(
                "type Product{i} implements Product {{ id: ID! {}: String }}\n",
                fields.join(": String ")
            )
        })
        .collect();
    let result = compose_item(
        "Product",
        &format!("id ... kind->match({})", arms.join(", ")),
        &format!("interface Product {{ id: ID! }}\n{types}"),
    );
    let errors = result.errors().unwrap_or_default();
    let unresolved: Vec<_> = errors
        .iter()
        .filter(|error| error.code() == Some("CONNECTORS_UNRESOLVED_FIELD"))
        .map(|error| &error.message)
        .collect();
    assert!(
        unresolved.is_empty(),
        "{} selected fields are reported as unresolved, first: {}",
        unresolved.len(),
        unresolved[0]
    );
}
