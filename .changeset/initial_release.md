---
default: patch
---

# Initial release

First release of the Rust port of [`@theguild/federation-composition`](https://github.com/graphql-hive/federation-composition), matching upstream v0.28.0: it composes Apollo Federation v1 and v2 subgraphs into the same supergraph SDL, byte for byte, and reports the same errors (message, `extensions.code` and order) as the TypeScript library.

Published packages:

- `hive-federation-composition` (crates.io): the composition library.
- `@graphql-hive/federation-composition` (npm): the composition API for Node.js, backed by the Node-API addon where available and WebAssembly elsewhere.
- `@graphql-hive/federation-composition-napi` (npm): the Node-API addon, with prebuilt binaries for `linux-x64-gnu`, `linux-arm64-gnu` and `darwin-arm64`.
- `@graphql-hive/federation-composition-wasm` (npm): the WebAssembly build.
