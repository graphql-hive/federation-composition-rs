# Changelog

The changes of every crate and npm package of federation-composition-rs, which share one version
(knope.toml).

## 0.1.4 (2026-12-09)

### Fixes

#### Lower peak memory of composition

Composing uses much less memory, most of all with `@graphql-hive/federation-composition-wasm`, and the output is unchanged. On a 745-subgraph schema, composing and reading `supergraphSdl` and `publicSdl` peaks at 303 MB on WebAssembly instead of 526 MB, and is faster too.

Reading `publicSdl` no longer holds the whole supergraph document in memory. Calling `dispose()` once the SDLs are read frees the rest at once.

## 0.1.3 (2026-12-08)

### Fixes

#### Add `dispose()` to composition results

Results of `composeServices` and `composeServicesWithContracts` now have `dispose()` and `[Symbol.dispose]`, so they can be declared with `using`. This applies to `@graphql-hive/federation-composition` on both backends, `@graphql-hive/federation-composition-napi` and `@graphql-hive/federation-composition-wasm`.

Before, a result's native or WebAssembly memory was freed only when a GC collected the result. V8 does not count that memory when it schedules a GC, so a process composing many times could build up memory. With WebAssembly it is worse: its memory never shrinks, so that build-up stays for as long as the process runs.

- `dispose()` frees the composition right away and can be called more than once.
- After `dispose()`, an SDL that was already read can still be read. Reading one that was not read yet throws.
- On a failure, `dispose()` does nothing.
- On `composeServicesWithContracts`, `dispose()` disposes the supergraph's result and every contract's.

Both methods are non-enumerable, so spreading or serializing a result gives the same output as before.

## 0.1.2 (2026-12-08)

### Fixes

#### Initial release

First release of the Rust port of [`@theguild/federation-composition`](https://github.com/graphql-hive/federation-composition), matching upstream v0.28.0: it composes Apollo Federation v1 and v2 subgraphs into the same supergraph SDL, byte for byte, and reports the same errors (message, `extensions.code` and order) as the TypeScript library.

Published packages:

- `hive-federation-composition` (crates.io): the composition library.
- `@graphql-hive/federation-composition` (npm): the composition API for Node.js, backed by the Node-API addon where available and WebAssembly elsewhere.
- `@graphql-hive/federation-composition-napi` (npm): the Node-API addon, with prebuilt binaries for `linux-x64-gnu`, `linux-arm64-gnu` and `darwin-arm64`.
- `@graphql-hive/federation-composition-wasm` (npm): the WebAssembly build.

## 0.1.1 (2026-10-20)

- Rename the crates to graphql-core and federation-composition
