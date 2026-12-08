---
default: patch
---

# Add `dispose()` to Node-API composition results

Results of `composeServices` and `composeServicesWithContracts` from `@graphql-hive/federation-composition-napi` now have `dispose()` and `[Symbol.dispose]`, so they can be declared with `using`. Before, a result's native memory was freed only when a GC collected the result. V8 does not count native memory when it schedules a GC, so many compositions on a small JS heap could build up native memory.

- `dispose()` frees the composition right away and can be called more than once.
- After `dispose()`, an SDL that was already read can still be read. Reading one that was not read yet throws.
- On a failure, `dispose()` does nothing.
- On `composeServicesWithContracts`, `dispose()` disposes the supergraph's result and every contract's.

Both methods are non-enumerable, so spreading or serializing a result gives the same output as before.
