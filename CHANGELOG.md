# Changelog

The changes of every crate and npm package of federation-composition-rs, which share one version
(knope.toml).

## 0.1.11 (2026-12-17)

### Features

#### Support federation v2.14

Support `@link(url: "https://specs.apollo.dev/federation/v2.14")`. Federation v2.14 has the same directives as v2.13. Previously a subgraph linking v2.14 failed with `UNKNOWN_FEDERATION_LINK_VERSION`.

### Fixes

#### Align link and `@interfaceObject` error messages with Apollo composition

- `INVALID_LINK_DIRECTIVE_USAGE` for a feature linked twice now reads `Cannot link feature "<url>" since it has already been linked in the schema.` instead of `Duplicate inclusion of feature <url>`.
- `INTERFACE_OBJECT_USAGE_ERROR` for a type declared with `@interfaceObject` in every subgraph that defines it now fixes the "is is" typo and lists those subgraphs: `... in which it is defined (it is defined in subgraphs "a" and "b" but should be defined as an interface in at least one subgraph)`.

#### Report `DIRECTIVE_COMPOSITION_ERROR` for composed directives without a definition

Report `DIRECTIVE_COMPOSITION_ERROR` when a directive composed with `@composeDirective` is not defined in any of the subgraphs that compose directives of the latest version of its core feature. Previously composition succeeded.

Subgraphs on the latest version of a feature do not each need to define every composed directive: one definition among them is enough. For example, one subgraph can link a feature, compose `@foo` and `@bar`, and define both, while another subgraph links the same feature version, composes only `@foo`, and defines only `@foo`.

#### Report `INTERFACE_OBJECT_USAGE_ERROR` for `@interfaceObject` with a Federation 1 interface `@key`

Report `INTERFACE_OBJECT_USAGE_ERROR` when a Federation 2 subgraph uses `@interfaceObject` on a type and a Federation 1 subgraph defines `@key` on an interface with the same name. A `@key` on an interface in a Federation 1 subgraph does not guarantee that the subgraph can resolve the `__typename` of the implementation types, which `@interfaceObject` depends on. Previously composition succeeded.

`@interfaceObject` on other types can still be used alongside Federation 1 subgraphs.

#### Report `INVALID_LINK_DIRECTIVE_USAGE` for `@link` name conflicts

Report `INVALID_LINK_DIRECTIVE_USAGE` for name conflicts between linked features and their imports. Previously composition succeeded. Only the first conflict of each subgraph is reported:

- Two features with the same name (or renamed with `as:` to the same name), including the `federation` and `link` specs: `Cannot link feature <url> as "<name>" since another feature "<url>" already uses that alias. Please rename the feature to avoid conflicts via "as".`
- The same name imported from two features: `Cannot import "<name>" from feature "<url>" since it was previously imported from feature "<url>". Please rename the import to avoid conflicts via "as".`
- An import that matches the root directive (`@<name>`) or a namespaced name (`<name>__*`) of another feature: `Cannot import "<name>" from feature "<url>" since it can be confused with a namespaced name from another linked feature "<url>". Please rename the import or feature to avoid conflicts via "as".`
- `@tag` or `@inaccessible` imported from the federation spec while `https://specs.apollo.dev/tag` or `https://specs.apollo.dev/inaccessible` is also linked: `Please import "@tag" from the feature "https://specs.apollo.dev/federation" instead of using "https://specs.apollo.dev/tag" to avoid potential unexpected behavior in the future.`

Rename the feature with `as:` or the import with `import: [{ name: "@x", as: "@y" }]` to resolve a conflict.

#### Link only features of directives composed with `@composeDirective`

Only directives merged with `@composeDirective` are checked for matching names and features across subgraphs, and only their features are linked in the supergraph, as Apollo composition does. Previously a directive imported from a custom feature but not composed could fail composition with `DIRECTIVE_COMPOSITION_ERROR` ("Composed directive ... is not linked by the same core feature in every subgraph" or "... has incompatible name across subgraphs"), and its `@link` was added to the supergraph.

## 0.1.10 (2026-12-15)

### Fixes

#### Report `INTERFACE_KEY_MISSING_IMPLEMENTATION_TYPE` for every subgraph missing implementation types

Report `INTERFACE_KEY_MISSING_IMPLEMENTATION_TYPE` for every subgraph that has a resolvable `@key` on an interface but does not define all of the interface's implementation types, as Apollo composition does.

