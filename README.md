![Hive Platform](https://the-guild.dev/graphql/hive/github-org-image.png)

# Federation Composition in Rust

Apollo Federation v1 and v2 subgraph composition in Rust. Given a set of subgraph schemas, it
validates them and composes the supergraph schema.

This library is part of the [Hive Platform](https://the-guild.dev/graphql/hive) and is maintained
by [The Guild](https://the-guild.dev). [Hive Console](https://github.com/graphql-hive/console), a
schema registry, supergraph distribution platform and analytics tool for GraphQL, uses it to
compose federated supergraphs, which [Hive Router](https://github.com/graphql-hive/router), a
high-performance federation gateway written in Rust, can then serve. You can also use it as a
standalone library.

- [Hive Console website](https://the-guild.dev/graphql/hive)
- [Hive documentation](https://the-guild.dev/graphql/hive/docs)
- [Hive Router documentation](https://the-guild.dev/graphql/hive/docs/router)

It is a port of [`@theguild/federation-composition`](https://github.com/graphql-hive/federation-composition),
the open source composition library by [The Guild](https://the-guild.dev) ("upstream"). Apart from
[Apollo Connectors](#apollo-connectors), which upstream rejects, the port produces the same
supergraph SDL byte for byte and the same errors (message, `extensions.code` and
order) as the TypeScript library at the upstream release recorded in [`UPSTREAM`](UPSTREAM)
(v0.28.0). This is checked on every pull request and every week against every composition upstream's
own test suite performs (see [Correctness](#correctness) and [Staying in sync with upstream](#staying-in-sync-with-upstream)).

## Federation support

Subgraphs can link `https://specs.apollo.dev/federation/v2.0` to `v2.14`, or use no `@link` at all
(Federation v1). A feature that is not supported fails the composition with an
`UNSUPPORTED_FEATURE` error, instead of being left out of the supergraph. Versions above v2.14 are
currently rejected with `UNKNOWN_FEDERATION_LINK_VERSION`.

| Version | Feature                                                                                         | Supported |
| ------- | ----------------------------------------------------------------------------------------------- | :-------: |
| v1      | `@key`, `@requires`, `@provides`, `@external`, `@extends`, `@override`, `@tag`, `@inaccessible` |    ✅     |
| v2.0    | `@link`, `@shareable`                                                                           |    ✅     |
| v2.1    | `@composeDirective`                                                                             |    ✅     |
| v2.3    | `@interfaceObject`, `@key` on interfaces                                                        |    ✅     |
| v2.5    | `@authenticated`, `@requiresScopes`                                                             |    ✅     |
| v2.6    | `@policy`                                                                                       |    ✅     |
| v2.7    | Progressive `@override` (`label`)                                                               |    ✅     |
| v2.8    | `@context`, `@fromContext`                                                                      |    ✅     |
| v2.9    | `@cost`, `@listSize`                                                                            |    ✅     |
| v2.10   | [Apollo Connectors](#apollo-connectors) (`@connect`, `@source`)                                 |    ✅     |
| v2.11   | No new federation directives                                                                    |    ✅     |
| v2.12   | `@cacheTag`                                                                                     |    ✅     |
| v2.13   | No new federation directives                                                                    |    ✅     |
| v2.14   | No new federation directives                                                                    |    ✅     |
| v2.15+  | Not accepted                                                                                    |    ❌     |

The supergraph links join v0.3 up to v2.6, v0.4 for v2.7 and v0.5 from v2.8.

### Apollo Connectors

Subgraphs that link `https://specs.apollo.dev/connect/v0.1` to `v0.4` compose by default.
Each subgraph must also link at least the federation version below:

| Connect spec       | v0.1  | v0.2  | v0.3  | v0.4  |
| ------------------ | ----- | ----- | ----- | ----- |
| Minimum federation | v2.10 | v2.11 | v2.12 | v2.13 |

Rover silently upgrades a lower federation version. This library reports
`INVALID_LINK_DIRECTIVE_USAGE` if the federation link is missing or below the minimum.
Other connect versions fail with `UNSUPPORTED_FEATURE`. A connector subgraph can override a
field of a regular subgraph. Overriding a field of a connector subgraph fails with
`OVERRIDE_ON_CONNECTOR`.

Use the exact connect spec URL, without a query (`?query`) or fragment (`#fragment`). Import
`@connect` and `@source` at most once each, even when using aliases. Rover can accept these URL
suffixes and repeated imports, but Hive Router cannot load them. Composition reports
`INVALID_LINK_IDENTIFIER` for the URL and `INVALID_LINK_DIRECTIVE_USAGE` for duplicate imports.

Aliases must not collide with other imports or with federation directives used during expansion.
For example, aliasing `@connect` to `@key` fails with `INVALID_LINK_DIRECTIVE_USAGE` even if
`@key` is not explicitly imported. Rover can report an internal error during expansion instead.
For aliases that conflict with built-in directives such as `@skip`, Hive reports one
`DIRECTIVE_DEFINITION_INVALID` error rather than a separate error for each incompatible argument
and location.

If you supply `@connect(id:)`, use a valid GraphQL name. An explicit `id: null` fails with
`INVALID_CONNECTOR_ID_NAME` rather than Rover's `INTERNAL_ERROR`. Omit `id` if you don't need it.

The supergraph uses Apollo's connector encoding. The SDL is semantically equivalent to Rover
2.14.1's, not byte-identical. The public schema contains no connector metadata. Validation uses
Apollo's error codes (`GRAPHQL_ERROR` for Rover's `GRAPH_QL_ERROR`), with Hive's own messages
and no warnings or hints.

Composition also rejects declarations that [Hive Router](https://the-guild.dev/graphql/hive/docs/router)
cannot load or execute, even when Rover accepts them:

- Source `baseURL` values and requests without a source must resolve to absolute HTTP or HTTPS
  URLs. A request with a source must use a relative URL. Use `/users:batch` rather than
  `users:batch`, which starts with a URL scheme. Paths cannot contain `.` or `..` segments,
  including percent-encoded ones.
- Every named source must exist, even on a connector that makes no HTTP request.
- Expressions cannot use unknown variables, even in calls such as `$bogus->toString`.
- `batch.maxSize` must be positive. Connectors cannot set transport headers such as
  `proxy-connection` or `accept-encoding`. Literal text in a header value must be visible ASCII,
  spaces or tabs after template parsing. For example, `Orléans` fails with `INVALID_HEADER`.
- A mapping for an interface or union must specify a literal `__typename` in each alternative
  that selects fields declared only on concrete members. Without it, a mapping can select only
  fields of the interface itself, or no fields for a union.
- Mappings can be nested at most 64 levels deep. Each step of a path counts as a level, so a path
  such as `$.a.b.c` can have at most 64 steps. Shape analysis also has a budget of 10,000 steps
  per mapping, including intermediate results and copies made when combining spreads. If a
  selection exceeds the budget, composition reports `INVALID_SELECTION`.

The router checks dynamic origins again after substituting configuration and environment values.
Satisfiability follows what the router can plan. These cases can fail with `SATISFIABILITY_ERROR`
even when Rover accepts them:

- Expansion produces more than 65,536 subgraphs, counting one per connector plus the regular
  subgraphs.
- A connector supplies a field on the way to an entity, but the router cannot fetch it again
  to satisfy `@requires` (see the [inventory fixture](crates/federation-composition/tests/fixtures/connectors/inventory)).
- A query needs a root connector to resolve an entity by key, but all its keys have
  `resolvable: false`. Apollo's v0.4 expansion treats those keys as resolvable.
- A nested selection supplies a field on one path but not another, for example
  `early { id color } late { id }` when the query asks for `late { color }`.

## Packages

| Package                                                                             | Language   | What it is                                                                                                                                                                                                                                                             |
| ----------------------------------------------------------------------------------- | ---------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| [`hive-federation-composition`](crates/federation-composition)                      | Rust       | The composition library: a module-for-module port of upstream's `src/`, and in its `graphql_core` module the part of [graphql-js](https://github.com/graphql/graphql-js) 17.0.2 it needs: AST, lexer, parser, printer, visitor, and `buildSchema`/`assertValidSchema`. |
| [`@graphql-hive/federation-composition`](packages/federation-composition)           | JavaScript | The one to install from JavaScript: the Node-API addon where it has a binary, WebAssembly everywhere else. Same API as the two below.                                                                                                                                  |
| [`@graphql-hive/federation-composition-wasm`](packages/federation-composition-wasm) | JavaScript | The library compiled to WebAssembly, with the API of the Node-API addon: `composeServices` on SDL strings, on any platform. Enforceable memory limits (`setMemoryLimit`).                                                                                              |
| [`@graphql-hive/federation-composition-napi`](packages/federation-composition-napi) | JavaScript | The library as a native Node-API addon (Linux x64/arm64 with glibc, macOS arm64): `composeServices` on SDL strings.                                                                                                                                                    |

### hive-federation-composition

```toml
[dependencies]
hive-federation-composition = "0.1"
```

The subgraph schemas are SDL strings, parsed during composition; `compose_services` returns the
supergraph or the composition errors.

```rust
// README example: compose
use hive_federation_composition::{compose_services, CompositionResult, ServiceDefinition};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let services = vec![ServiceDefinition::new(
        "users",
        r#"
            extend schema @link(url: "https://specs.apollo.dev/federation/v2.3", import: ["@key"])
            type User @key(fields: "id") { id: ID! name: String! }
            type Query { users: [User] }
            "#,
    )];
    match compose_services(&services)? {
        CompositionResult::Success(success) => println!("{}", success.supergraph_sdl()),
        CompositionResult::Failure(failure) => eprintln!("{failure}"),
    }
    Ok(())
}
```

The other functions upstream's `src/index.ts` exports (`validate`, `compose_schema_contract`,
`sort_sdl`, `transform_supergraph_to_public_schema`, ...) are at the crate root under their
snake_case names; the [crate README](crates/federation-composition/README.md#api) maps each
one. The Rust examples in this README run as doctests of `hive-federation-composition`.

### graphql_core

The graphql-js port is the `hive_federation_composition::graphql_core` module. Parsing, printing and
schema validation behave like graphql-js, including its error messages:

```rust
// README example: graphql_core
use hive_federation_composition::graphql_core;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let document = graphql_core::parse("type Query { hello: String }")?;
    println!("{}", graphql_core::print(&document));

    let schema = graphql_core::build_schema("type Query { hello: String }")?;
    graphql_core::assert_valid_schema(&schema)?;
    Ok(())
}
```

### @graphql-hive/federation-composition (npm)

```sh
npm install @graphql-hive/federation-composition
```

It runs the native Node-API addon (`@graphql-hive/federation-composition-napi`) where the addon has
a binary (Linux x64/arm64 with glibc, macOS arm64) and the WebAssembly build
(`@graphql-hive/federation-composition-wasm`) everywhere else; its `backend` export says which.
Either can also be installed on its own. All three packages have the same API: `composeServices` and `composeServicesWithContracts`, on each
subgraph's SDL as a string. Without connectors they compose the same supergraph SDL as
`@theguild/federation-composition`, byte for byte, with the same errors.

```js
import { composeServices } from "@graphql-hive/federation-composition";

using result = composeServices([
  { name: "users", url: "http://users", sdl: usersSdl },
  { name: "reviews", url: "http://reviews", sdl: reviewsSdl },
]);
const { supergraphSdl, publicSdl, errors } = result;
```

Errors are `{ message, code }` objects, `code` being upstream's `extensions.code`. A result holds
the composition in native or WebAssembly memory, which V8 does not count when it schedules a GC:
declare it with `using`, as above, or call `result.dispose()` once done with it. The packages need
Node.js 26 or later; `@graphql-hive/federation-composition` and the WebAssembly package also run in
browsers, through bundlers (the `"browser"` export condition). See [packages/federation-composition/README.md](packages/federation-composition/README.md), [packages/federation-composition-napi/README.md](packages/federation-composition-napi/README.md) and
[packages/federation-composition-wasm/README.md](packages/federation-composition-wasm/README.md).

## Performance

Measured against `@theguild/federation-composition` on Node.js, on the same idle machine, with
each implementation run on the same inputs: the 3,564 compositions upstream's test suite
performs and three fixtures. The charts and the method are on the
[research site](https://graphql-hive.github.io/federation-composition-rs/#optimize)
([source](research/journal/04-optimize.md)).

| Fixture      | Subgraphs | TypeScript | WebAssembly | Native Rust | Native + mimalloc |
| ------------ | --------: | ---------: | ----------: | ----------: | ----------------: |
| stars-stuff  |         5 |    2.68 ms |     0.57 ms |     0.30 ms |           0.22 ms |
| dgs (medium) |        11 |   60.09 ms |    22.07 ms |    12.18 ms |           9.10 ms |
| huge-schema  |       191 |  307.51 ms |   118.97 ms |    73.02 ms |          57.57 ms |

| Test-suite compositions (3,564) | TypeScript | WebAssembly | Native Rust | Native + mimalloc |
| ------------------------------- | ---------: | ----------: | ----------: | ----------------: |
| Median time                     |   0.633 ms |    0.116 ms |    0.065 ms |          0.048 ms |
| p90 time                        |   1.055 ms |    0.196 ms |    0.113 ms |          0.082 ms |
| Total of medians                |   2,509 ms |      487 ms |      268 ms |            197 ms |
| Speedup, geometric mean         |          — |       5.12× |       9.75× |            13.25× |
| Speedup, range                  |          — | 0.73×–6.88× | 4.68×–25.6× |       5.97×–29.1× |
| Cases slower than TypeScript    |          — |           2 |           0 |                 0 |

Native Rust is faster than TypeScript on every composition. WebAssembly is slower on 2
single-subgraph failures that take 13 µs in TypeScript, where the cost of crossing into
WebAssembly is larger than the composition. The library does not set a global allocator;
"Native + mimalloc" is an application that chooses mimalloc.

The machine is an Apple M4 Pro with Node.js 24.19. The WebAssembly numbers are for a build
without `wasm-opt`; the npm package is built with it. They were measured on parsed graphql-js
documents, through the former drop-in API of the WebAssembly package; the package now takes SDL
strings (`pnpm bench:corpus guild-wasm` measures it). The benchmark harness is described in
[bench/README.md](bench/README.md). Build the research site locally with
`pnpm --filter federation-composition-rust-research build` (output in `research/dist/`) or serve
it with `pnpm --filter federation-composition-rust-research dev`.

## Correctness

Three independent checks show that the port behaves like the TypeScript:

1. **Corpus differential.** Every composition upstream's test suite performs is recorded with its
   TypeScript output, and native Rust must produce identical output for each one
   ([`tests/corpus.rs`](crates/federation-composition/tests/corpus.rs)). At v0.28.0: 3,714 of
   3,714 identical.
2. **The test suite in Rust.** Upstream's tests are ported to Rust
   ([`tests/suite`](crates/federation-composition/tests/suite)): 3,823 tests, 17 ignored (upstream's skipped and todo tests).
3. **graphql-js differentials.** The `graphql_core` module is compared with graphql-js 17.0.2 on
   parsing, printing and errors
   ([`tests/graphql_core/differential.rs`](crates/federation-composition/tests/graphql_core/differential.rs)),
   and on building and validating the 1,966 schemas in the conformance corpus
   ([`tests/graphql_core/schema_differential.rs`](crates/federation-composition/tests/graphql_core/schema_differential.rs)).

Deliberate differences from upstream are listed, with their reasons, in
[`conformance/known-exceptions.json`](conformance/known-exceptions.json): the connectors cases, and
the two upstream tests that expect `@cacheTag` to be rejected (see below). Upstream's recorded
outputs are never edited.

The port also supports what upstream does not: `@cacheTag` (Federation v2.12+), validated and
composed into `@join__directive`, as Apollo does. Upstream rejects it with `UNSUPPORTED_FEATURE`;
[`tests/cache_tag.rs`](crates/federation-composition/tests/cache_tag.rs) covers it, with
the same error codes as Apollo's composition (the messages are the port's own). It also
composes Hive's `@cacheControl`, imported from `https://specs.graphql-hive.com/cache/v0.1`, into
`@join__directive`, one per distinct hint at a type or field, shared by the subgraphs that wrote
that hint, as the [cache control spec](docs/cache-control.spec.md) says;
[`tests/cache_control.rs`](crates/federation-composition/tests/cache_control.rs) covers it.

What both composition and Hive Router need to read these directives (the spec's versions, a
hint, the `@cacheTag` formats the router can build tags from) is in the public
[`cache`](crates/federation-composition/src/cache.rs) module, which the router depends on.

## Staying in sync with upstream

- [`UPSTREAM`](UPSTREAM) records the upstream release the Rust matches.
- `pnpm conformance` ([conformance/](conformance)) checks upstream out at that release into
  `conformance/upstream/` (gitignored), records the corpus and runs check 1 above. CI runs it on every pull
  request, on pushes to `main` and weekly ([`conformance.yml`](.github/workflows/conformance.yml)).
- A weekly watcher ([`upstream-watch.yml`](.github/workflows/upstream-watch.yml),
  `pnpm conformance:watch`) compares upstream's latest release with `UPSTREAM`. When a newer one
  exists, it runs the conformance check against it and opens or updates that release's GitHub
  issue ("Port upstream vX.Y.Z", labelled `upstream-sync`) with the diff of upstream's `src/` and `__tests__/` between the two tags, the Rust
  file each changed file maps to and the compositions whose output changed.

The procedure for porting a release is [docs/upstream-sync.md](docs/upstream-sync.md).

## Repository layout

| Path                                                                            | Contents                                                                                                                                                                                                                                                           |
| ------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| [`crates/federation-composition`](crates/federation-composition)                | The library; `src/` mirrors upstream's `src/` file for file, and `src/graphql_core/` mirrors graphql-js's files. Tests: `tests/suite`, `tests/corpus.rs`, `tests/js_semantics.rs`, and the graphql-js differentials and their generators in `tests/graphql_core/`. |
| [`crates/federation-composition-wasm`](crates/federation-composition-wasm)      | wasm-bindgen bindings used by the npm package.                                                                                                                                                                                                                     |
| [`packages/federation-composition-wasm/`](packages/federation-composition-wasm) | The npm package `@graphql-hive/federation-composition-wasm`: the loader (`index.js`), its types and its tests (`test/`).                                                                                                                                           |
| [`packages/federation-composition/`](packages/federation-composition)           | The npm package `@graphql-hive/federation-composition`: the loader that picks the addon or WebAssembly, its types and tests.                                                                                                                                       |
| [`packages/federation-composition-napi/`](packages/federation-composition-napi) | The npm package `@graphql-hive/federation-composition-napi`: the loader, its types and the build script of the addon in `crates/federation-composition-napi`. Its platform packages are `packages/federation-composition-napi-<platform>`.                         |
| [`e2e/`](e2e)                                                                   | The end-to-end test of publishing the npm packages to a Verdaccio registry in Docker and installing them from it.                                                                                                                                                  |
| [`conformance/`](conformance)                                                   | The upstream conformance check, the watcher and the known-exceptions list.                                                                                                                                                                                         |
| [`docs/`](docs)                                                                 | [Architecture](docs/architecture.md) and the [upstream sync procedure](docs/upstream-sync.md).                                                                                                                                                                     |
| [`crates/PORTING.md`](crates/PORTING.md)                                        | The porting guide: module mapping, JavaScript semantics to preserve, design decisions, test-porting rules.                                                                                                                                                         |
| [`bench/`](bench)                                                               | Benchmark and profiling scripts.                                                                                                                                                                                                                                   |
| [`research/`](research)                                                         | The research site and journal of the port.                                                                                                                                                                                                                         |
| [`UPSTREAM`](UPSTREAM)                                                          | The upstream release the Rust matches.                                                                                                                                                                                                                             |

## Development

```sh
export PATH="$HOME/.rustup/toolchains/stable-aarch64-apple-darwin/bin:$PATH"   # rustup's toolchain; see crates/PORTING.md
pnpm install
pnpm conformance     # check out upstream at UPSTREAM, record its compositions, compare native output
pnpm wasm:build && pnpm test:npm     # the WebAssembly package and its tests
node crates/federation-composition/tests/graphql_core/gen-corpus.mts          # graphql-js expected values, from the checkout
node crates/federation-composition/tests/graphql_core/gen-schema-corpus.mts   # graphql-js schema expected values, from the corpus
cargo test --workspace
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
```

`cargo test --workspace` needs the upstream checkout and the generated graphql-js corpora, so on a
fresh clone run the commands in this order. Building the WebAssembly package needs the
`wasm32-unknown-unknown` target and `wasm-bindgen-cli` 0.2.129; see
[crates/PORTING.md](crates/PORTING.md#toolchain). How the code is organized is in
[docs/architecture.md](docs/architecture.md).

Minimum supported Rust version: 1.87 (`rust-version` in [`Cargo.toml`](Cargo.toml); the `msrv`
job of [`ci.yml`](.github/workflows/ci.yml) checks it).

## License and credits

MIT. See [LICENSE](LICENSE).

This is a port of [`@theguild/federation-composition`](https://github.com/graphql-hive/federation-composition),
created and maintained by [The Guild](https://the-guild.dev), and of
[graphql-js](https://github.com/graphql/graphql-js) by the GraphQL Contributors. Both are MIT
licensed, and this project keeps their license and copyright notices (see [LICENSE](LICENSE) and
each crate's LICENSE). Thanks to The Guild for the original library and for encouraging this port.
