//! Times composing a supergraph with N `@tag`-based schema contracts, three ways:
//! - `separate`: `compose_services`, then `compose_schema_contract` for each contract;
//! - `skip-sat`: the same, with `skip_satisfiability` on each contract;
//! - `with-contracts`: `compose_services_with_contracts`, deriving each contract from the base.
//!
//! The fixture has no `@tag`, so a seeded share of its types, fields, arguments and enum values
//! is tagged first (see `add_random_tags`). Contract `i` excludes `t{i}` (even `i`), or includes
//! `public` and excludes `t{i}` (odd `i`). Every way's results are checked to be identical before
//! timing.
//!
//!   cargo run -p hive-federation-composition --release --features mimalloc --example contracts_bench -- bench/fixtures/large-graph 10

use std::time::Instant;

use hive_federation_composition::graphql_core::{
    parse, print, Argument, Definition, Directive, FieldDefinition, Value,
};
use hive_federation_composition::{
    compose_schema_contract, compose_services, compose_services_with_contracts, extract_link_implementations,
    ComposeSchemaContractOptions, CompositionResult, SchemaContract, SchemaContractFilter, ServiceDefinition,
};

#[cfg(feature = "mimalloc")]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

const TAGS: [&str; 8] = ["t0", "t1", "t2", "t3", "t4", "t5", "t6", "t7"];

fn main() {
    let mut args = std::env::args().skip(1);
    let dir = args.next().expect("a directory of .graphqls files");
    let runs: usize = args.next().map_or(10, |r| r.parse().unwrap());
    let density: f64 = args.next().map_or(0.3, |d| d.parse().unwrap());

    let mut random = lcg(1);
    let services = load(&dir, &mut random, density);
    // Federation 1 subgraphs can't tag inputs, enums and scalars, so an `include` filter would hide
    // their untagged fields and values: only `exclude` contracts then.
    let exclude_only = services
        .iter()
        .any(|s| !s.sdl.contains("specs.apollo.dev/federation/v2"));
    eprintln!(
        "{dir}: {} subgraphs, {} @tag added{}",
        services.len(),
        services
            .iter()
            .map(|s| s.sdl.matches("tag(name:").count())
            .sum::<usize>(),
        if exclude_only {
            " (Federation 1 subgraphs: exclude contracts only)"
        } else {
            ""
        }
    );

    for n in [0usize, 2, 4, 8] {
        let contracts: Vec<SchemaContract> = (0..n)
            .map(|i| SchemaContract {
                filter: if i % 2 == 0 || exclude_only {
                    SchemaContractFilter::new(Vec::<String>::new(), [TAGS[i]])
                } else {
                    SchemaContractFilter::new(["public"], [TAGS[i]])
                },
                remove_unreachable_types: None,
            })
            .collect();

        let separate = |skip: bool| {
            let options = ComposeSchemaContractOptions {
                skip_satisfiability: skip,
            };
            let base = compose_services(&services).unwrap();
            let contracts: Vec<CompositionResult> = contracts
                .iter()
                .map(|c| compose_schema_contract(&services, &c.filter, true, skip.then_some(&options)).unwrap())
                .collect();
            (base, contracts)
        };
        let with_contracts = || {
            let r = compose_services_with_contracts(&services, &contracts).unwrap();
            (r.supergraph, r.contracts)
        };

        // The three ways agree.
        let (base, expected) = separate(false);
        if let Some(errors) = base.errors() {
            panic!(
                "the base does not compose: {} errors, first: {}",
                errors.len(),
                errors[0].message
            );
        }
        let describe = |r: &CompositionResult| match r.errors() {
            Some(errors) => Err(errors.iter().map(|e| e.message.clone()).collect::<Vec<_>>()),
            None => Ok(r.supergraph_sdl().unwrap().to_string()),
        };
        for (name, (b, cs)) in [("skip-sat", separate(true)), ("with-contracts", with_contracts())] {
            assert_eq!(describe(&b), describe(&base), "{name}: base");
            for (i, (c, e)) in cs.iter().zip(&expected).enumerate() {
                assert_eq!(describe(c), describe(e), "{name}: contract {i}");
            }
        }
        let failed = expected.iter().filter(|c| c.errors().is_some()).count();
        for (i, c) in expected.iter().enumerate() {
            if let Some(errors) = c.errors() {
                eprintln!("  contract {i}: {} errors, first: {}", errors.len(), errors[0].message);
            }
        }

        let mut line = format!("base + {n} contracts ({failed} fail):");
        for (name, f) in [
            ("separate", &(|| drop(separate(false))) as &dyn Fn()),
            ("skip-sat", &|| drop(separate(true))),
            ("with-contracts", &|| drop(with_contracts())),
        ] {
            let mut times: Vec<f64> = (0..runs)
                .map(|_| {
                    let t = Instant::now();
                    f();
                    t.elapsed().as_secs_f64() * 1000.0
                })
                .collect();
            times.sort_by(|a, b| a.partial_cmp(b).unwrap());
            line += &format!("  {name} {:.1} ms", times[runs / 2]);
        }
        println!("{line}");
    }
}

