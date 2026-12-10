---
default: patch
---

# Add a memory limit to `@graphql-hive/federation-composition-wasm`

`setMemoryLimit(bytes)` limits the WebAssembly memory of the instance, so a composition that needs too much memory fails on its own instead of growing the process until it runs out of memory. `setMemoryLimit(null)` removes the limit.

- A composition beyond the limit throws an `Error` with `code: "ERR_WASM_MEMORY_LIMIT"`.
- The failed allocation traps the instance, as a Rust panic does. In Node.js, the next call loads a fresh instance, which keeps the limit. In the browser, every call throws until the page is reloaded.
- Each worker thread loads its own instance, so its limit and its memory are separate from other threads'. A worker that exceeds its limit does not affect the others.
- Memory that was already grown is kept, as WebAssembly memory never shrinks.

`memoryUsage()` returns the size of the WebAssembly memory in bytes. As that memory never shrinks, it is the most the instance has used so far.
