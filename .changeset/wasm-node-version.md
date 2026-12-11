---
default: patch
---

# Support Node.js 22.12.0 and later in `@graphql-hive/federation-composition-wasm`

`@graphql-hive/federation-composition-wasm` required Node.js 26 or later in its `engines` field. It now requires Node.js 22.12.0 or later, so it installs without an engine warning, or an error with `engine-strict`, on Node.js 22 and 24.
