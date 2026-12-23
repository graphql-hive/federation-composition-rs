//! Counts the memory allocations of connector compositions. Unlike a duration, the count is the same
//! on every run, so a test can depend on it.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use hive_federation_composition::{compose_services, ServiceDefinition};

struct Counting;

// per thread, because tests run in parallel
thread_local!(static ALLOCATIONS: Cell<usize> = const { Cell::new(0) });

// SAFETY: passes every call on to `System` unchanged. The counter neither allocates nor has a
// destructor, so it can be used at any time.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.set(ALLOCATIONS.get() + 1);
        System.alloc(layout)
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        System.dealloc(ptr, layout)
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// The number of allocations needed to compose a subgraph with `count` sources.
fn allocations(count: usize) -> usize {
    let sources: String = (0..count)
        .map(|i| format!("@connect__source(name: \"api{i}\", http: {{baseURL: \"https://api{i}.example.com\"}})\n"))
        .collect();
    let sdl = format!(
        r#"
        extend schema
          @link(url: "https://specs.apollo.dev/federation/v2.13")
          @link(url: "https://specs.apollo.dev/connect/v0.4")
          {sources}
        type Query {{ price: Int @connect(source: "api0", http: {{GET: "/price"}}, selection: "$") }}
        "#
    );
    let services = [ServiceDefinition::new("products", sdl)];
    let before = ALLOCATIONS.get();
    let result = compose_services(&services).unwrap();
    let after = ALLOCATIONS.get();
    assert!(result.is_success(), "{:?}", result.errors());
    after - before
}

/// What: the allocations of a composition grow in proportion to its number of sources, not faster.
///
/// How: composes a subgraph with 200 sources and one with 400. Twice the sources may need at most
/// three times the allocations.
///
/// Why it fails: for each new directive, `add_directive` in `specifications/join.rs` copies and sorts
/// the arguments of all earlier ones, to see if one of them is the same. 400 sources need 3.6 times
/// the allocations of 200: about 357,000 instead of 99,000. If the arguments are compared without a
/// copy, it is 1.9 times: about 36,000 instead of 19,000.
#[test]
fn sources_do_not_copy_each_other() {
    // the first composition also allocates what later ones reuse
    allocations(1);
    let (few, many) = (allocations(200), allocations(400));
    assert!(
        many < 3 * few,
        "200 sources need {few} allocations, 400 sources need {many}"
    );
}
