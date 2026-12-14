//! WebAssembly bindings of `hive_federation_composition`, for the npm package
//! @graphql-hive/federation-composition-wasm (packages/federation-composition-wasm/). The API is the one of the Node-API addon
//! (crates/federation-composition-napi, the npm package @graphql-hive/federation-composition-napi):
//! each subgraph's SDL goes in as a string and is parsed in Rust, the supergraph SDL comes out.
//!
//! Conventions shared with `packages/federation-composition-wasm/index.js`:
//!
//! * Arguments are JSON, as UTF-8 bytes (`&[u8]`, a `Uint8Array` the wrapper encodes): wasm-bindgen
//!   copies those, while it re-encodes a `&str` argument in JS.
//! * A composition is returned as a [`Composition`], kept on the Rust side: the wrapper reads its
//!   errors or SDLs when JS asks for them, as the addon's `CompositionSuccess`.
//! * What the library throws (and SDL that does not parse) is thrown as a JS `Error` with the
//!   library's message, as the addon does.
//! * A Rust panic traps the instance. The panic hook records the payload first; the wrapper reads
//!   it with [`take_panic_message`], throws an `Error` with that message and loads a fresh
//!   instance.
//! * A memory limit ([`set_memory_limit`]) makes an allocation beyond it fail, which aborts and
//!   so traps the instance as a panic does; [`memory_limit_exceeded`] tells the two apart.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use fc::__internal::subgraph::validation::validate_subgraph::InternalOptions as CoreInternalOptions;
use hive_federation_composition as fc;
use serde::{Deserialize, Serialize};
use wasm_bindgen::prelude::*;

// This crate is the final WebAssembly artifact, so it picks the allocator (the library crates
// never do). Talc instead of the default dlmalloc: measured on the corpus (through the former
// graphql-js document API), 2-3% faster (huge-schema 304 -> 298 ms, test-suite geomean 0.302 -> 0.294 ms); rlsf was
// slower than dlmalloc. Talc needs no `getrandom`. It grows the memory through `GeometricGrow`
// instead of talc's own `WasmGrowAndExtend`, see there.
#[cfg(all(target_family = "wasm", not(target_feature = "atomics")))]
#[global_allocator]
static ALLOCATOR: talc::cell::TalcSyncCell<GeometricGrow, talc::wasm::WasmBinning> =
    talc::cell::TalcSyncCell::new_wasm(GeometricGrow { end: None });

/// Talc's `WasmGrowAndExtend` with geometric growth: each `memory.grow` adds at least a quarter
/// of the current memory instead of just enough for the allocation (often one 64 KiB page).
///
/// V8 runs a full GC every dozen or so `memory.grow` calls (each grow detaches the old
/// `ArrayBuffer` and accounts the whole memory as new external memory), and a full GC marks the
/// whole JS heap, which holds the callers' graphql-js documents. Growing page by page to 1.4 GB
/// on a 745-subgraph schema made `compose_services` spend 70% of its 450 s in GC; with geometric
/// growth the memory grows a few dozen times instead of tens of thousands. Pages grown but not
/// yet used are never touched, so they cost address space, not resident memory.
#[cfg(target_family = "wasm")]
#[derive(Debug)]
pub struct GeometricGrow {
    end: Option<std::ptr::NonNull<u8>>,
}

#[cfg(target_family = "wasm")]
// SAFETY: only uses the `talc` it is given and does not allocate.
unsafe impl talc::source::Source for GeometricGrow {
    fn acquire<B: talc::base::binning::Binning>(
        talc: &mut talc::base::Talc<Self, B>,
        layout: std::alloc::Layout,
    ) -> Result<(), ()> {
        use core::arch::wasm32::{memory_grow, memory_size};
        const PAGE: usize = 64 * 1024;
        const MIN_PAGES: usize = 16; // 1 MiB

        // Enough for `layout` with talc's chunk overhead and alignment (talc's own computation
        // is private; this is an upper bound of it).
        let needed = (layout.size() + layout.align() + 3 * talc::base::CHUNK_UNIT).div_ceil(PAGE);
        // The pages the memory limit still allows (see `set_memory_limit`).
        let allowed = MEMORY_LIMIT_PAGES
            .load(Ordering::Relaxed)
            .saturating_sub(memory_size::<0>());
        if needed > allowed {
            // The failed allocation aborts, which traps the instance.
            MEMORY_LIMIT_EXCEEDED.store(true, Ordering::Relaxed);
            return Err(());
        }
        let wanted = needed.max(memory_size::<0>() / 4).max(MIN_PAGES).min(allowed);
        // Near the 4 GiB limit the geometric step can fail where the needed one still fits.
        let (prev, delta) = match memory_grow::<0>(wanted) {
            usize::MAX if wanted > needed => (memory_grow::<0>(needed), needed),
            prev => (prev, wanted),
        };
        if prev == usize::MAX {
            return Err(());
        }

        let base = (prev * PAGE) as *mut u8;
        let new_end = base.wrapping_add(delta * PAGE);
        if let Some(old_end) = talc.source.end.take() {
            if old_end.as_ptr() == base {
                // SAFETY: the memory from `old_end` to `new_end` was just grown and is unused.
                talc.source.end = Some(unsafe { talc.extend(old_end, new_end) });
                return Ok(());
            }
        }
        // SAFETY: the memory was just grown and is unused.
        talc.source.end = unsafe { talc.claim(base, delta * PAGE) };
        Ok(())
    }
}

