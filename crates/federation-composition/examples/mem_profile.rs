//! Heap profile of one composition of a directory of `.graphqls` subgraphs.
//!
//! `cargo run -p hive-federation-composition --release --example mem_profile -- <dir> [pause-at-MB] [pause-secs]`
//!
//! With `CONTRACTS=<n>`, composes with `n` contracts (contract `i` excludes the tag `t<i>`) and also
//! reports the memory after reading every SDL; with `DUMP=<dir>` too, writes them there.
//!
//! Prints live heap bytes every 100 ms and the peak. With `pause-at-MB`, the first allocation that
//! takes the live heap past it sleeps `pause-secs` (default 20) so `malloc_history -callTree` can
//! read the process at that point (run with `MallocStackLogging=1`).

use std::alloc::{GlobalAlloc, Layout};

// The allocator under the counting one: the system's, or mimalloc with `--features mimalloc`.
#[cfg(feature = "mimalloc")]
use mimalloc::MiMalloc as Inner;
#[cfg(not(feature = "mimalloc"))]
use std::alloc::System as Inner;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

use hive_federation_composition::ServiceDefinition;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
static PAUSE_AT: AtomicUsize = AtomicUsize::new(usize::MAX);
static PAUSE_SECS: AtomicUsize = AtomicUsize::new(20);
static PAUSED: AtomicBool = AtomicBool::new(false);

struct Counting;

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let live = LIVE.fetch_add(layout.size(), Relaxed) + layout.size();
        PEAK.fetch_max(live, Relaxed);
        if live >= PAUSE_AT.load(Relaxed) && !PAUSED.swap(true, Relaxed) {
            std::thread::sleep(Duration::from_secs(PAUSE_SECS.load(Relaxed) as u64));
        }
        unsafe { Inner.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Relaxed);
        unsafe { Inner.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if new_size > layout.size() {
            let live = LIVE.fetch_add(new_size - layout.size(), Relaxed) + new_size - layout.size();
            PEAK.fetch_max(live, Relaxed);
            if live >= PAUSE_AT.load(Relaxed) && !PAUSED.swap(true, Relaxed) {
                std::thread::sleep(Duration::from_secs(PAUSE_SECS.load(Relaxed) as u64));
            }
        } else {
            LIVE.fetch_sub(layout.size() - new_size, Relaxed);
        }
        unsafe { Inner.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

fn mb(bytes: usize) -> f64 {
    bytes as f64 / 1_048_576.0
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
    let dir = args.next().expect("a directory of .graphqls files");
    if let Some(at) = args.next() {
        PAUSE_AT.store(at.parse::<usize>().expect("pause-at-MB") << 20, Relaxed);
    }
    if let Some(secs) = args.next() {
        PAUSE_SECS.store(secs.parse().expect("pause-secs"), Relaxed);
    }
    eprintln!("pid {}", std::process::id());

    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .expect("readable directory")
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "graphqls"))
        .collect();
    files.sort();
    let services: Vec<ServiceDefinition> = files
        .iter()
        .map(|p| ServiceDefinition {
            name: p.file_stem().unwrap().to_string_lossy().into_owned(),
            url: None,
            sdl: std::fs::read_to_string(p).unwrap(),
        })
        .collect();
    let base = LIVE.load(Relaxed);
    PEAK.store(base, Relaxed);
    eprintln!("read {} subgraphs: live {:.1} MB", services.len(), mb(base));

    let start = Instant::now();
    let sampler = std::thread::spawn(move || {
        let mut last = 0;
        while !DONE.load(Relaxed) {
            std::thread::sleep(Duration::from_millis(100));
            let live = LIVE.load(Relaxed);
            if live.abs_diff(last) > 8 << 20 {
                eprintln!(
                    "{:6.2}s  live {:8.1} MB",
                    start.elapsed().as_secs_f64(),
                    mb(live - base)
                );
                last = live;
            }
        }
    });
    let contracts: Option<usize> = std::env::var("CONTRACTS")
        .ok()
        .map(|n| n.parse().expect("CONTRACTS=<n>"));
    let results = match contracts {
        None => vec![hive_federation_composition::compose_services(&services).expect("no throw")],
        Some(n) => {
            let contracts: Vec<_> = (0..n)
                .map(|i| hive_federation_composition::SchemaContract {
                    filter: hive_federation_composition::SchemaContractFilter::new(
                        Vec::<String>::new(),
                        [format!("t{i}")],
                    ),
                    remove_unreachable_types: None,
                })
                .collect();
            let result =
                hive_federation_composition::compose_services_with_contracts(&services, &contracts).expect("no throw");
            std::iter::once(result.supergraph).chain(result.contracts).collect()
        }
    };
    DONE.store(true, Relaxed);
    sampler.join().unwrap();
    let ok = results.iter().all(|r| r.is_success());
    eprintln!(
        "composed (success={ok}) in {:.2}s: peak {:.1} MB ({:.1} MB above inputs), result live {:.1} MB",
        start.elapsed().as_secs_f64(),
        mb(PEAK.load(Relaxed)),
        mb(PEAK.load(Relaxed) - base),
        mb(LIVE.load(Relaxed) - base)
    );
    if contracts.is_some() {
        let mut chars = 0;
        let dump = std::env::var("DUMP").ok();
        for (i, result) in results.iter().enumerate() {
            if let Some(success) = result.as_success() {
                let (supergraph, public) = (success.supergraph_sdl(), success.public_sdl().expect("public schema"));
                chars += supergraph.len() + public.len();
                if let Some(dir) = &dump {
                    std::fs::write(format!("{dir}/{i}.supergraph.graphql"), supergraph).unwrap();
                    std::fs::write(format!("{dir}/{i}.public.graphql"), public).unwrap();
                }
            }
        }
        eprintln!(
            "read every SDL ({:.1} MB) at {:.2}s: peak {:.1} MB above inputs, results live {:.1} MB",
            mb(chars),
            start.elapsed().as_secs_f64(),
            mb(PEAK.load(Relaxed) - base),
            mb(LIVE.load(Relaxed) - base)
        );
    }
}

static DONE: AtomicBool = AtomicBool::new(false);
