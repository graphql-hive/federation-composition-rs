//! Property tests for Hive's `@cacheControl` (`cache-control.spec.md` in Hive Router).
//!
//! Random subgraphs (types split into a definition and extensions, interfaces, hints on blocks
//! and fields) are composed, and the supergraph's `hive__cacheControl` applications are checked
//! two ways:
//!
//! - `matches_the_model`: exactly what a reference model of spec 2.2 and 2.3 gives.
//! - `never_less_strict`: independent of those formulas, what a router reads from the
//!   supergraph (3.3, `missing_max_age: zero`) is never longer-lived or less private than what
//!   the subgraph's own directives say for the same data.

use std::collections::BTreeMap;

use hive_federation_composition::graphql_core::{parse, Definition, Directive, Value};
use hive_federation_composition::{compose_services, ServiceDefinition};
use proptest::prelude::*;

const SUBGRAPHS: [&str; 2] = ["a", "b"];
const TYPES: [&str; 3] = ["T0", "T1", "T2"];
const FIELDS: [&str; 3] = ["f0", "f1", "f2"];

/// The arguments as written: `maxAge`, `scope` (`Some(true)` is PRIVATE), `inheritMaxAge`.
#[derive(Clone, Copy, Debug)]
struct Raw(Option<u32>, Option<bool>, Option<bool>);

/// A normalized hint.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Hint {
    max_age: Option<u32>,
    private: bool,
    inherit: bool,
}

impl Hint {
    fn new(max_age: Option<u32>, private: bool, inherit: bool) -> Option<Hint> {
        let hint = Hint {
            max_age: max_age.filter(|_| !inherit),
            private,
            inherit,
        };
        (hint != Hint::default()).then_some(hint)
    }
}

impl Raw {
    fn hint(self) -> Option<Hint> {
        Hint::new(self.0, self.1 == Some(true), self.2 == Some(true))
    }

    fn sdl(self) -> String {
        let mut args = Vec::new();
        if let Some(m) = self.0 {
            args.push(format!("maxAge: {m}"));
        }
        if let Some(p) = self.1 {
            args.push(format!("scope: {}", if p { "PRIVATE" } else { "PUBLIC" }));
        }
        if let Some(i) = self.2 {
            args.push(format!("inheritMaxAge: {i}"));
        }
        if args.is_empty() {
            " @cacheControl".into()
        } else {
            format!(" @cacheControl({})", args.join(", "))
        }
    }
}

fn raw() -> impl Strategy<Value = Raw> {
    (
        proptest::option::of(prop_oneof![Just(0u32), Just(10), Just(60)]),
        proptest::option::of(any::<bool>()),
        proptest::option::of(any::<bool>()),
    )
        .prop_map(|(m, s, i)| Raw(m, s, i))
}

/// An object type in one subgraph: block 0 is the definition (with `id`), the rest extensions.
#[derive(Clone, Debug)]
struct Obj {
    blocks: Vec<Option<Raw>>,
    id: Option<Raw>,
    /// Each field of `FIELDS` that's declared: its block and its own hint.
    fields: Vec<Option<(usize, Option<Raw>)>>,
}

impl Obj {
    fn field_names(&self, block: usize) -> Vec<&'static str> {
        let mut names = if block == 0 { vec!["id"] } else { vec![] };
        for (i, f) in self.fields.iter().enumerate() {
            if matches!(f, Some((b, _)) if *b == block) {
                names.push(FIELDS[i]);
            }
        }
        names
    }

    fn own(&self, field: &str) -> Option<Hint> {
        if field == "id" {
            return self.id.and_then(Raw::hint);
        }
        let i = FIELDS.iter().position(|f| *f == field).unwrap();
        self.fields[i].and_then(|(_, raw)| raw?.hint())
    }

    fn block_of(&self, field: &str) -> usize {
        (0..self.blocks.len())
            .find(|b| self.field_names(*b).contains(&field))
            .unwrap()
    }

    fn all_fields(&self) -> Vec<&'static str> {
        (0..self.blocks.len()).flat_map(|b| self.field_names(b)).collect()
    }
}

fn obj() -> impl Strategy<Value = Obj> {
    (1usize..=3)
        .prop_flat_map(|n| {
            (
                proptest::collection::vec(proptest::option::of(raw()), n),
                proptest::option::of(raw()),
                proptest::collection::vec(proptest::option::of((0..n, proptest::option::of(raw()))), FIELDS.len()),
            )
        })
        .prop_map(|(blocks, id, fields)| Obj { blocks, id, fields })
}

#[derive(Clone, Debug)]
struct Subgraph {
    objects: Vec<Option<Obj>>,
    /// The interface `I_<subgraph>`: which types implement it, and which fields it asks for.
    implements: Vec<bool>,
    interface_fields: Vec<bool>,
}

