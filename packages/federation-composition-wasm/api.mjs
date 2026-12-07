// The API of @graphql-hive/federation-composition-napi on the WebAssembly bindings, shared by the
// Node.js entry (index.js) and the browser entry (browser.mjs), which differ only in how they load
// the module and recover from a panic. The conventions are described in
// crates/federation-composition-wasm/src/lib.rs.

const encoder = new TextEncoder();

/** JSON as UTF-8 bytes: passing a `Uint8Array` to Rust is a copy. */
function encodeJSON(value) {
  return encoder.encode(JSON.stringify(value));
}

/** The JSON of services, with only the fields Rust reads. */
function servicesJSON(services) {
  return encodeJSON(
    services.map(({ name, url, sdl }) => ({ name, url: url ?? null, sdl })),
  );
}

/**
 * What a call that trapped throws: an `Error` with the message of the Rust panic that trapped
 * the instance (and `rustPanicLocation`), or the trap itself if no panic was recorded.
 */
export function panicError(bindings, trap) {
  let panic;
  try {
    panic = bindings.take_panic_message();
  } catch {}
  if (panic === undefined) return trap;
  const { message, location } = JSON.parse(panic);
  const error = new Error(message, { cause: trap });
  error.rustPanicLocation = location;
  return error;
}

/**
 * `composeServices` and `composeServicesWithContracts` on the bindings that `call(fn)` passes to
 * `fn`. `call` handles a trap (a Rust panic) of the instance.
 */
export function createApi(call) {
  /**
   * Upstream's shape of a result: `{ supergraphSdl, publicSdl }` or `{ errors }`. As upstream's
   * `CompositionSuccess`, each SDL is read from Rust when first read here (`publicSdl` is
   * computed then, and can throw) and kept.
   */
  function toResult(composition) {
    const errors = call(() => composition.errors());
    if (errors !== undefined) {
      composition.free();
      return { errors: JSON.parse(errors) };
    }
    let supergraphSdl;
    let publicSdl;
    return {
      get supergraphSdl() {
        if (supergraphSdl == null)
          supergraphSdl = call(() => composition.supergraph_sdl());
        return supergraphSdl;
      },
      get publicSdl() {
        if (publicSdl == null) publicSdl = call(() => composition.public_sdl());
        return publicSdl;
      },
    };
  }

  function composeServices(services, internal) {
    const internalJSON = internal == null ? undefined : encodeJSON(internal);
    return toResult(
      call((wasm) =>
        wasm.compose_services(servicesJSON(services), internalJSON),
      ),
    );
  }

  function composeServicesWithContracts(services, contracts) {
    const [supergraph, ...results] = call((wasm) =>
      wasm.compose_services_with_contracts(
        servicesJSON(services),
        encodeJSON(contracts),
      ),
    );
    return {
      supergraph: toResult(supergraph),
      contracts: results.map(toResult),
    };
  }

  return { composeServices, composeServicesWithContracts };
}
