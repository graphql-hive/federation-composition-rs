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

/// What: a connector on a field of an interface does not resolve this field on the types that
/// implement the interface. The spec reports a field that no connector resolves as
/// `CONNECTORS_UNRESOLVED_FIELD`.
///
/// How: `Product.price` has a connector and `Book.price` has none, so composition must fail with an
/// error for `Book.price`. With the connector on `Book.price` instead, the schema has to compose.
///
/// Why it fails: `check` in `connectors/validation/schema.rs` accepts a field if it is resolved on an
/// interface of its type. The connector resolves `Product.price`, which hides that nothing resolves
/// `Book.price`. The schema composes, although no synthetic subgraph has `Book.price`.
#[test]
fn a_connector_on_an_interface_field_does_not_cover_its_types() {
    let compose = |interface: &str, book: &str| {
        let types = format!(
            "
            interface Product {{ id: ID! price: Int {interface} }}
            type Book implements Product {{ id: ID! price: Int {book} }}
            "
        );
        compose_item("Product", "id", &types)
    };
    let connect = r#"@connect(http: {GET: "https://example.com/price/{$this.id}"}, selection: "$")"#;
    let error = ErrorMatcher::new()
        .code("CONNECTORS_UNRESOLVED_FIELD")
        .message_containing("Book.price");
    assert_results([
        ("connector on Product.price", compose(connect, ""), Some(error)),
        ("connector on Book.price", compose("", connect), None),
    ]);
}