impl Subgraph {
    fn implementers(&self) -> Vec<usize> {
        (0..TYPES.len())
            .filter(|t| self.implements[*t] && self.objects[*t].is_some())
            .collect()
    }

    /// `id`, and the fields it asks for that every implementation declares.
    fn interface_fields(&self) -> Vec<&'static str> {
        let implementers = self.implementers();
        let mut fields = vec!["id"];
        for (i, f) in FIELDS.iter().enumerate() {
            if self.interface_fields[i]
                && !implementers.is_empty()
                && implementers
                    .iter()
                    .all(|t| self.objects[*t].as_ref().unwrap().fields[i].is_some())
            {
                fields.push(f);
            }
        }
        fields
    }

    fn sdl(&self, name: &str) -> String {
        let mut sdl = String::from(
            r#"extend schema
              @link(url: "https://specs.apollo.dev/federation/v2.8", import: ["@key", "@shareable"])
              @link(url: "https://specs.graphql-hive.com/cache/v0.1", import: ["@cacheControl", "CacheControlScope"])
            "#,
        );
        let interface = format!("I_{name}");
        sdl += &format!("type Query {{ ping_{name}: String");
        for (t, o) in self.objects.iter().enumerate() {
            if o.is_some() {
                sdl += &format!(" q_{name}_{0}: {0}", TYPES[t]);
            }
        }
        sdl += &format!(" i_{name}: {interface} }}\n");

        sdl += &format!("interface {interface} {{");
        for f in self.interface_fields() {
            sdl += &format!(" {f}: {}", if f == "id" { "ID!" } else { "String" });
        }
        sdl += " }\n";

        for (t, o) in self.objects.iter().enumerate() {
            let Some(o) = o else { continue };
            for (b, hint) in o.blocks.iter().enumerate() {
                let fields = o.field_names(b);
                if fields.is_empty() && hint.is_none() {
                    continue; // `extend type T` with nothing isn't valid SDL.
                }
                let hint = hint.map(Raw::sdl).unwrap_or_default();
                if b == 0 {
                    let implements = if self.implements[t] {
                        format!(" implements {interface}")
                    } else {
                        String::new()
                    };
                    sdl += &format!(r#"type {}{implements} @key(fields: "id"){hint}"#, TYPES[t]);
                } else {
                    sdl += &format!("extend type {}{hint}", TYPES[t]);
                }
                if !fields.is_empty() {
                    sdl += " {";
                    for f in fields {
                        let ty = if f == "id" { "ID!" } else { "String" };
                        let own = if f == "id" {
                            o.id
                        } else {
                            o.fields[FIELDS.iter().position(|x| *x == f).unwrap()].unwrap().1
                        };
                        sdl += &format!(" {f}: {ty} @shareable{}", own.map(Raw::sdl).unwrap_or_default());
                    }
                    sdl += " }";
                }
                sdl += "\n";
            }
        }
        sdl
    }
}

fn subgraph() -> impl Strategy<Value = Subgraph> {
    (
        proptest::collection::vec(proptest::option::of(obj()), TYPES.len()),
        proptest::collection::vec(any::<bool>(), TYPES.len()),
        proptest::collection::vec(any::<bool>(), FIELDS.len()),
    )
        .prop_map(|(objects, implements, interface_fields)| Subgraph {
            objects,
            implements,
            interface_fields,
        })
}

/// A type, or a type's field.
type Location = (String, Option<String>);
/// Each location's hint, per graph (`A`, `B`).
type Hints = BTreeMap<(Location, String), Hint>;

fn loc(ty: &str, field: Option<&str>) -> Location {
    (ty.to_string(), field.map(str::to_string))
}