Previously the check was skipped entirely when any subgraph used `@interfaceObject`, and otherwise ran only when some subgraph with the interface `@key` defined no implementation types at all. In that case it also reported subgraphs that were not missing any implementation types, or whose only interface `@key` is `resolvable: false`.

#### Report `INTERFACE_FIELD_NO_IMPLEM` for interfaces missing a field added by an `@interfaceObject`

Report `INTERFACE_FIELD_NO_IMPLEM` when an interface implements another interface but lacks a field that an `@interfaceObject` added to the implemented interface, as Apollo composition does. Previously composition succeeded and produced an invalid supergraph.

## 0.1.9 (2026-12-15)

### Fixes

#### Report `INVALID_FIELD_SHARING` for implementation fields resolved by an `@interfaceObject`

Report `INVALID_FIELD_SHARING` when a non-shareable field of an interface implementation is also resolved by an `@interfaceObject` type in another subgraph, either as one of its `@key` fields or through `@provides`. Previously these subgraphs composed, unlike with Apollo composition.

Fix a crash (`Expected Item to be an interface type`) when a field with `@provides` that returns an `@interfaceObject` type is defined before that type in the subgraph.

#### Reject `@override` on fields of `@interfaceObject` types

Reject `@override` on fields of `@interfaceObject` types with `OVERRIDE_COLLISION_WITH_ANOTHER_DIRECTIVE`, as Apollo composition does. Previously these subgraphs composed.

#### Respect `@shareable` on `@interfaceObject` types and their fields

Respect `@shareable` on `@interfaceObject` types and their fields. Previously it was ignored, so a field defined by several `@interfaceObject` subgraphs failed with `INVALID_FIELD_SHARING`, even when marked `@shareable` in all of them.

## 0.1.8 (2026-12-15)

### Fixes

#### Fix false-positive `SATISFIABILITY_ERROR` for non-entity implementations of an `@interfaceObject`

Non-entity types implementing an interface can now reach fields of an `@interfaceObject` type in another subgraph. Implementations only need to resolve the `@interfaceObject`'s key fields; they no longer have to be entities themselves.

For example, the following subgraphs now compose successfully (as they do with Apollo composition):

```graphql
## Subgraph A
type Query {
  cart: Cart
}

type Cart {
  items: [Item]
}

interface Item {
  skuId: ID!
}

type DigitalItem implements Item {
  skuId: ID! @shareable
  download: Boolean
}

type PhysicalItem implements Item {
  skuId: ID! @shareable
  shipping: Boolean
}
```

```graphql
## Subgraph B
type Item @interfaceObject @key(fields: "skuId") @shareable {
  skuId: ID!
  product: Product
}

type Product {
  id: ID!
  name: String
}
```

Previously, composition failed with `cannot find field "DigitalItem.product"` (and the same for `PhysicalItem.product`), unless `@key(fields: "skuId")` was added to `Item`, `DigitalItem` and `PhysicalItem` in subgraph A.

`@external` fields of `@interfaceObject` types are no longer treated as resolvable by the `@interfaceObject`'s own subgraph when validating `@requires`.

## 0.1.7 (2026-12-14)

### Features

#### `tags` of a composed supergraph

A successful composition now has `tags`: the distinct `@tag(name:)` values of the supergraph, sorted. These are the tags a contract can include or exclude, so they no longer have to be found by parsing `supergraphSdl`.

In Rust it is `CompositionSuccess::tags()`. A contract has no tags, as its tag filter replaces every `@tag`: in JavaScript a contract's result is a `ContractCompositionResult`, whose `ContractCompositionSuccess` has no `tags`.

## 0.1.6 (2026-12-11)

### Features

#### Accept federation v2.10 to v2.13

Subgraphs can link `https://specs.apollo.dev/federation/v2.10`, `v2.11`, `v2.12` and `v2.13`. The supergraph uses join v0.5, as for v2.8 and v2.9.

Features of these versions that this library cannot compose yet fail the composition with an `UNSUPPORTED_FEATURE` error instead of being dropped from the supergraph:

- Apollo Connectors: a v2.10+ subgraph that links `https://specs.apollo.dev/connect`.
- `@cacheTag` (v2.12+).

