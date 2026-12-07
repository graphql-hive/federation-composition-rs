//! Peak heap and time of composing a fixture from SDL (parse included).
//! `fixture_bench <corpus-case-id | dir-of-.graphqls> <runs>`
use std::alloc::{GlobalAlloc, Layout};

// The allocator under the counting one: the system's, or mimalloc with `--features mimalloc`.
#[cfg(feature = "mimalloc")]
use mimalloc::MiMalloc as Inner;
#[cfg(not(feature = "mimalloc"))]
use std::alloc::System as Inner;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::Instant;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
struct Counting;
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let live = LIVE.fetch_add(l.size(), Relaxed) + l.size();
        PEAK.fetch_max(live, Relaxed);
        unsafe { Inner.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        LIVE.fetch_sub(l.size(), Relaxed);
        unsafe { Inner.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        if n > l.size() {
            let live = LIVE.fetch_add(n - l.size(), Relaxed) + n - l.size();
            PEAK.fetch_max(live, Relaxed);
        } else {
            LIVE.fetch_sub(l.size() - n, Relaxed);
        }
        unsafe { Inner.realloc(p, l, n) }
    }
}
#[global_allocator]
static GLOBAL: Counting = Counting;

/// (name, url, sdl) of every subgraph.
fn load(source: &str) -> Vec<(String, Option<String>, String)> {
    if std::path::Path::new(source).is_dir() {
        let mut files: Vec<_> = std::fs::read_dir(source)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|x| x == "graphqls"))
            .collect();
        files.sort();
        return files
            .iter()
            .map(|p| {
                // `0007__name.graphqls` keeps the corpus order; the subgraph is `name`.
                let stem = p.file_stem().unwrap().to_string_lossy().into_owned();
                let name = stem.split_once("__").map_or(stem.clone(), |(_, n)| n.to_string());
                (name, None, std::fs::read_to_string(p).unwrap())
            })
            .collect();
    }
    let corpus = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../conformance/out/corpus.jsonl"
    ))
    .unwrap();
    let needle = format!("\"id\":\"{source}\"");
    let line = corpus.lines().find(|l| l.contains(&needle)).expect("case");
    let case: serde_json::Value = serde_json::from_str(line).unwrap();
    case["services"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            let doc: hive_federation_composition::graphql_core::Document =
                serde_json::from_value(s["typeDefs"].clone()).unwrap();
            (
                s["name"].as_str().unwrap().to_string(),
                s["url"].as_str().map(str::to_string),
                hive_federation_composition::graphql_core::print(&doc),
            )
        })
        .collect()
}

#[cfg(feature = "mimalloc")]
unsafe extern "C" {
    fn mi_option_set(option: std::ffi::c_int, value: std::ffi::c_long);
}

fn main() {
    // `mi_option_purge_delay` (15 in mimalloc v2): return freed pages at once, as the addon does.
    #[cfg(feature = "mimalloc")]
    // SAFETY: sets an option before anything is allocated by the composition.
    unsafe {
        mi_option_set(15, 0)
    };
    let mut args = std::env::args().skip(1);
    let source = args.next().unwrap();
    let runs: usize = args.next().map(|s| s.parse().unwrap()).unwrap_or(10);
    let subgraphs = load(&source);
    let mut times = Vec::new();
    let mut peaks = Vec::new();
    for _ in 0..runs {
        let base = LIVE.load(Relaxed);
        PEAK.store(base, Relaxed);
        let start = Instant::now();
        let ok = compose(&subgraphs);
        times.push(start.elapsed().as_secs_f64() * 1000.0);
        peaks.push((PEAK.load(Relaxed) - base) as f64 / 1048576.0);
        assert!(ok, "composition succeeds");
    }
    times.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let sdl: usize = subgraphs.iter().map(|s| s.2.len()).sum();
    println!("{{\"source\":\"{source}\",\"subgraphs\":{},\"sdl_mb\":{:.2},\"runs\":{runs},\"min_ms\":{:.2},\"median_ms\":{:.2},\"peak_mb\":{:.1}}}",
        subgraphs.len(), sdl as f64 / 1048576.0, times[0], times[times.len() / 2], peaks.iter().cloned().fold(0.0, f64::max));
}
fn compose(subgraphs: &[(String, Option<String>, String)]) -> bool {
    use hive_federation_composition::{compose_services, ServiceDefinition};
    let services: Vec<ServiceDefinition> = subgraphs
        .iter()
        .map(|(n, u, sdl)| ServiceDefinition {
            name: n.clone(),
            url: u.clone(),
            sdl: sdl.clone(),
        })
        .collect();
    let result = compose_services(&services).expect("no throw");
    let ok = result.is_success();
    if let hive_federation_composition::CompositionResult::Success(s) = &result {
        std::hint::black_box(s.supergraph_sdl());
    }
    ok
}