/// Spec 2.2 and 2.3 for one subgraph: its hints, or `Err` when a block without fields differs.
fn model(sg: &Subgraph, name: &str) -> Result<BTreeMap<Location, Hint>, ()> {
    let mut out = BTreeMap::new();
    for (t, o) in sg.objects.iter().enumerate() {
        let Some(o) = o else { continue };
        let ty = TYPES[t];
        let hinted: Vec<(usize, Hint)> = o
            .blocks
            .iter()
            .enumerate()
            .filter_map(|(b, raw)| Some((b, raw.and_then(Raw::hint)?)))
            .collect();
        for f in o.all_fields() {
            if let Some(h) = o.own(f) {
                out.insert(loc(ty, Some(f)), h);
            }
        }
        if hinted.iter().all(|(_, h)| *h == hinted[0].1) {
            if let Some((_, h)) = hinted.first() {
                out.insert(loc(ty, None), *h);
            }
            continue;
        }
        if hinted.iter().any(|(b, _)| o.field_names(*b).is_empty()) {
            return Err(());
        }
        let max_age = hinted.iter().filter_map(|(_, h)| h.max_age).max();
        let ty_hint = Hint::new(
            max_age,
            hinted.iter().all(|(_, h)| h.private),
            max_age.is_none() && hinted.iter().any(|(_, h)| h.inherit),
        );
        if let Some(h) = ty_hint {
            out.insert(loc(ty, None), h);
        }
        for (b, block) in &hinted {
            for f in o.field_names(*b) {
                let own = o.own(f).unwrap_or_default();
                let max_age = own.max_age.into_iter().chain(block.max_age).min();
                let inherit = max_age.is_none() && (own.inherit || block.inherit);
                if let Some(h) = Hint::new(max_age, own.private || block.private, inherit) {
                    out.insert(loc(ty, Some(f)), h);
                }
            }
        }
    }

    // 2.3: the interface, from its implementations in this subgraph.
    let implementers = sg.implementers();
    if !implementers.is_empty() {
        let interface = format!("I_{name}");
        let hints: Vec<Option<Hint>> = implementers
            .iter()
            .map(|t| out.get(&loc(TYPES[*t], None)).copied())
            .collect();
        let all_set = hints
            .iter()
            .all(|h| h.is_some_and(|h| h.max_age.is_some() || h.inherit));
        let max_age = hints.iter().flatten().filter_map(|h| h.max_age).min();
        if let Some(h) = Hint::new(
            max_age.filter(|_| all_set),
            hints.iter().flatten().any(|h| h.private),
            all_set && max_age.is_none(),
        ) {
            out.insert(loc(&interface, None), h);
        }
        for f in sg.interface_fields() {
            let hints: Vec<Hint> = implementers
                .iter()
                .filter_map(|t| out.get(&loc(TYPES[*t], Some(f))).copied())
                .collect();
            if let Some(h) = Hint::new(
                hints.iter().filter_map(|h| h.max_age).min(),
                hints.iter().any(|h| h.private),
                false,
            ) {
                out.insert(loc(&interface, Some(f)), h);
            }
        }
    }
    Ok(out)
}

fn compose(subgraphs: &[Subgraph]) -> Result<String, Vec<(String, String)>> {
    let services: Vec<ServiceDefinition> = subgraphs
        .iter()
        .zip(SUBGRAPHS)
        .map(|(sg, name)| ServiceDefinition {
            name: name.to_string(),
            sdl: sg.sdl(name),
            url: None,
        })
        .collect();
    let result = compose_services(&services).expect("composition does not throw");
    match result.supergraph_sdl() {
        Some(sdl) => Ok(sdl.to_string()),
        None => Err(result
            .errors()
            .unwrap()
            .iter()
            .map(|e| {
                let code = e.code().unwrap_or_default();
                (code.to_string(), e.message.clone())
            })
            .collect()),
    }
}

/// The `hive__cacheControl` applications of a supergraph, per location and graph.
fn applications(sdl: &str) -> Hints {
    let mut out = Hints::new();
    let mut read = |ty: &str, field: Option<&str>, directives: &[Directive]| {
        for d in directives.iter().filter(|d| d.name.value == "join__directive") {
            let arg = |n: &str| &d.arguments.iter().find(|a| a.name.value == n).unwrap().value;
            if !matches!(arg("name"), Value::String(s) if s.value == "hive__cacheControl") {
                continue;
            }
            let Value::Object(args) = arg("args") else {
                panic!("args")
            };
            let mut hint = Hint::default();
            for a in &args.fields {
                match (a.name.value.as_str(), &a.value) {
                    ("maxAge", Value::Int(v)) => hint.max_age = Some(v.value.parse().unwrap()),
                    ("scope", Value::Enum(v)) if v.value == "PRIVATE" => hint.private = true,
                    ("inheritMaxAge", Value::Boolean(v)) if v.value => hint.inherit = true,
                    other => panic!("unexpected argument {other:?}"),
                }
            }
            assert_eq!(
                Hint::new(hint.max_age, hint.private, hint.inherit),
                Some(hint),
                "not normalized"
            );
            let Value::List(graphs) = arg("graphs") else {
                panic!("graphs")
            };
            for g in &graphs.values {
                let Value::Enum(g) = g else { panic!("graph") };
                let key = (loc(ty, field), g.value.to_string());
                assert!(
                    out.insert(key, hint).is_none(),
                    "{ty}.{field:?} has graph {} twice",
                    g.value
                );
            }
        }
    };
    for d in parse(sdl).unwrap().definitions {
        let (name, directives, fields) = match &d {
            Definition::ObjectTypeDefinition(t) => (&t.name, &t.directives, &t.fields),
            Definition::InterfaceTypeDefinition(t) => (&t.name, &t.directives, &t.fields),
            _ => continue,
        };
        read(&name.value, None, directives);
        for f in fields {
            read(&name.value, Some(&f.name.value), &f.directives);
        }
    }
    out
}