/// The most pages the memory may grow to; `usize::MAX` for no limit.
static MEMORY_LIMIT_PAGES: AtomicUsize = AtomicUsize::new(usize::MAX);
/// Whether an allocation failed because of the memory limit. Read after a trap, so it must not
/// allocate.
static MEMORY_LIMIT_EXCEEDED: AtomicBool = AtomicBool::new(false);

/// Limits the memory of this instance to `bytes` (rounded down to whole 64 KiB pages), or
/// removes the limit (`undefined`). An allocation beyond it fails, and a failed allocation aborts:
/// it traps this instance only, and [`memory_limit_exceeded`] returns `true` afterwards. Memory
/// already grown is kept, as WebAssembly memory never shrinks.
#[wasm_bindgen]
pub fn set_memory_limit(bytes: Option<f64>) {
    let pages = match bytes {
        Some(bytes) if bytes.is_finite() && bytes >= 0.0 => (bytes / 65536.0) as usize,
        _ => usize::MAX,
    };
    MEMORY_LIMIT_PAGES.store(pages, Ordering::Relaxed);
}

/// Whether an allocation failed because of the memory limit: what trapped the instance. Does not
/// allocate.
#[wasm_bindgen]
pub fn memory_limit_exceeded() -> bool {
    MEMORY_LIMIT_EXCEEDED.load(Ordering::Relaxed)
}

/// The size of this instance's memory in bytes: the most it ever used, as it never shrinks.
#[wasm_bindgen]
pub fn memory_size_bytes() -> f64 {
    #[cfg(target_family = "wasm")]
    return (core::arch::wasm32::memory_size::<0>() * 65536) as f64;
    #[cfg(not(target_family = "wasm"))]
    return 0.0;
}

thread_local! {
    static LAST_PANIC: RefCell<Option<PanicInfo>> = const { RefCell::new(None) };
}

#[derive(Serialize)]
struct PanicInfo {
    message: String,
    location: Option<String>,
}

#[wasm_bindgen(start)]
fn start() {
    std::panic::set_hook(Box::new(|info| {
        let payload = info.payload();
        let message = if let Some(s) = payload.downcast_ref::<&str>() {
            (*s).to_owned()
        } else if let Some(s) = payload.downcast_ref::<String>() {
            s.clone()
        } else {
            "Rust panic with a non-string payload".to_owned()
        };
        let location = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()));
        LAST_PANIC.with(|p| *p.borrow_mut() = Some(PanicInfo { message, location }));
    }));
}

/// The message and location of the last panic, as JSON `{ message, location }`, or `undefined`.
/// Clears it.
#[wasm_bindgen]
pub fn take_panic_message() -> Option<String> {
    LAST_PANIC
        .with(|p| p.borrow_mut().take())
        .map(|info| serde_json::to_string(&info).unwrap())
}

type JsResult<T> = Result<T, JsValue>;

/// A JS `Error` with `message`.
fn js_error(message: &str) -> JsValue {
    js_sys::Error::new(message).into()
}

fn from_json<'a, T: Deserialize<'a>>(what: &str, json: &'a [u8]) -> JsResult<T> {
    serde_json::from_slice(json).map_err(|e| js_error(&format!("invalid {what}: {e}")))
}

/// A subgraph's `{ name, url? }`. Its SDL is passed apart, as a string: JS writes it straight
/// into the memory, without a JSON copy on either side.
#[derive(Deserialize)]
struct Service {
    name: String,
    url: Option<String>,
}

/// Upstream's `__internal` argument of `composeServices`: `{ disableValidationRules? }`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct InternalOptions {
    disable_validation_rules: Option<Vec<String>>,
}

/// A schema contract: `{ filter: { include, exclude }, removeUnreachableTypes? }`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SchemaContract {
    filter: ContractFilter,
    remove_unreachable_types: Option<bool>,
}

#[derive(Deserialize)]
struct ContractFilter {
    include: Vec<String>,
    exclude: Vec<String>,
}

/// A composition error: the message and `extensions.code`.
#[derive(Serialize)]
struct CompositionError<'a> {
    message: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    code: Option<&'a str>,
}

/// A composition's result: the crate's own `CompositionResult`, kept on the Rust side. Its SDLs
/// are read when JS asks for them (index.js reads each once), and the public schema is the
/// crate's own, descriptions included, not one rebuilt from the printed SDL.
#[wasm_bindgen]
pub struct Composition {
    inner: fc::CompositionResult,
}

