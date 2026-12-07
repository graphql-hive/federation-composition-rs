// Picks the implementation: the Node-API addon (@graphql-hive/federation-composition-napi) where
// it has a binary for this platform, else the WebAssembly build
// (@graphql-hive/federation-composition-wasm), which runs everywhere. Both have the same API.
// FEDERATION_COMPOSITION_BACKEND=napi|wasm forces one.
"use strict";

const PACKAGES = {
  napi: "@graphql-hive/federation-composition-napi",
  wasm: "@graphql-hive/federation-composition-wasm",
};

function load() {
  const forced = process.env.FEDERATION_COMPOSITION_BACKEND;
  if (forced) {
    if (!Object.hasOwn(PACKAGES, forced)) {
      throw new Error(
        `@graphql-hive/federation-composition: FEDERATION_COMPOSITION_BACKEND is "${forced}"; ` +
          'it must be "napi" or "wasm"',
      );
    }
    return { backend: forced, binding: require(PACKAGES[forced]) };
  }
  try {
    // Throws where there is no binary: an unsupported platform or libc, or the platform package
    // not installed (--no-optional, a lockfile made on another platform).
    return { backend: "napi", binding: require(PACKAGES.napi) };
  } catch {
    return { backend: "wasm", binding: require(PACKAGES.wasm) };
  }
}

const { backend, binding } = load();
const { composeServices, composeServicesWithContracts } = binding;

// Shorthand properties, so that Node.js detects the named exports for ES module imports.
module.exports = { composeServices, composeServicesWithContracts, backend };