fn graph(name: &str) -> String {
    name.to_uppercase()
}

/// What the router gives data reached through a field returning `ty` and then `field` on it
/// (3.3, `missing_max_age: zero`): `u32::MAX` for "no limit", and private.
fn router(h: &Hints, ty: &str, field: Option<&str>, g: &str) -> (u32, bool) {
    let get = |l: Location| h.get(&(l, g.to_string())).copied().unwrap_or_default();
    let t = get(loc(ty, None));
    let mut max = match (t.max_age, t.inherit) {
        (Some(m), _) => m,
        (None, true) => u32::MAX,
        (None, false) => 0,
    };
    let mut private = t.private;
    if let Some(f) = field {
        let f = get(loc(ty, Some(f)));
        max = max.min(f.max_age.unwrap_or(u32::MAX));
        private |= f.private;
    }
    (max, private)
}

/// What the subgraph's own directives say for `field` of `o`, read with Apollo's rules: the
/// type's hint (one hint covers every field; differing ones each cover their block) and the
/// field's own.
fn written(o: &Obj, field: &str) -> (u32, bool) {
    let hinted: Vec<Hint> = o.blocks.iter().filter_map(|b| b.and_then(Raw::hint)).collect();
    let covering = if hinted.iter().all(|h| *h == hinted[0]) {
        hinted.first().copied()
    } else {
        o.blocks[o.block_of(field)].and_then(Raw::hint)
    }
    .unwrap_or_default();
    let own = o.own(field).unwrap_or_default();
    (
        covering
            .max_age
            .unwrap_or(u32::MAX)
            .min(own.max_age.unwrap_or(u32::MAX)),
        covering.private || own.private,
    )
}

fn run(subgraphs: &[Subgraph]) -> Result<(Hints, Hints), TestCaseError> {
    let mut expected = Hints::new();
    let mut fails = false;
    for (sg, name) in subgraphs.iter().zip(SUBGRAPHS) {
        match model(sg, name) {
            Ok(hints) => expected.extend(hints.into_iter().map(|(l, h)| ((l, graph(name)), h))),
            Err(()) => fails = true,
        }
    }
    match compose(subgraphs) {
        Err(errors) => {
            prop_assert!(fails, "unexpected errors: {errors:?}");
            prop_assert!(
                errors
                    .iter()
                    .all(|(code, _)| code == "CACHE_CONTROL_BLOCK_WITHOUT_FIELDS"),
                "{errors:?}"
            );
            Err(TestCaseError::reject("block without fields"))
        }
        Ok(sdl) => {
            prop_assert!(!fails, "expected CACHE_CONTROL_BLOCK_WITHOUT_FIELDS:\n{sdl}");
            Ok((expected, applications(&sdl)))
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 2000, max_global_rejects: 100_000, ..ProptestConfig::default() })]

    #[test]
    fn matches_the_model(subgraphs in proptest::collection::vec(subgraph(), SUBGRAPHS.len())) {
        let (expected, actual) = run(&subgraphs)?;
        prop_assert_eq!(expected, actual);
    }

    #[test]
    fn never_less_strict(subgraphs in proptest::collection::vec(subgraph(), SUBGRAPHS.len())) {
        let (_, actual) = run(&subgraphs)?;
        for (sg, name) in subgraphs.iter().zip(SUBGRAPHS) {
            let g = graph(name);
            for (t, o) in sg.objects.iter().enumerate() {
                let Some(o) = o else { continue };
                for f in o.all_fields() {
                    let (max, private) = written(o, f);
                    let (got_max, got_private) = router(&actual, TYPES[t], Some(f), &g);
                    prop_assert!(got_max <= max, "{}.{f} in {name}: maxAge {got_max} > written {max}", TYPES[t]);
                    prop_assert!(got_private || !private, "{}.{f} in {name}: PRIVATE lost", TYPES[t]);
                }
            }
            // Through the interface, never longer or less private than any implementation.
            let interface = format!("I_{name}");
            for t in sg.implementers() {
                for f in std::iter::once(None).chain(sg.interface_fields().into_iter().map(Some)) {
                    let (i_max, i_private) = router(&actual, &interface, f, &g);
                    let (o_max, o_private) = router(&actual, TYPES[t], f, &g);
                    prop_assert!(i_max <= o_max, "{interface}.{f:?} in {name}: {i_max} > {}'s {o_max}", TYPES[t]);
                    prop_assert!(i_private || !o_private, "{interface}.{f:?} in {name}: PRIVATE lost");
                }
            }
        }
    }
}
