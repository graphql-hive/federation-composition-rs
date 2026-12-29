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

/// The number of allocations needed to compose a subgraph.
fn allocations(schema: &str) -> usize {
    let sdl = format!(
        r#"
        extend schema
          @link(url: "https://specs.apollo.dev/federation/v2.13")
          @link(url: "https://specs.apollo.dev/connect/v0.4")
          {schema}
        "#
    );
    let services = [ServiceDefinition::new("products", sdl)];
    let before = ALLOCATIONS.get();
    let result = compose_services(&services).unwrap();
    let after = ALLOCATIONS.get();
    assert!(result.is_success(), "{:?}", result.errors());
    after - before
}

/// Doubling the number of sources should at most triple the allocations, even though each new
/// source is compared with all earlier ones.
#[test]
fn sources_do_not_copy_each_other() {
    let compose = |count: usize| {
        let sources: String = (0..count)
            .map(|i| format!("@connect__source(name: \"api{i}\", http: {{baseURL: \"https://api{i}.example.com\"}})\n"))
            .collect();
        allocations(&format!(
            r#"
            {sources}
            type Query {{ price: Int @connect(source: "api0", http: {{GET: "/price"}}, selection: "$") }}
            "#
        ))
    };
    // the first composition also allocates what later ones reuse
    compose(1);
    let (few, many) = (compose(200), compose(400));
    assert!(
        many < 3 * few,
        "200 sources need {few} allocations, 400 sources need {many}"
    );
}

/// What: connectors that take the same input types do not each copy them.
///
/// How: composes a subgraph with 50 connectors, whose filter argument has 50 nested input types, and one
/// with 100 of both. Twice the schema may need at most three times the allocations.
///
/// Why it fails: expansion creates a schema for each connector. `add_type` in `connectors/expand.rs`
/// copies every input type that the arguments can reach into it, and `synthetic_subgraph` in
/// `satisfiablity/connectors.rs` copies them again. 100 of both need 3.5 times the allocations of 50:
/// about 409,000 instead of 116,000. If neither copies them, it is 2.3 times: about 69,000 instead of
/// 29,000.
#[test]
fn connectors_do_not_copy_shared_input_types() {
    let compose = |count: usize| {
        let connectors: String = (0..count)
            .map(|i| {
                format!(
                    r#"
                    products{i}(filter: ProductFilter): [ID]
                      @connect(http: {{GET: "https://example.com/{i}?query={{$args.filter.query}}"}}, selection: "$")
                    "#
                )
            })
            .collect();
        let filters: String = (0..count).map(|i| format!("field{i}: Filter{i}\n")).collect();
        let types: String = (0..count)
            .map(|i| format!("input Filter{i} {{ eq: Int ne: Int gt: Int gte: Int lt: Int lte: Int }}\n"))
            .collect();
        allocations(&format!(
            r#"
            type Query {{ {connectors} }}
            input ProductFilter {{ query: String {filters} }}
            {types}
            "#
        ))
    };
    // the first composition also allocates what later ones reuse
    compose(1);
    let (few, many) = (compose(50), compose(100));
    assert!(
        many < 3 * few,
        "50 connectors and input types need {few} allocations, 100 of both need {many}"
    );
}
