# @graphql-hive/federation-composition-wasm

Apollo Federation composition compiled to WebAssembly from
[federation-composition](../../crates/federation-composition), the Rust port of
[`@theguild/federation-composition`](https://github.com/graphql-hive/federation-composition) by
[The Guild](https://the-guild.dev). It composes the same supergraph SDL, byte for byte, with the
same errors.

It has the API of
[`@graphql-hive/federation-composition-napi`](../federation-composition-napi), the native addon, and runs wherever
WebAssembly does: use it on platforms the addon has no binary for (musl, Windows, macOS x64...).

```sh
npm install @graphql-hive/federation-composition-wasm
```

To run the native addon where it has a binary and this package elsewhere, install
`@graphql-hive/federation-composition` instead: it has the same API.

```js
import { composeServices } from "@graphql-hive/federation-composition-wasm";

const { supergraphSdl, publicSdl, errors } = composeServices([
  { name: "users", url: "http://users", sdl: usersSdl },
  { name: "reviews", url: "http://reviews", sdl: reviewsSdl },
]);
```

To compose the supergraph and its schema contracts in one go, as upstream's
`composeServicesWithContracts` does:

```js
import { composeServicesWithContracts } from "@graphql-hive/federation-composition-wasm";

const { supergraph, contracts } = composeServicesWithContracts(services, [
  { filter: { include: ["public"], exclude: [] } },
  {
    filter: { include: [], exclude: ["internal"] },
    removeUnreachableTypes: false,
  },
]);
// supergraph and contracts[i]: { supergraphSdl, publicSdl } or { errors }, as composeServices returns.
```

The results are the same as `composeServices` and then a `composeSchemaContract` per contract,
but each contract is derived from the composed supergraph instead of composing every subgraph
again.

Unlike `@theguild/federation-composition`, it only exports these two functions, and they take each
subgraph's SDL as a string, not a `DocumentNode`: nothing but strings crosses into WebAssembly. A
contract's `filter` has arrays where upstream has `Set`s. Errors are `{ message, code }` objects,
`code` being upstream's `extensions.code`. SDL that does not parse throws.

A success has `supergraphSdl` and `publicSdl`, the public schema (the supergraph without the
federation machinery and the `@inaccessible` elements). As in upstream, both are getters: each is
read from WebAssembly (the public schema computed) when first read, and kept.

A Rust panic is thrown as an `Error` with the panic's message (and `rustPanicLocation`); the next
call runs on a fresh WebAssembly instance.

It needs Node.js 26 or later. ES modules can `import` it, CommonJS code can `require()` it.

## Browsers

Bundlers (Vite, webpack, esbuild, Rollup...) pick the browser entry through the `"browser"`
export condition. It is an ES module that fetches the `.wasm` file relative to
itself (`new URL(..., import.meta.url)`, which bundlers copy as an asset) and instantiates it
with a top-level `await`: once the import resolves, `composeServices` is synchronous, as in
Node.js. The bundle target must support top-level `await` (ES2022). Without a bundler, an import
map pointing the package name at `browser.mjs` works too.

In a browser, a Rust panic is thrown the same way, but the page keeps a single WebAssembly
instance: after a panic every call throws until the page is reloaded.

## Building

From the repository root:

```sh
pnpm install
pnpm wasm:build     # cargo (wasm32) + wasm-bindgen into pkg/
pnpm test:npm       # a smoke test of the package
```

Building needs the Rust toolchain with the `wasm32-unknown-unknown` target and the wasm-bindgen CLI
at the version in `Cargo.lock` (`cargo install wasm-bindgen-cli --version '=0.2.129' --locked`);
`wasm-opt` (binaryen) is used when installed. See [crates/PORTING.md](../../crates/PORTING.md).

## Credits

This package is built from a port of `@theguild/federation-composition`, created and maintained by
The Guild, and of graphql-js by the GraphQL Contributors. It keeps their MIT license. See
[LICENSE](LICENSE).
