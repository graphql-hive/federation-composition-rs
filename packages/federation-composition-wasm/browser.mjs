// The browser entry (the "browser" condition of package.json "exports"): loads the WebAssembly
// build with wasm-bindgen's web glue (pkg/hive_federation_composition_wasm.web.js, which fetches
// pkg/hive_federation_composition_wasm_bg.wasm relative to itself, a `new URL(..., import.meta.url)`
// that bundlers follow), and wraps it in the API of @graphql-hive/federation-composition-napi
// (api.mjs).
//
// Browsers compile a module this size only asynchronously, so the module is instantiated with a
// top-level await: once the import resolves, composeServices is synchronous, as in Node.js.
import init, * as bindings from "./pkg/hive_federation_composition_wasm.web.js";
import { createApi, panicError } from "./api.mjs";

await init();

let panicked;

/**
 * Calls the bindings. A panic traps the instance and its state cannot be trusted afterwards.
 * Unlike in Node.js, the web glue holds one instance per page and cannot load another, so after
 * a panic every call throws until the page is reloaded.
 */
function call(fn) {
  if (panicked !== undefined) {
    throw new Error(
      "@graphql-hive/federation-composition-wasm: an earlier Rust panic stopped the WebAssembly instance; reload the page to compose again",
      { cause: panicked },
    );
  }
  try {
    return fn(bindings);
  } catch (error) {
    if (!(error instanceof WebAssembly.RuntimeError)) throw error;
    panicked = panicError(bindings, error);
    throw panicked;
  }
}

export const { composeServices, composeServicesWithContracts } =
  createApi(call);

/** Limits the WebAssembly memory to `bytes`, or removes the limit (`null`). */
export function setMemoryLimit(bytes) {
  bindings.set_memory_limit(bytes ?? undefined);
}

/** The size of the WebAssembly memory in bytes: the most it held, as it never shrinks. */
export function memoryUsage() {
  return bindings.memory_size_bytes();
}
