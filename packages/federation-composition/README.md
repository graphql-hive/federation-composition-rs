# @graphql-hive/federation-composition

Apollo Federation composition from
[federation-composition](https://github.com/graphql-hive/federation-composition-rs), the Rust port
of [`@theguild/federation-composition`](https://github.com/graphql-hive/federation-composition).
Apart from [Apollo Connectors](https://github.com/graphql-hive/federation-composition-rs#apollo-connectors),
which upstream rejects, it composes the same supergraph SDL, byte for byte, with the same errors.

```sh
npm install @graphql-hive/federation-composition
```

It runs the native Node-API addon, [`@graphql-hive/federation-composition-napi`][napi], where
the addon has a binary (Linux x64 and arm64 with glibc, macOS arm64), and the WebAssembly build,
[`@graphql-hive/federation-composition-wasm`][wasm], everywhere else (musl, Windows, macOS
x64...). Both have the same API, so the choice changes nothing but speed.

```js
import { composeServices } from "@graphql-hive/federation-composition";

using result = composeServices([
  { name: "users", url: "http://users", sdl: usersSdl },
  { name: "reviews", url: "http://reviews", sdl: reviewsSdl },
]);
const { supergraphSdl, publicSdl, errors } = result;
```

To compose the supergraph and its schema contracts in one go, as upstream's
`composeServicesWithContracts` does:

```js
import { composeServicesWithContracts } from "@graphql-hive/federation-composition";

using result = composeServicesWithContracts(services, [
  { filter: { include: ["public"], exclude: [] } },
  {
    filter: { include: [], exclude: ["internal"] },
    removeUnreachableTypes: false,
  },
]);
const { supergraph, contracts } = result;
// supergraph and contracts[i]: { supergraphSdl, publicSdl } or { errors }, as composeServices returns.
```

Unlike `@theguild/federation-composition`, it only exports these two functions, and they take each
subgraph's SDL as a string, not a `DocumentNode`. A contract's `filter` has arrays where upstream
has `Set`s. Errors are `{ message, code }` objects, `code` being upstream's `extensions.code`. SDL
that does not parse throws. A success has `supergraphSdl` and `publicSdl` (the public schema), both
getters read when first read, as in upstream.

## Freeing results

A result holds the composition in native or WebAssembly memory, which V8 does not see: without
`dispose()`, it is freed only when a GC collects the result, and V8 does not count that memory when
it schedules a GC, so a process that composes many times can build up memory. WebAssembly memory
never shrinks, so on that backend what builds up stays for as long as the process runs. Declare the
result with `using` (as in the examples above), or call `dispose()` once done with it:

```js
const result = composeServices(services);
try {
  publish(result.supergraphSdl);
} finally {
  result.dispose();
}
```

After `dispose()`, an SDL read before stays readable; reading one not read before throws.
`dispose()` can be called more than once, does nothing on a failure, and on the result of
`composeServicesWithContracts` disposes the supergraph's result and every contract's. Destructure
the result only after `using` (or keep it to dispose it): destructuring alone leaves nothing to
dispose.

## Choosing the implementation

`backend` says which one runs: `"napi"` or `"wasm"`. The environment variable
`FEDERATION_COMPOSITION_BACKEND=napi|wasm` forces one; forcing `napi` where the addon does not
load throws.

```js
import { backend } from "@graphql-hive/federation-composition";
```

The addon's binary is an optional dependency installed on its platform only. Installing with
`--no-optional`, or from a lockfile made on another platform, leaves it out, and the package then
runs WebAssembly.

It needs Node.js 26 or later. ES modules can `import` it, CommonJS code can `require()` it.

## Browsers

Bundlers (Vite, webpack, esbuild, Rollup...) pick the browser entry through the `"browser"`
export condition (always WebAssembly there, so `backend` is `"wasm"`). It is an ES module that fetches the `.wasm` file relative to
itself (`new URL(..., import.meta.url)`, which bundlers copy as an asset) and instantiates it
with a top-level `await`: once the import resolves, `composeServices` is synchronous, as in
Node.js. The bundle target must support top-level `await` (ES2022). Without a bundler, an import
map pointing the package name at `browser.mjs` works too.

In a browser, a Rust panic is thrown the same way, but the page keeps a single WebAssembly
instance: after a panic every call throws until the page is reloaded.

[napi]: https://www.npmjs.com/package/@graphql-hive/federation-composition-napi
[wasm]: https://www.npmjs.com/package/@graphql-hive/federation-composition-wasm
