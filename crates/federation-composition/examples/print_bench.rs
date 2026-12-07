// Times both printers on parsed documents: graphql-js `print` over every subgraph SDL of a
// fixture, and the supergraph printer over the fixture's composed supergraph. Counts allocations.
//
//   cargo run -p hive-federation-composition --release --example print_bench -- bench/fixtures/edge0 5
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::Instant;

use hive_federation_composition::graphql_core::parse;
use hive_federation_composition::{compose_services, CompositionResult, ServiceDefinition};

struct Counting;
static ALLOCS: AtomicUsize = AtomicUsize::new(0);
static BYTES: AtomicUsize = AtomicUsize::new(0);
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Relaxed);
        BYTES.fetch_add(l.size(), Relaxed);
        System.alloc(l)
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        System.dealloc(p, l)
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        ALLOCS.fetch_add(1, Relaxed);
        BYTES.fetch_add(n, Relaxed);
        System.realloc(p, l, n)
    }
}
#[global_allocator]
static GLOBAL: Counting = Counting;

fn time(label: &str, runs: usize, mut f: impl FnMut() -> usize) {
    let mut times = Vec::new();
    let (a0, b0) = (ALLOCS.load(Relaxed), BYTES.load(Relaxed));
    let mut out = 0;
    for _ in 0..runs {
        let t = Instant::now();
        out = f();
        times.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    times.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let (a, b) = ((ALLOCS.load(Relaxed) - a0) / runs, (BYTES.load(Relaxed) - b0) / runs);
    println!(
        "{label:<28} min {:>8.2} ms  median {:>8.2} ms  {:>9} allocs  {:>8.1} MB allocated  {:>6.1} MB out",
        times[0],
        times[runs / 2],
        a,
        b as f64 / 1e6,
        out as f64 / 1e6
    );
}

fn main() {
    let dir = std::env::args().nth(1).unwrap();
    let runs: usize = std::env::args().nth(2).map_or(10, |r| r.parse().unwrap());
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "graphqls"))
        .collect();
    files.sort();
    let sdls: Vec<(String, String)> = files
        .iter()
        .map(|p| {
            (
                {
                    let stem = p.file_stem().unwrap().to_string_lossy().into_owned();
                    stem.split_once("__").map_or(stem.clone(), |(_, n)| n.to_owned())
                },
                std::fs::read_to_string(p).unwrap(),
            )
        })
        .collect();
    let docs: Vec<_> = sdls.iter().map(|(_, s)| parse(s).unwrap()).collect();
    time("graphql_core::print subgraphs", runs, || {
        docs.iter()
            .map(|d| hive_federation_composition::graphql_core::print(d).len())
            .sum()
    });

    let services: Vec<_> = sdls
        .iter()
        .map(|(n, s)| ServiceDefinition::new(n.clone(), s.clone()))
        .collect();
    let CompositionResult::Success(success) = compose_services(&services).unwrap() else {
        panic!("composition failed")
    };
    let supergraph = parse(success.supergraph_sdl()).unwrap();
    time("supergraph printer", runs, || {
        hive_federation_composition::__internal::graphql::printer::print(&supergraph).len()
    });
    time("graphql_core::print supergraph", runs, || {
        hive_federation_composition::graphql_core::print(&supergraph).len()
    });
}
