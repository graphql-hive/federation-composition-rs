// The Node.js entry: loads the WebAssembly build (pkg/, built by `pnpm wasm:build`) with
// wasm-bindgen's nodejs glue, and wraps it in the API of @graphql-hive/federation-composition-napi
// (api.mjs). Browsers get browser.mjs instead (the "browser" condition of package.json "exports").
"use strict";

const { createApi, panicError } = require("./api.mjs");

const gluePath = (() => {
  try {
    return require.resolve("./pkg/hive_federation_composition_wasm.js");
  } catch {
    throw new Error(
      "@graphql-hive/federation-composition-wasm: pkg/ is missing; build the WebAssembly bindings with `pnpm wasm:build`",
    );
  }
})();

let instance;
/** The memory limit in bytes, applied to every instance; `undefined` for none. */
let memoryLimit;

/** The bindings; a fresh instance after a panic trapped the previous one. */
function bindings() {
  if (instance === undefined) {
    // The nodejs glue instantiates the module when it is evaluated. Unreference the trapped
    // instance's module first: the cache entry, and this module's `children`, which also holds
    // every module this one required. Otherwise its memory is never freed.
    const trapped = require.cache[gluePath];
    if (trapped !== undefined) {
      delete require.cache[gluePath];
      const index = module.children.indexOf(trapped);
      if (index !== -1) module.children.splice(index, 1);
    }
    instance = require(gluePath);
    instance.set_memory_limit(memoryLimit);
  }
  return instance;
}

/** Limits the WebAssembly memory to `bytes`, or removes the limit (`null`). */
function setMemoryLimit(bytes) {
  memoryLimit = bytes ?? undefined;
  bindings().set_memory_limit(memoryLimit);
}

/** The size of the WebAssembly memory in bytes: the most it held, as it never shrinks. */
function memoryUsage() {
  return bindings().memory_size_bytes();
}

/**
 * Calls the bindings. A panic traps the instance: its state (its stack pointer, anything
 * mid-update) cannot be trusted afterwards, so the panic is rethrown as an `Error` with the
 * panic's message and the next call loads a new instance. Results of earlier calls keep the
 * instance they came from.
 */
function call(fn) {
  const current = bindings();
  try {
    return fn(current);
  } catch (error) {
    if (!(error instanceof WebAssembly.RuntimeError)) throw error;
    instance = undefined;
    throw panicError(current, error);
  }
}

const { composeServices, composeServicesWithContracts } = createApi(call);

// Shorthand properties, so that Node.js detects the named exports for ES module imports.
module.exports = {
  composeServices,
  composeServicesWithContracts,
  setMemoryLimit,
  memoryUsage,
};
