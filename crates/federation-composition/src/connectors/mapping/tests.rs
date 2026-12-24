use super::*;
use ConnectVersion::*;

#[test]
fn versioned_grammar() {
    for (version, text, valid) in [
        (V0_1, "id name", true),
        (V0_2, "$.items { id label: 'product-name' }", true),
        (V0_2, "$(false)", true),
        (V0_2, "$(name)", false),
        (V0_3, "$(name)", true),
        (V0_3, "$({name})", false),
        (V0_3, "out: { name }", true),
        (V0_2, "name?", false),
        (V0_2, "$(name ?? 'unknown')", false),
        (V0_2, "{ id name }", false),
        (V0_3, "out: $.name? # upstream can return null", true),
        (V0_3, "out: $(name ?? 'unknown' ?? 'missing')", true),
        (V0_3, "out: $(name ?? 'unknown' ?! 'missing')", false),
        (V0_3, "...$.inner", false),
        (V0_3, "id, name", false),
        (V0_4, "{ id, label: 'seedling', }", true),
        (V0_4, "{ id, label: 'seedling' height }", false),
        (V0_4, "...{ id: 123 label: 'seedling' }", false),
        (V0_4, "...a ?? b", false),
        (V0_4, "...[1]", false),
        (V0_4, "...$({ id: 123 label: 'seedling' })", true),
        (V0_4, "x: { a: 1 }.a", false),
        (V0_4, "x: { a: 1 }->echo(@)", false),
        (V0_4, "x: { a: 1 } ?? 2", false),
        (V0_4, "x: $({ a: 1 }).a", true),
        (V0_4, "[1, 2, 3,]", true),
        (V0_4, "[1 2 3]", false),
        (V0_4, "[1, 2 3]", false),
        (V0_4, "out: 1name", false),
        (V0_4, "{\"seedling\": 0.000001}", true),
        (V0_4, "name: $.type->match(['a', {name: 'A'}], [@, null])", true),
        (V0_4, "$args.ids[0]", false),
        (V0_4, "$.a | $.b", false),
        (V0_4, "$.a --- 1", false),
        (V0_4, "$.a > b", false),
        (V0_4, "$.a->default(1)", true),
        (V0_4, "$.a->default(1", false),
        (V0_4, "$.a->match('a': 1)", false),
        (V0_4, "names: $.id $.label", false),
    ] {
        let result = Selection::parse(text, version);
        assert_eq!(result.is_ok(), valid, "{version:?} {text:?}: {result:?}");
    }
}