/// What: each type that a connector returns needs all fields of the interface. The spec reports a field
/// that no connector resolves as `CONNECTORS_UNRESOLVED_FIELD`.
///
/// How: `Query.item` returns a `Book` with a `title`, or a `Film` without one. Composition must fail
/// with an error for `Film.title`. If nothing returns a `Film`, the schema has to compose.
///
/// Why it fails: when an arm selects an interface field, `walk_selection` in
/// `connectors/validation/selection.rs` marks it as resolved on the interface, which counts for all of
/// its types. This is needed for types that are never returned, but it also applies to those that are:
/// the `title` of the `Book` arm hides that the `Film` arm has none. The schema composes, although no
/// synthetic subgraph has `Film.title`.
#[test]
fn every_returned_type_needs_the_interface_fields() {
    let compose = |film: &str| {
        let selection = format!(r#"id ... kind->match(["book", $ {{ __typename: $("Book") title }}] {film})"#);
        let types = "
            interface Product { id: ID! title: String }
            type Book implements Product { id: ID! title: String }
            type Film implements Product { id: ID! title: String }
        ";
        compose_item("Product", &selection, types)
    };
    let error = ErrorMatcher::new()
        .code("CONNECTORS_UNRESOLVED_FIELD")
        .message_containing("Film.title");
    assert_results([
        (
            "film without a title",
            compose(r#", ["film", $ { __typename: $("Film") }]"#),
            Some(error),
        ),
        (
            "film with a title",
            compose(r#", ["film", $ { __typename: $("Film") title }]"#),
            None,
        ),
        ("no film", compose(""), None),
    ]);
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

/// What: arms for different types keep their own nested fields. The README lists a nested selection
/// that supplies a field on one path but not on another as a `SATISFIABILITY_ERROR`.
///
/// How: a `Shirt` has `size { eu }` and a `Shoe` has `size { us }`, but a query can ask for both sizes
/// of either type. Composition must fail with an error for `Size.us`, for an interface as well as for a
/// union. If both arms select both sizes, the schema has to compose.
#[test]
fn nested_fields_of_different_types_are_not_merged() {
    let compose = |shirt: &str, shoe: &str, product: &str| {
        let selection = format!(
            r#"
            ... kind->match(
              ["shirt", $ {{ __typename: $("Shirt") size {{ {shirt} }} }}],
              ["shoe", $ {{ __typename: $("Shoe") size {{ {shoe} }} }}]
            )
            "#
        );
        compose_item(
            "Product",
            &selection,
            &format!("{product} type Size {{ eu: Int us: Int }}"),
        )
    };
    let interface = "
        interface Product { size: Size }
        type Shirt implements Product { size: Size }
        type Shoe implements Product { size: Size }
    ";
    let union = "
        union Product = Shirt | Shoe
        type Shirt { size: Size }
        type Shoe { size: Size }
    ";
    let error = ErrorMatcher::new()
        .code("SATISFIABILITY_ERROR")
        .message_containing(r#"field "Size.us""#);
    assert_results([
        ("interface", compose("eu", "us", interface), Some(error.clone())),
        ("union", compose("eu", "us", union), Some(error)),
        ("interface, same fields", compose("eu us", "eu us", interface), None),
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

/// A type keeps all its nested fields on this path, even when a smaller selection of `Size` elsewhere makes
/// them depend on the path.
#[test]
fn types_of_an_interface_keep_their_own_nested_fields() {
    assert_composition_success(&compose_item(
        "Product",
        r#"
        ... kind->match(
          ["shirt", $ { __typename: $("Shirt") size { eu us } old { eu us } }],
          ["shoe", $ { __typename: $("Shoe") size { eu us } maker { id size { eu } } }]
        )
        "#,
        r#"
        interface Product { size: Size }
        type Shirt implements Product { size: Size old: Size }
        type Shoe implements Product { size: Size maker: Maker }
        type Maker @connect(http: {GET: "https://example.com/makers/{$this.id}"}, selection: "id size { eu us }") {
          id: ID!
          size: Size
        }
        type Size { eu: Int us: Int }
        "#,
    ));
}

/// What: a `->match` for an interface does not need a catch-all arm. The spec's example for an interface
/// has none.
///
/// How: the arms of `products` name `Book` and `Film`, and only `toy` returns a `Toy`. The schema has to
/// compose without a catch-all arm, as it does with `[@, null]`.
///
/// Why it fails: a product of another kind matches no arm, so it has an `id` but no `__typename`.
/// `add_output` in `connectors/expand.rs` adds this object to every type that implements `Product`, with
/// only the fields outside the arms. So `products` seems to return a `Toy` without a `title`, and
/// composition reports `SATISFIABILITY_ERROR` (cannot find field "Toy.title").
#[test]
fn a_match_for_an_interface_needs_no_catch_all() {
    let compose = |catch_all: &str| {
        let body = format!(
            r#"
            type Query {{
              products: [Product] @connect(http: {{GET: "https://example.com/products"}}, selection: """
                id
                ... kind->match(
                  ["book", $ {{ __typename: $("Book") title }}],
                  ["film", $ {{ __typename: $("Film") title }}]
                  {catch_all}
                )
              """)
              toy: Product
                @connect(http: {{GET: "https://example.com/toy"}}, selection: """__typename: $("Toy") id title""")
            }}
            interface Product {{ id: ID! title: String }}
            type Book implements Product {{ id: ID! title: String }}
            type Film implements Product {{ id: ID! title: String }}
            type Toy implements Product {{ id: ID! title: String }}
            "#
        );
        compose_services(&[connector("v2.13", "v0.4", "", &body)], None)
    };
    assert_results([
        ("no catch-all", compose(""), None),
        ("null as catch-all", compose(", [@, null]"), None),
    ]);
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

/// What: `?` turns null into a missing value, and `?!` replaces a missing value. So in the spec,
/// `$args.label? ?! 'unknown'` is never null.
///
/// How: uses this mapping for `errors.message`, which has to be a string. The schema has to compose.
/// Without the `?`, the label can still be null, so composition must fail with
/// `INVALID_ERRORS_MESSAGE`.
///
/// Why it fails: `shape` in `connectors/mapping/shape.rs` applies `?` only to a value that is always
/// null. The label is a string or null, so it stays nullable, and composition reports
/// `INVALID_ERRORS_MESSAGE` (expected a string).
#[test]
fn an_optional_value_can_have_a_default() {
    let mut cases = Vec::new();
    for (federation, version) in [("v2.12", "v0.3"), ("v2.13", "v0.4")] {
        for (message, expected) in [
            ("$($args.label? ?! 'unknown')", None),
            (
                "$($args.label ?! 'unknown')",
                Some(ErrorMatcher::new().code("INVALID_ERRORS_MESSAGE")),
            ),
        ] {
            let body = format!(
                r#"
                type Query {{
                  products(label: String): [ID]
                    @connect(http: {{GET: "https://example.com"}}, errors: {{message: "{message}"}}, selection: "$")
                }}
                "#
            );
            let result = compose_services(&[connector(federation, version, "", &body)], None);
            cases.push((format!("{version} {message}"), result, expected));
        }
    }
    assert_results(cases);
}

/// What: `->map` turns a list into a list, also if the list has a default.
///
/// How: maps a list of locales to language codes, for the path of the request. The argument is nullable,
/// so the mapping has a default, `['en']` or `[]`. The schema has to compose, as it does if the argument
/// can't be null and needs no default.
///
/// Why it fails: with a default, the value is one of two lists. `method_shape` in
/// `connectors/mapping/shape.rs` handles `->map` as if this were a single item, so the result is a list
/// of lists. Composition reports `INVALID_URL_PROPERTY` (expected an array of scalars).
#[test]
fn a_list_with_a_default_can_be_mapped() {
    let mut cases = Vec::new();
    for (federation, version) in [("v2.12", "v0.3"), ("v2.13", "v0.4")] {
        for (argument, list) in [
            ("[String!]", "$($args.locales ?? ['en'])"),
            ("[String!]", "$($args.locales ?? [])"),
            ("[String!]!", "$args.locales"),
        ] {
            let path = format!("{list}->map(@->slice(0, 2))");
            let body = format!(
                r#"
                type Query {{
                  products(locales: {argument}): [ID]
                    @connect(http: {{GET: "https://example.com", path: "{path}"}}, selection: "$")
                }}
                "#
            );
            let result = compose_services(&[connector(federation, version, "", &body)], None);
            cases.push((format!("{version} {argument} {path}"), result, None));
        }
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

/// What: the size limit is for the mapping, so it does not depend on the number of types that implement
/// an interface. The README describes it as 10,000 steps per mapping.
///
/// How: selects 12 fields of an interface with 100 types, then of one with 800. Both have to compose.
///
/// Why it fails: `add_output` in `connectors/expand.rs` copies the selected fields for every type, and
/// counts each copy as 13 steps. With 800 types that makes 10,400, so composition reports
/// `SATISFIABILITY_ERROR` (abstract output exceeds the shape limit).
///
/// If a count per type is intended, remove this test and describe the limit in the README.
#[test]
fn an_interface_can_have_many_types() {
    let compose = |types: usize| {
        let names: Vec<_> = (0..12).map(|i| format!("field{i}")).collect();
        let fields = format!("{{ {}: String }}", names.join(": String "));
        let types: String = (0..types)
            .map(|i| format!("type Product{i} implements Product {fields}\n"))
            .collect();
        compose_item(
            "Product",
            &names.join(" "),
            &format!("interface Product {fields}\n{types}"),
        )
    };
    assert_results([100, 800].map(|types| (format!("{types} types"), compose(types), None)));
}