#[wasm_bindgen]
impl Composition {
    /// The errors of a failed composition, as JSON `{ message, code? }[]`, or `undefined`.
    pub fn errors(&self) -> Option<String> {
        match &self.inner {
            fc::CompositionResult::Success(_) => None,
            fc::CompositionResult::Failure(failure) => {
                let errors: Vec<CompositionError> = failure
                    .errors()
                    .iter()
                    .map(|e| CompositionError {
                        message: &e.message,
                        code: e.code(),
                    })
                    .collect();
                Some(serde_json::to_string(&errors).unwrap())
            }
        }
    }

    /// The supergraph SDL of a successful composition: upstream's `supergraphSdl` getter.
    ///
    /// PERF: a `JsString` decoded straight from the result's SDL: returning a `String` would copy
    /// it in the WebAssembly memory first, and that copy (30 MB on a 745-subgraph schema) grew
    /// the memory past the composition's own peak.
    pub fn supergraph_sdl(&self) -> Option<js_sys::JsString> {
        match &self.inner {
            fc::CompositionResult::Success(success) => Some(success.supergraph_sdl().into()),
            fc::CompositionResult::Failure(_) => None,
        }
    }

    /// The distinct `@tag(name:)` values of a successful composition's supergraph, sorted, or
    /// `undefined`: collected while composing, so the SDL needs no parsing for them. Not in
    /// upstream.
    pub fn tags(&self) -> Option<Vec<String>> {
        match &self.inner {
            fc::CompositionResult::Success(success) => Some(success.tags().to_vec()),
            fc::CompositionResult::Failure(_) => None,
        }
    }

    /// The public schema's SDL of a successful composition: upstream's `publicSdl` getter.
    /// Throws where upstream's `transformSupergraphToPublicSchema` throws.
    /// A `JsString`, decoded straight from the result's SDL as `supergraph_sdl` is.
    pub fn public_sdl(&self) -> JsResult<Option<js_sys::JsString>> {
        match &self.inner {
            fc::CompositionResult::Success(success) => success
                .public_sdl()
                .map(|sdl| Some(sdl.into()))
                .map_err(|e| js_error(e.message())),
            fc::CompositionResult::Failure(_) => Ok(None),
        }
    }
}

fn service_definitions(json: &[u8], sdls: Vec<String>) -> JsResult<Vec<fc::ServiceDefinition>> {
    let services = from_json::<Vec<Service>>("services", json)?;
    if services.len() != sdls.len() {
        return Err(js_error("invalid services: one SDL per service"));
    }
    Ok(services
        .into_iter()
        .zip(sdls)
        .map(|(s, sdl)| fc::ServiceDefinition {
            name: s.name,
            url: s.url,
            sdl,
        })
        .collect())
}

/// Parses each subgraph's SDL and composes them: upstream's `composeServices(services, __internal?)`.
///
/// Throws where upstream throws, and for SDL that does not parse.
#[wasm_bindgen]
pub fn compose_services(
    services_json: &[u8],
    sdls: Vec<String>,
    internal_json: Option<Vec<u8>>,
) -> JsResult<Composition> {
    // Each SDL is dropped once its subgraph's state is built.
    let services = service_definitions(services_json, sdls)?;
    // Only upstream's test suite passes `__internal`.
    let internal = internal_json
        .map(|json| from_json::<InternalOptions>("__internal", &json))
        .transpose()?
        .map(|i| CoreInternalOptions {
            disable_validation_rules: i.disable_validation_rules,
        });
    // Each subgraph's SDL is parsed when composition reads it and the document dropped right after;
    // a syntax error throws. The parser enforces the input limits (nesting depth).
    let result = fc::__internal::compose::compose_owned_services_sdl(services, internal.as_ref())
        .map_err(|e| js_error(e.message()))?;
    Ok(Composition { inner: result })
}

/// Parses each subgraph's SDL and composes the supergraph and its schema contracts in one go:
/// upstream's `composeServicesWithContracts(services, contracts)`. Returns the supergraph's
/// composition, then each contract's, in the order of the contracts.
///
/// Throws where upstream throws, and for SDL that does not parse.
#[wasm_bindgen]
pub fn compose_services_with_contracts(
    services_json: &[u8],
    sdls: Vec<String>,
    contracts_json: &[u8],
) -> JsResult<Vec<Composition>> {
    let services = service_definitions(services_json, sdls)?;
    let contracts: Vec<fc::SchemaContract> = from_json::<Vec<SchemaContract>>("contracts", contracts_json)?
        .into_iter()
        .map(|c| fc::SchemaContract {
            filter: fc::SchemaContractFilter::new(c.filter.include, c.filter.exclude),
            remove_unreachable_types: c.remove_unreachable_types,
        })
        .collect();
    let result = fc::compose_services_with_contracts(&services, &contracts).map_err(|e| js_error(e.message()))?;
    drop(services);
    let mut out = Vec::with_capacity(1 + result.contracts.len());
    out.push(Composition {
        inner: result.supergraph,
    });
    out.extend(result.contracts.into_iter().map(|inner| Composition { inner }));
    Ok(out)
}
