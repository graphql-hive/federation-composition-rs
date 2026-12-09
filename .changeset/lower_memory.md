---
default: patch
---

# Lower peak memory of composition

Composing uses much less memory, most of all with `@graphql-hive/federation-composition-wasm`, and the output is unchanged. On a 745-subgraph schema, composing and reading `supergraphSdl` and `publicSdl` peaks at 303 MB on WebAssembly instead of 526 MB, and is faster too.

Reading `publicSdl` no longer holds the whole supergraph document in memory. Calling `dispose()` once the SDLs are read frees the rest at once.
