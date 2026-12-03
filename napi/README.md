# @graphql-hive/federation-composition-napi

Apollo Federation composition as a native [Node-API](https://nodejs.org/api/n-api.html) addon,
built from [federation-composition](https://github.com/graphql-hive/federation-composition-rs), the
Rust port of [`@theguild/federation-composition`](https://github.com/graphql-hive/federation-composition).
It composes the same supergraph SDL, byte for byte, with the same errors.

```sh
npm install @graphql-hive/federation-composition-napi
```

```js
import { composeServices } from "@graphql-hive/federation-composition-napi";

const { supergraphSdl, errors } = composeServices([
  { name: "users", url: "http://users", sdl: usersSdl },
  { name: "reviews", url: "http://reviews", sdl: reviewsSdl },
]);
```

Unlike `@theguild/federation-composition` (and `@graphql-hive/federation-composition-wasm`), it only
exports `composeServices`, and that takes each subgraph's SDL as a string, not a `DocumentNode`:
nothing but strings crosses into Rust. Errors are `{ message, code }` objects, `code` being
upstream's `extensions.code`.

## Platforms

The binary comes in a platform package, installed as an optional dependency on its platform only:

| Platform                          | Package                                                     |
| --------------------------------- | ----------------------------------------------------------- |
| Linux x64, glibc (Debian, Ubuntu) | `@graphql-hive/federation-composition-napi-linux-x64-gnu`   |
| Linux arm64, glibc                | `@graphql-hive/federation-composition-napi-linux-arm64-gnu` |
| macOS arm64                       | `@graphql-hive/federation-composition-napi-darwin-arm64`    |

The Linux binaries need glibc 2.39 or later (they are built on Ubuntu 24.04); there is no musl
(Alpine) build. Elsewhere, use `@graphql-hive/federation-composition-wasm`.

It needs Node.js 26 or later. The addon uses Node-API version 4, so one binary keeps loading in
later Node.js versions.
