//! Mappings with alternatives: `->match`, `??`, and spreads of them.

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

/// A nullable field selected by one arm is available on this path even when another connector also maps it.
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

#[test]
fn a_named_arm_resolves_interface_fields_but_not_other_members_fields() {
    let selection = "__typename: $('Book') id title";
    let types = "
        interface Product { id: ID! }
        type Book implements Product { id: ID! title: String }
        type Film implements Product { id: ID! }
    ";
    assert_composition_success(&compose_item("Product", selection, types));
    let types = types.replace(
        "Film implements Product { id: ID! }",
        "Film implements Product { id: ID! title: String }",
    );
    assert_errors_equal(
        compose_item("Product", selection, &types),
        &[ErrorMatcher::new()
            .code("CONNECTORS_UNRESOLVED_FIELD")
            .message_containing("Film.title")],
    );
}

#[test]
fn a_missing_interface_field_can_come_from_a_member_connector() {
    let result = compose_item(
        "Product",
        r#"id ... kind->match(
          ["book", $ { __typename: $("Book") price }],
          [@, $ { __typename: $("Film") }]
        )"#,
        r#"
        interface Product { id: ID! price: Int }
        type Book implements Product { id: ID! price: Int }
        type Film implements Product {
          id: ID!
          price: Int @connect(http: {GET: "https://example.com/film/{$this.id}/price"}, selection: "$")
        }
        "#,
    );
    assert_composition_success(&result);
}

/// Each arm must select fields declared by the type it names, even if another arm fits that type.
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

/// Only a mapping that names a concrete type can select fields not declared on the interface or union.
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

#[test]
fn a_valid_arm_does_not_hide_a_bad_object_or_union_arm() {
    let union = "union Product = Book | Film type Book { title: String } type Film { title: String }";
    let object = "type Book { title: String }";
    let bad = ErrorMatcher::new().code("SELECTED_FIELD_NOT_FOUND");
    assert_results([
        (
            "object",
            compose_item("Book", "kind->match(['a', $ { title }], [@, $ { typo }])", object),
            Some(bad.clone().message_containing("typo")),
        ),
        (
            "union",
            compose_item(
                "Product",
                "kind->match(['a', $ { __typename: $('Book') title }], [@, $ { title }])",
                union,
            ),
            Some(bad.message_containing("__typename")),
        ),
    ]);
}

#[test]
fn an_object_arm_cannot_alternate_with_a_known_primitive() {
    for value in ["0", "[1]", "true", "'book'"] {
        let selection = format!("kind->match([1, $ {{ id }}], [@, {value}])");
        assert_errors_equal(
            compose_item("Book", &selection, "type Book { id: ID }"),
            &[ErrorMatcher::new()
                .code("INVALID_SELECTION")
                .message_containing("Book needs an object")],
        );
    }
    let body = r#"
        type Query {
          book(id: ID!): Book @connect(entity: true, http: {GET: "https://example.com/{$args.id}"},
            selection: "kind->match([1, $ { id }], [@, false])")
        }
        type Book { id: ID! }
    "#;
    assert_errors_equal(
        compose_services(&[connector("v2.13", "v0.4", "", body)], None),
        &[ErrorMatcher::new()
            .code("INVALID_SELECTION")
            .message_containing("Book needs an object")],
    );
}

#[test]
fn every_literal_typename_must_match_an_object_output() {
    let selection = "__typename: k->match([1, 'Book'], [@, 'Film']) id";
    assert_errors_equal(
        compose_item("Book", selection, "type Book { id: ID }"),
        &[ErrorMatcher::new().code("INVALID_SELECTION").message_containing("Film")],
    );
}

#[test]
fn union_arms_can_fall_back_to_an_empty_object_or_null() {
    for fallback in ["{}", "null"] {
        let selection = format!("kind->match(['a', $ {{ __typename: $('Book') title }}], [@, {fallback}])");
        assert_composition_success(&compose_item(
            "Product",
            &selection,
            "union Product = Book type Book { title: String }",
        ));
    }
}

/// Spreads for different types stay separate, and two spreads for the same type contribute their fields.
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

#[test]
fn impossible_spread_combinations_are_invalid() {
    let result = compose_item(
        "Product",
        r#"... $ { __typename: $("Book") } ... $ { __typename: $("Film") }"#,
        "union Product = Book | Film type Book { id: ID } type Film { id: ID }",
    );
    assert_errors_equal(
        result,
        &[ErrorMatcher::new()
            .code("INVALID_SELECTION")
            .message_containing("conflicting literal __typename")],
    );
}

/// A non-null default makes a nullable input usable where the mapping must return a value.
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

/// Independent spreads keep all selected fields even when their arms have many combinations.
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

/// An analysis limit must not turn selected fields into unresolved fields.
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
