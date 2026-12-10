---
default: patch
---

# Free the memory of a trapped WebAssembly instance in Node.js

After a Rust panic, or an allocation beyond the memory limit, trapped the instance, `@graphql-hive/federation-composition-wasm` loaded a fresh one, but Node.js kept the trapped one, with all of its memory, reachable through the module's `children`. Every trap grew the process by the memory of the trapped instance. The trapped instance is now unreferenced, so its memory is freed.