fn load(dir: &str, random: &mut dyn FnMut() -> f64, density: f64) -> Vec<ServiceDefinition> {
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "graphqls" || e == "graphql"))
        .collect();
    files.sort();
    files
        .iter()
        .map(|path| {
            let stem = path.file_stem().unwrap().to_string_lossy().into_owned();
            let name = stem.split_once("__").map_or(stem.clone(), |(_, n)| n.to_owned());
            let sdl = std::fs::read_to_string(path).unwrap();
            ServiceDefinition::new(name, add_random_tags(&sdl, random, density))
        })
        .collect()
}

/// The linear congruential generator of upstream's contract tests.
fn lcg(mut seed: u32) -> impl FnMut() -> f64 {
    move || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        f64::from(seed) / 2f64.powi(32)
    }
}

/// Tags the subgraph the way contracts are usually set up: every type gets `@tag(name: "public")`
/// (its fields and arguments inherit it), and a share (`density`) of the fields of object types
/// gets a feature tag, `t0`..`t7`. The first field of a type, fields of types that implement an
/// interface and `@external` fields stay untagged, so excluding a tag never hides a whole type, an
/// interface's implementation or an external field.
fn add_random_tags(sdl: &str, random: &mut dyn FnMut() -> f64, density: f64) -> String {
    let document = parse(sdl).unwrap();
    let links = extract_link_implementations(&document).unwrap();
    let tag_name = links.resolve_import_name("https://specs.apollo.dev/federation", "@tag");
    let federation_2 = sdl.contains("specs.apollo.dev/federation/v2");
    let tag = |name: &str| Directive::new(tag_name.clone(), vec![Argument::new("name", Value::string(name))]);
    let mut tag_fields = |fields: &mut Vec<FieldDefinition>, implements: bool| {
        if implements {
            return;
        }
        for field in fields.iter_mut().skip(1) {
            if field.directives.iter().any(|d| d.name.value.ends_with("external")) || random() > density {
                continue;
            }
            field
                .directives
                .push(tag(TAGS[(random() * TAGS.len() as f64) as usize]));
        }
    };

    let mut tagged = document.clone();
    for definition in &mut tagged.definitions {
        match definition {
            Definition::ObjectTypeDefinition(n) => {
                n.directives.push(tag("public"));
                tag_fields(&mut n.fields, !n.interfaces.is_empty());
            }
            Definition::ObjectTypeExtension(n) => {
                n.directives.push(tag("public"));
                tag_fields(&mut n.fields, !n.interfaces.is_empty());
            }
            Definition::InterfaceTypeDefinition(n) => n.directives.push(tag("public")),
            Definition::UnionTypeDefinition(n) => n.directives.push(tag("public")),
            // Federation 1's `@tag` is only on fields, objects, interfaces and unions.
            Definition::InputObjectTypeDefinition(n) if federation_2 => n.directives.push(tag("public")),
            Definition::EnumTypeDefinition(n) if federation_2 => n.directives.push(tag("public")),
            Definition::ScalarTypeDefinition(n) if federation_2 => n.directives.push(tag("public")),
            _ => {}
        }
    }
    // `@tag` is written under the name the subgraph resolves it to (`federation__tag` when the
    // federation link does not import it).
    print(&tagged)
}