Versions above v2.13 are still rejected (`UNKNOWN_FEDERATION_LINK_VERSION`). Federation versions are now compared by major and minor number, so v2.10 ranks above v2.9.

### Fixes

#### Support Node.js 22.12.0 and later in `@graphql-hive/federation-composition-wasm`

`@graphql-hive/federation-composition-wasm` required Node.js 26 or later in its `engines` field. It now requires Node.js 22.12.0 or later, so it installs without an engine warning, or an error with `engine-strict`, on Node.js 22 and 24.

## 0.1.5 (2026-12-10)

### Fixes

#### Add a memory limit to `@graphql-hive/federation-composition-wasm`

`setMemoryLimit(bytes)` limits the WebAssembly memory of the instance, so a composition that needs too much memory fails on its own instead of growing the process until it runs out of memory. `setMemoryLimit(null)` removes the limit.

- A composition beyond the limit throws an `Error` with `code: "ERR_WASM_MEMORY_LIMIT"`.
- The failed allocation traps the instance, as a Rust panic does. In Node.js, the next call loads a fresh instance, which keeps the limit. In the browser, every call throws until the page is reloaded.
- Each worker thread loads its own instance, so its limit and its memory are separate from other threads'. A worker that exceeds its limit does not affect the others.
- Memory that was already grown is kept, as WebAssembly memory never shrinks.

`memoryUsage()` returns the size of the WebAssembly memory in bytes. As that memory never shrinks, it is the most the instance has used so far.

#### Free the memory of a trapped WebAssembly instance in Node.js

After a Rust panic, or an allocation beyond the memory limit, trapped the instance, `@graphql-hive/federation-composition-wasm` loaded a fresh one, but Node.js kept the trapped one, with all of its memory, reachable through the module's `children`. Every trap grew the process by the memory of the trapped instance. The trapped instance is now unreferenced, so its memory is freed.

## 0.1.4 (2026-12-09)

### Fixes

#### Lower peak memory of composition

Composing uses much less memory, most of all with `@graphql-hive/federation-composition-wasm`, and the output is unchanged. On a 745-subgraph schema, composing and reading `supergraphSdl` and `publicSdl` peaks at 303 MB on WebAssembly instead of 526 MB, and is faster too.

Reading `publicSdl` no longer holds the whole supergraph document in memory. Calling `dispose()` once the SDLs are read frees the rest at once.

## 0.1.3 (2026-12-08)

### Fixes

#### Add `dispose()` to composition results

Results of `composeServices` and `composeServicesWithContracts` now have `dispose()` and `[Symbol.dispose]`, so they can be declared with `using`. This applies to `@graphql-hive/federation-composition` on both backends, `@graphql-hive/federation-composition-napi` and `@graphql-hive/federation-composition-wasm`.

Before, a result's native or WebAssembly memory was freed only when a GC collected the result. V8 does not count that memory when it schedules a GC, so a process composing many times could build up memory. With WebAssembly it is worse: its memory never shrinks, so that build-up stays for as long as the process runs.

- `dispose()` frees the composition right away and can be called more than once.
- After `dispose()`, an SDL that was already read can still be read. Reading one that was not read yet throws.
- On a failure, `dispose()` does nothing.
- On `composeServicesWithContracts`, `dispose()` disposes the supergraph's result and every contract's.

Both methods are non-enumerable, so spreading or serializing a result gives the same output as before.

## 0.1.2 (2026-12-08)

### Fixes

#### Initial release

First release of the Rust port of [`@theguild/federation-composition`](https://github.com/graphql-hive/federation-composition), matching upstream v0.28.0: it composes Apollo Federation v1 and v2 subgraphs into the same supergraph SDL, byte for byte, and reports the same errors (message, `extensions.code` and order) as the TypeScript library.

Published packages:

- `hive-federation-composition` (crates.io): the composition library.
- `@graphql-hive/federation-composition` (npm): the composition API for Node.js, backed by the Node-API addon where available and WebAssembly elsewhere.
- `@graphql-hive/federation-composition-napi` (npm): the Node-API addon, with prebuilt binaries for `linux-x64-gnu`, `linux-arm64-gnu` and `darwin-arm64`.
- `@graphql-hive/federation-composition-wasm` (npm): the WebAssembly build.

## 0.1.1 (2026-10-20)

- Rename the crates to graphql-core and federation-composition
