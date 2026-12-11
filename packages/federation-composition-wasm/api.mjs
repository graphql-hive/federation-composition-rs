// The API of @graphql-hive/federation-composition-napi on the WebAssembly bindings, shared by the
// Node.js entry (index.js) and the browser entry (browser.mjs), which differ only in how they load
// the module and recover from a panic. The conventions are described in
// crates/federation-composition-wasm/src/lib.rs.

const encoder = new TextEncoder();

/** JSON as UTF-8 bytes: passing a `Uint8Array` to Rust is a copy. */
function encodeJSON(value) {
  return encoder.encode(JSON.stringify(value));
}

/** The JSON of the services' names and URLs; their SDLs are passed apart (see `sdls`). */
function servicesJSON(services) {
  return encodeJSON(services.map(({ name, url }) => ({ name, url: url ?? null })));
}

/**
 * The services' SDLs. Each string is written straight into the WebAssembly memory: no JSON
 * string and no encoded copy of the (possibly large) schemas is made on the JS side.
 */
function sdls(services) {
  return services.map(({ sdl }) => sdl);
}

/**
 * Adds `dispose()`, and `[Symbol.dispose]` for `using` where the runtime has it. Non-enumerable,
 * so spreading or serializing a result is unchanged.
 */
function withDispose(target, dispose) {
  Object.defineProperty(target, "dispose", { value: dispose });
  if (typeof Symbol.dispose === "symbol") {
    Object.defineProperty(target, Symbol.dispose, { value: dispose });
  }
  return target;
}

/**
 * What a call that trapped throws: an `Error` with code `ERR_WASM_MEMORY_LIMIT` if an allocation
 * beyond the memory limit trapped the instance, else an `Error` with the message of the Rust panic
 * that trapped it (and `rustPanicLocation`), or the trap itself if no panic was recorded.
 */
export function panicError(bindings, trap) {
  let memoryLimitExceeded = false;
  try {
    memoryLimitExceeded = bindings.memory_limit_exceeded();
  } catch {}
  if (memoryLimitExceeded) {
    const error = new Error(
      `Composition exceeded the WebAssembly memory limit (memory size ${bindings.memory_size_bytes()} bytes)`,
      { cause: trap },
    );
    error.code = "ERR_WASM_MEMORY_LIMIT";
    return error;
  }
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
   * Upstream's shape of a result: `{ supergraphSdl, publicSdl }` or `{ errors }`, plus `tags`
   * for a supergraph (not for a contract, whose tag filter replaced every `@tag`). As upstream's
   * `CompositionSuccess`, each SDL (and `tags`) is read from Rust when first read here
   * (`publicSdl` is computed then, and can throw) and kept. `dispose()` frees the Rust side;
   * what was read before stays readable.
   */
  function toResult(composition, withTags) {
    const errors = call(() => composition.errors());
    if (errors !== undefined) {
      composition.free();
      return withDispose({ errors: JSON.parse(errors) }, () => {});
    }
    let disposed = false;
    /** Reads from Rust, which throws once disposed. */
    const read = (fn) => {
      if (disposed) throw new Error("The composition result was disposed.");
      return call(fn);
    };
    let supergraphSdl;
    let publicSdl;
    let tags;
    const result = {
      get supergraphSdl() {
        if (supergraphSdl == null)
          supergraphSdl = read(() => composition.supergraph_sdl());
        return supergraphSdl;
      },
      get publicSdl() {
        if (publicSdl == null)
          publicSdl = read(() => composition.public_sdl());
        return publicSdl;
      },
    };
    if (withTags) {
      Object.defineProperty(result, "tags", {
        enumerable: true,
        get() {
          if (tags == null) tags = read(() => composition.tags());
          return tags;
        },
      });
    }
    return withDispose(result, () => {
      if (disposed) return;
      disposed = true;
      try {
        composition.free();
      } catch (error) {
        // The instance that made the composition trapped since: its memory is lost anyway.
        if (!(error instanceof WebAssembly.RuntimeError)) throw error;
      }
    });
  }

  function composeServices(services, internal) {
    const internalJSON = internal == null ? undefined : encodeJSON(internal);
    return toResult(
      call((wasm) =>
        wasm.compose_services(servicesJSON(services), sdls(services), internalJSON),
      ),
      true,
    );
  }

  function composeServicesWithContracts(services, contracts) {
    const [supergraph, ...results] = call((wasm) =>
      wasm.compose_services_with_contracts(
        servicesJSON(services),
        sdls(services),
        encodeJSON(contracts),
      ),
    );
    const result = {
      supergraph: toResult(supergraph, true),
      contracts: results.map((contract) => toResult(contract, false)),
    };
    return withDispose(result, () => {
      result.supergraph.dispose();
      for (const contract of result.contracts) contract.dispose();
    });
  }

  return { composeServices, composeServicesWithContracts };
}
