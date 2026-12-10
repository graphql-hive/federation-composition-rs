//! Node-API bindings of `hive_federation_composition`, built with napi-rs.
//!
//! The addon takes each subgraph's SDL as a string and parses it in Rust, so nothing but strings
//! crosses the boundary. The WebAssembly package (crates/federation-composition-wasm, packages/federation-composition-wasm/) has the
//! same API:
//!
//! ```js
//! const { composeServices } = require("@graphql-hive/federation-composition-napi");
//! const { supergraphSdl, errors } = composeServices([{ name: "users", sdl: "type Query { me: String }" }]);
//! ```
//!
//! `pnpm napi:build` builds the addon; packages/federation-composition-napi/ is the npm package @graphql-hive/federation-composition-napi.
#![cfg(not(target_family = "wasm"))]

use hive_federation_composition::__internal::subgraph::validation::validate_subgraph::InternalOptions as CoreInternalOptions;
use hive_federation_composition::CompositionResult as CoreResult;
use hive_federation_composition::{SchemaContract as CoreSchemaContract, SchemaContractFilter, ServiceDefinition};
use napi::bindgen_prelude::BufferSlice;
use napi::Env;
use napi_derive::napi;

// The addon is a final artifact, so it picks the allocator: mimalloc (v2) returns freed memory to
// the system sooner than the platform allocators, which keeps the process footprint near the heap.
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// `mi_option_purge_delay` of mimalloc v2's `mi_option_e`.
const MI_OPTION_PURGE_DELAY: std::ffi::c_int = 15;

// In the mimalloc library the `mimalloc` crate links (its Rust bindings only declare it with the
// `extended` feature).
unsafe extern "C" {
    fn mi_option_set(option: std::ffi::c_int, value: std::ffi::c_long);
}

/// Returns freed pages to the system at once instead of after mimalloc's default 10 ms: a
/// composition frees and allocates in bursts, and the delay lets the footprint grow by ~90 MB.
fn purge_freed_memory_at_once() {
    // SAFETY: sets an option; mimalloc reads it on each purge.
    unsafe { mi_option_set(MI_OPTION_PURGE_DELAY, 0) };
}

/// A subgraph: its name, optional URL and SDL.
#[napi(object)]
pub struct Service {
    pub name: String,
    pub url: Option<String>,
    pub sdl: String,
}

/// Upstream's `__internal` argument of `composeServices`.
#[napi(object)]
pub struct InternalOptions {
    pub disable_validation_rules: Option<Vec<String>>,
}

/// A composition error: the message and `extensions.code`.
#[napi(object)]
pub struct CompositionError {
    pub message: String,
    pub code: Option<String>,
}

/// `success` or `errors`. index.js turns it into upstream's shape: `{ supergraphSdl, publicSdl }`
/// or `{ errors }`.
// Only returned to JS, never received from it.
#[napi(object, object_from_js = false)]
pub struct CompositionResult {
    pub success: Option<CompositionSuccess>,
    pub errors: Option<Vec<CompositionError>>,
}

/// A composition's success: the crate's own `CompositionSuccess`, kept on the Rust side. Its SDLs
/// are read when JS asks for them (index.js reads each once), and the public schema is the crate's
/// own, descriptions included, not one rebuilt from the printed SDL.
///
/// V8 does not see the memory held here: without `dispose`, it is freed only when a GC collects
/// the JS object (and its finalizer runs on a later tick), which a small JS heap may not do for
/// many compositions.
#[napi]
pub struct CompositionSuccess {
    /// `None` once disposed.
    inner: Option<hive_federation_composition::CompositionSuccess>,
}

#[napi]
impl CompositionSuccess {
    fn inner(&self) -> napi::Result<&hive_federation_composition::CompositionSuccess> {
        self.inner
            .as_ref()
            .ok_or_else(|| napi::Error::from_reason("The composition result was disposed."))
    }

    /// The supergraph SDL's UTF-8 bytes: upstream's `supergraphSdl` getter, decoded by index.js.
    /// Throws once disposed.
    ///
    /// PERF: bytes, not a string. `napi_create_string_utf8` puts the string on V8's heap, where it
    /// counts against the heap limit; `TextDecoder` makes a string this large an external one, as
    /// the WebAssembly package's strings are. The bytes are a view of the SDL, not a copy, which
    /// would stay until a GC.
    #[napi(catch_unwind)]
    pub fn supergraph_sdl(&self, env: &Env) -> napi::Result<BufferSlice<'_>> {
        view(env, self.inner()?.supergraph_sdl())
    }

    /// The public schema SDL's UTF-8 bytes: upstream's `publicSdl` getter, decoded by index.js, as
    /// `supergraph_sdl`. Throws where upstream's `transformSupergraphToPublicSchema` throws, and
    /// once disposed.
    #[napi(catch_unwind)]
    pub fn public_sdl(&self, env: &Env) -> napi::Result<BufferSlice<'_>> {
        let sdl = self
            .inner()?
            .public_sdl()
            .map_err(|e| napi::Error::from_reason(e.message()))?;
        view(env, sdl)
    }

    /// The distinct `@tag(name:)` values of the supergraph, sorted: collected while composing,
    /// so the SDL needs no parsing for them. Throws once disposed.
    #[napi(catch_unwind)]
    pub fn tags(&self) -> napi::Result<Vec<String>> {
        Ok(self.inner()?.tags().to_vec())
    }

    /// Frees the composition now instead of when the JS object is collected. Idempotent.
    #[napi]
    pub fn dispose(&mut self) {
        self.inner = None;
    }
}

