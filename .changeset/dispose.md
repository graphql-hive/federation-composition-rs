---
default: patch
---

# Add `dispose()` to composition results

Results of `composeServices` and `composeServicesWithContracts` now have `dispose()` and `[Symbol.dispose]`, so they can be declared with `using`. This applies to `@graphql-hive/federation-composition` on both backends, `@graphql-hive/federation-composition-napi` and `@graphql-hive/federation-composition-wasm`.

Before, a result's native or WebAssembly memory was freed only when a GC collected the result. V8 does not count that memory when it schedules a GC, so a process composing many times could build up memory. With WebAssembly it is worse: its memory never shrinks, so that build-up stays for as long as the process runs. In a test that composed 2000 times and kept only the supergraph SDL, WebAssembly memory grew from 3 MB to 283 MB without `dispose()` and stayed at 3 MB with it.

- `dispose()` frees the composition right away and can be called more than once.
- After `dispose()`, an SDL that was already read can still be read. Reading one that was not read yet throws.
- On a failure, `dispose()` does nothing.
- On `composeServicesWithContracts`, `dispose()` disposes the supergraph's result and every contract's.

Both methods are non-enumerable, so spreading or serializing a result gives the same output as before.
