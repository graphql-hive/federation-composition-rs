# @graphql-hive/federation-composition-napi

Apollo Federation composition as a native [Node-API](https://nodejs.org/api/n-api.html) addon,
built from [federation-composition](https://github.com/graphql-hive/federation-composition-rs), the
Rust port of [`@theguild/federation-composition`](https://github.com/graphql-hive/federation-composition).
Apart from [Apollo Connectors](https://github.com/graphql-hive/federation-composition-rs#apollo-connectors),
which upstream rejects, it composes the same supergraph SDL, byte for byte, with the same errors.

```sh
npm install @graphql-hive/federation-composition-napi
```

To run this addon where it has a binary and WebAssembly elsewhere, install
`@graphql-hive/federation-composition` instead: it has the same API.

```js
import { composeServices } from "@graphql-hive/federation-composition-napi";

using result = composeServices([
  { name: "users", url: "http://users", sdl: usersSdl },
  { name: "reviews", url: "http://reviews", sdl: reviewsSdl },
]);
const { supergraphSdl, publicSdl, errors } = result;
```

To compose the supergraph and its schema contracts in one go, as upstream's
`composeServicesWithContracts` does:

```js
import { composeServicesWithContracts } from "@graphql-hive/federation-composition-napi";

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

The results are the same as `composeServices` and then a `composeSchemaContract` per contract,
but each contract is derived from the composed supergraph instead of composing every subgraph
again.

Unlike `@theguild/federation-composition`, it only
exports these two functions, and they take each subgraph's SDL as a string, not a `DocumentNode`:
nothing but strings crosses into Rust. A contract's `filter` has arrays where upstream has `Set`s.
Errors are `{ message, code }` objects, `code` being upstream's `extensions.code`.

A success has `supergraphSdl` and `publicSdl`, the public schema (the supergraph without the
federation machinery and the `@inaccessible` elements). As in upstream, both are getters: each is
read from Rust (the public schema computed) when first read, and kept.

## Freeing results

A result holds the composition in native memory, which V8 does not see: without `dispose()`, it is
freed only when a GC collects the result, and V8 does not count that memory when it schedules a GC,
so a process that composes many times can build up memory. Declare the result with `using` (as in
the examples above), or call `dispose()` once done with it:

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

## Platforms

The binary comes in a platform package, installed as an optional dependency on its platform only:

| Platform                          | Package                                                     |
| --------------------------------- | ----------------------------------------------------------- |
| Linux x64, glibc (Debian, Ubuntu) | `@graphql-hive/federation-composition-napi-linux-x64-gnu`   |
| Linux arm64, glibc                | `@graphql-hive/federation-composition-napi-linux-arm64-gnu` |
| macOS arm64                       | `@graphql-hive/federation-composition-napi-darwin-arm64`    |

The Linux binaries need glibc 2.39 or later (they are built on Ubuntu 24.04); there is no musl
(Alpine) build. Elsewhere, use `@graphql-hive/federation-composition-wasm`: the same API, in WebAssembly.

It needs Node.js 26 or later. The addon uses Node-API version 4, so one binary keeps loading in
later Node.js versions.