/// Parses each subgraph's SDL and composes them: upstream's `composeServices(services, __internal?)`.
///
/// Throws where upstream throws, and for SDL that does not parse.
#[napi(catch_unwind)]
pub fn compose_services(services: Vec<Service>, internal: Option<InternalOptions>) -> napi::Result<CompositionResult> {
    purge_freed_memory_at_once();
    let services = service_definitions(services);

    // Each subgraph's SDL is parsed when composition reads it and the document dropped right after;
    // a syntax error throws. The parser enforces the input limits (nesting depth). Only upstream's
    // test suite passes `__internal`.
    let internal = internal.map(|i| CoreInternalOptions {
        disable_validation_rules: i.disable_validation_rules,
    });
    // Each SDL is dropped once its subgraph's state is built.
    let result =
        hive_federation_composition::__internal::compose::compose_owned_services_sdl(services, internal.as_ref())
            .map_err(|e| napi::Error::from_reason(e.message()))?;

    Ok(composition_result(result))
}

/// The tag filter of a contract: upstream's `{ include: Set<string>, exclude: Set<string> }`, as
/// arrays.
#[napi(object)]
pub struct ContractFilter {
    pub include: Vec<String>,
    pub exclude: Vec<String>,
}

/// A schema contract: upstream's `{ filter, removeUnreachableTypes? }`.
#[napi(object)]
pub struct SchemaContract {
    pub filter: ContractFilter,
    /// Whether types the contract's public schema cannot reach become `@inaccessible`; `true`
    /// when omitted, as upstream.
    pub remove_unreachable_types: Option<bool>,
}

/// The supergraph's composition and each contract's, in the order of the contracts.
// Only returned to JS, never received from it.
#[napi(object, object_from_js = false)]
pub struct CompositionWithContractsResult {
    pub supergraph: CompositionResult,
    pub contracts: Vec<CompositionResult>,
}

/// Parses each subgraph's SDL and composes the supergraph and its schema contracts in one go:
/// upstream's `composeServicesWithContracts(services, contracts)`. The results are the same as
/// `composeServices` and then a `composeSchemaContract` per contract, but each contract is derived
/// from the composed supergraph instead of composing every subgraph again.
///
/// Throws where upstream throws, and for SDL that does not parse.
#[napi(catch_unwind)]
pub fn compose_services_with_contracts(
    services: Vec<Service>,
    contracts: Vec<SchemaContract>,
) -> napi::Result<CompositionWithContractsResult> {
    purge_freed_memory_at_once();
    let services = service_definitions(services);
    let contracts: Vec<CoreSchemaContract> = contracts
        .into_iter()
        .map(|c| CoreSchemaContract {
            filter: SchemaContractFilter::new(c.filter.include, c.filter.exclude),
            remove_unreachable_types: c.remove_unreachable_types,
        })
        .collect();
    let result = hive_federation_composition::compose_services_with_contracts(&services, &contracts)
        .map_err(|e| napi::Error::from_reason(e.message()))?;
    drop(services);
    Ok(CompositionWithContractsResult {
        supergraph: composition_result(result.supergraph),
        contracts: result.contracts.into_iter().map(composition_result).collect(),
    })
}

/// A `Buffer` over `sdl`'s bytes, for index.js to decode at once.
///
/// SAFETY of the view: index.js decodes it right away and keeps only the string, so nothing reads
/// it once `dispose` frees the SDL; JS never writes to it; and index.js reads each SDL once, so no
/// two live buffers share these bytes (which Node.js does not allow).
fn view<'a>(env: &Env, sdl: &'a str) -> napi::Result<BufferSlice<'a>> {
    if sdl.is_empty() {
        return BufferSlice::from_data(env, Vec::new());
    }
    // SAFETY: see above; the finalizer does nothing, as the result owns the bytes.
    unsafe { BufferSlice::from_external(env, sdl.as_ptr().cast_mut(), sdl.len(), (), |_, _| {}) }
}

fn service_definitions(services: Vec<Service>) -> Vec<ServiceDefinition> {
    services
        .into_iter()
        .map(|s| ServiceDefinition {
            name: s.name,
            url: s.url,
            sdl: s.sdl,
        })
        .collect()
}

fn composition_result(result: CoreResult) -> CompositionResult {
    match result {
        CoreResult::Success(success) => CompositionResult {
            success: Some(CompositionSuccess { inner: Some(success) }),
            errors: None,
        },
        CoreResult::Failure(failure) => CompositionResult {
            success: None,
            errors: Some(
                failure
                    .errors()
                    .iter()
                    .map(|e| CompositionError {
                        message: e.message.clone(),
                        code: e.code().map(str::to_string),
                    })
                    .collect(),
            ),
        },
    }
}