#[test]
fn literal_and_key_contexts() {
    assert!(matches!(Selection::parse(r#""id""#, V0_3).unwrap().0, Expr::Fields(_),));
    assert!(matches!(Selection::parse(r#""id""#, V0_4).unwrap().0, Expr::Literal(_),));
    assert!(matches!(
        Selection::parse("id { nested }", V0_4).unwrap().0,
        Expr::Fields(_),
    ));
}

#[test]
fn number_literals() {
    use Literal::{Float, Negative, Unsigned};
    for (text, expected) in [
        ("007", Unsigned(7)),
        ("- 1", Negative(-1)),
        ("-0", Float(-0.0)),
        ("1.", Float(1.0)),
        ("-.5", Float(-0.5)),
        ("18446744073709551615", Unsigned(u64::MAX)),
        ("18446744073709551616", Float(18446744073709551616.0)),
        ("-9223372036854775808", Negative(i64::MIN)),
        ("-9223372036854775809", Float(-9223372036854775808.0)),
    ] {
        let actual = format!("{:?}", Selection::parse(text, V0_4).unwrap().0);
        // `==` can't tell -0 from 0
        assert_eq!(actual, format!("{:?}", Expr::Literal(expected)), "{text}");
    }
    assert!(Selection::parse(&"9".repeat(309), V0_4).is_err());
}

#[test]
fn bounded_parser_nesting() {
    let text = format!("{}null{}", "[".repeat(200), "]".repeat(200));
    assert!(Selection::parse(&text, V0_4).is_err());
    for step in [".x", "->map(@)"] {
        assert!(Selection::parse(&format!("${}", step.repeat(5000)), V0_4).is_err());
    }
}

#[test]
fn shapes_beyond_the_analysis_budget_report_the_limit() {
    let echo = "->echo([@])".repeat(40);
    let array = format!("{}1{}", "[".repeat(20), "]".repeat(20));
    for text in [
        format!("$(${echo}){echo}"),
        format!(
            "$->as($a, {array}) {{ {} x: 1 {} }}",
            "x: $a { ".repeat(20),
            "}".repeat(20)
        ),
    ] {
        let selection = Selection::parse(&text, V0_4).unwrap();
        assert_eq!(selection.output_shape(), Err(ShapeError::TooLarge), "{text}");
    }
}

#[test]
fn template_expressions_end_at_the_first_brace_outside_strings_and_comments() {
    for (source, expected) in [
        (r#"/q?s={$("}")}"#, vec!["}"]),
        ("{$({ value: '}' }).value}", vec!["}"]),
        (r#"{$('\'{')}{$("\"}")}"#, vec!["'{", "\"}"]),
        (r#"{$('é\\')}{$('{')}"#, vec!["é\\", "{"]),
        ("{$('x') # don't quote}/{$('y')}", vec!["x", "y"]),
        ("{$( # ' \n 'a}b')}", vec!["a}b"]),
    ] {
        let template = StringTemplate::parse(source, V0_4).unwrap();
        let shapes: Vec<_> = template
            .expressions()
            .map(|selection| selection.output_shape().unwrap())
            .collect();
        let expected: Vec<_> = expected
            .into_iter()
            .map(|text| OutputShape::StringLiteral(text.into()))
            .collect();
        assert_eq!(shapes, expected, "{source}");
    }
    for source in ["{$('unterminated)}", "{$args.parts", "x{$args.parts | 0}"] {
        assert!(StringTemplate::parse(source, V0_4).is_err(), "{source}");
    }
}

#[test]
fn selection_shapes_keep_known_fields_and_alternatives() {
    use OutputShape::*;
    let id = Object([("id".into(), Unknown)].into());
    for (text, expected) in [
        ("$->encode('json')", Text),
        ("$->decode('base64')", Text),
        ("$->decode('json')", Unknown),
        ("$->decode($args.codec)", Unknown),
        ("$->decode('bogus')", Missing),
        ("$({x: { id } ... k->match([1, {}])})->get('x')", id.clone()),
        (
            "$({x: { id } ... k->match([1, $ { a }], [@, {}])})->get('x')",
            id.clone(),
        ),
        ("$([])->first", Missing),
        ("$([])->get(0)", Missing),
        ("id ...$.inner", id.clone()),
        ("...$.inner id", id.clone()),
        ("id ...inner?", id.clone()),
        ("$.a { id ...$.b }", id.clone()),
        ("id gone: $(null)?", id),
        (
            "null ?? { fallback: true }",
            Object([("fallback".into(), Boolean)].into()),
        ),
        ("@ ?? 1", OneOf(vec![Unknown, Integer])),
        ("null ?! 1", Null),
        ("$->match([1, null]) ?! 1", OneOf(vec![Null, Integer])),
        ("$->match([1, true], [@, false]) ?? 1", Boolean),
        ("null ?? $->match([1, true], [@, null])", OneOf(vec![Boolean, Null])),
        ("[@, null]", Array(Box::new(OneOf(vec![Unknown, Null])))),
    ] {
        assert_eq!(
            Selection::parse(text, V0_4).unwrap().output_shape().unwrap(),
            expected,
            "{text}"
        );
    }
}

#[test]
fn repeated_group_shapes_collapse_to_one_result() {
    use OutputShape::*;
    let arms = (0..400).map(|i| format!("[{i}, 'T{i}']")).collect::<Vec<_>>().join(",");
    let text = format!("k->match({arms}, [@, 'T0']) {{ id: $(1) }}");
    let selection = Selection::parse(&text, V0_4).unwrap();
    assert_eq!(
        selection.output_shape().unwrap(),
        Object([("id".into(), Integer)].into())
    );
}

#[test]
fn calls_with_too_many_arguments_have_no_shape() {
    for method in [
        "jsonParse",
        "jsonStringify",
        "eq",
        "ne",
        "in",
        "contains",
        "gt",
        "gte",
        "lt",
        "lte",
    ] {
        let selection = Selection::parse(&format!("$->{method}(true, false)"), V0_4).unwrap();
        assert_eq!(selection.output_shape().unwrap(), OutputShape::Missing, "{method}");
    }
}

#[test]
fn independent_spreads_keep_optional_fields_without_enumerating_every_combination() {
    use OutputShape::*;
    let text: String = (0..75)
        .map(|i| format!("... k{i}->match([1, $ {{ f{i} }}], [@, {{}}]) "))
        .collect();
    let shape = Selection::parse(&text, V0_4).unwrap().output_shape().unwrap();
    let OneOf(arms) = shape else {
        panic!("expected alternatives")
    };
    let [Object(fields)] = arms.as_slice() else {
        panic!("expected one folded object")
    };
    assert_eq!(fields.len(), 75);
    for field in fields.values() {
        assert!(matches!(field, OneOf(items) if items.contains(&Missing) && items.contains(&Unknown)));
    }
}

#[test]
fn nested_type_conflicts_discard_the_entire_spread_arm() {
    use OutputShape::*;
    let text = r#"
        ... x->match([1, $ { lost child { __typename: $("Other") } }], [@, $ { child { __typename: $("Child") } }])
        ... y->match([1, $ { child { __typename: $("Child") } }], [@, $ { id child { __typename: $("Child") } }])
    "#;
    let OneOf(arms) = Selection::parse(text, V0_4).unwrap().output_shape().unwrap() else {
        panic!("expected two compatible alternatives");
    };
    assert_eq!(arms.len(), 2);
    assert!(arms
        .iter()
        .all(|arm| matches!(arm, Object(fields) if !fields.contains_key("lost"))));
}

#[test]
fn selection_shapes_keep_abstract_branches_separate() {
    use OutputShape::*;
    let selection = Selection::parse(
        "$.items->map(@ { id ... medium->match(['audio', {__typename: 'Recording' minutes}], ['paper', {__typename: 'Book' author { name }}], [@, null]) })",
        V0_4,
    ).unwrap();
    let Array(item) = selection.output_shape().unwrap() else {
        panic!("expected an array shape");
    };
    let OneOf(variants) = *item else {
        panic!("expected separate abstract branches: {item:?}");
    };
    let mut fields = std::collections::BTreeMap::new();
    for variant in variants {
        if let Object(object) = variant {
            let StringLiteral(name) = &object["__typename"] else {
                panic!("typename must be statically known");
            };
            assert!(object.contains_key("id"));
            fields.insert(name.clone(), object);
        } else {
            assert_eq!(variant, Null);
        }
    }
    assert!(fields["Recording"].contains_key("minutes"));
    assert!(!fields["Recording"].contains_key("author"));
    assert_eq!(fields["Book"]["author"], Object([("name".into(), Unknown)].into()));
}

#[test]
fn consumed_variables_are_reported_even_if_their_values_are_discarded() {
    let selection = Selection::parse(
        "const: $this.id->echo('constant') other: $args.input->as($x, @.sku)->echo(@.name) direct: $args.input",
        V0_4,
    )
    .unwrap();
    let paths = selection.variable_paths();
    for expected in [
        VariablePath {
            variable: "this".into(),
            path: vec!["id".into()],
        },
        VariablePath {
            variable: "args".into(),
            path: vec!["input".into(), "sku".into()],
        },
        VariablePath {
            variable: "args".into(),
            path: vec!["input".into(), "name".into()],
        },
        VariablePath {
            variable: "args".into(),
            path: vec!["input".into()],
        },
    ] {
        assert!(paths.contains(&expected), "missing {expected:?} from {paths:?}");
    }
}

#[test]
fn input_dependencies_follow_selections_and_local_bindings() {
    let selection = Selection::parse(
        "id: $this.product?.id product: $this.product { sku region: location.region } params: $batch->map(@.name) alt: $args.input->as($key)->echo($key.'offer-id') configured: $env.TOKEN",
        V0_4,
    ).unwrap();
    let paths = selection.variable_paths();
    assert_eq!(
        paths
            .iter()
            .map(|p| (
                p.variable.as_str(),
                p.path.iter().map(String::as_str).collect::<Vec<_>>()
            ))
            .collect::<Vec<_>>(),
        vec![
            ("args", vec!["input", "offer-id"]),
            ("batch", vec!["name"]),
            ("env", vec!["TOKEN"]),
            ("this", vec!["product", "id"]),
            ("this", vec!["product", "location", "region"]),
            ("this", vec!["product", "sku"]),
        ]
    );
}
