---
default: minor
---

# Support Hive's `@cacheControl`

Subgraphs on Federation `v2.8` or later can import `@cacheControl` and `CacheControlScope` from `https://specs.graphql-hive.com/cache/v0.1`, and imports can be renamed. The import is the only way to opt in: a subgraph's own `@cacheControl`, with `@composeDirective` or without, is an ordinary directive. Subgraph servers don't know the spec, so the subgraph declares the definitions below, exactly as written.

```graphql
extend schema
  @link(url: "https://specs.apollo.dev/federation/v2.8", import: ["@key"])
  @link(url: "https://specs.graphql-hive.com/cache/v0.1", import: ["@cacheControl", "CacheControlScope"])

enum CacheControlScope { PUBLIC PRIVATE }
directive @cacheControl(maxAge: Int, scope: CacheControlScope, inheritMaxAge: Boolean) on FIELD_DEFINITION | OBJECT

type User @key(fields: "id") @cacheControl(maxAge: 30) {
  id: ID!
  email: String @cacheControl(scope: PRIVATE)
}
```

Each hint stays tied to the subgraph that wrote it, so two subgraphs can give the same type different lifetimes:

```graphql
type User
  @join__directive(graphs: [A, B], name: "hive__cacheControl", args: {maxAge: 30})
  @join__directive(graphs: [C], name: "hive__cacheControl", args: {maxAge: 60, scope: PRIVATE})
```

The supergraph links the same spec, `https://specs.graphql-hive.com/cache/v0.1`, for `EXECUTION`. `@cacheControl` goes on object types and their fields. Interfaces get their implementations' hints, per subgraph: the lowest `maxAge`, and `PRIVATE` if any implementation is. When a type's definition and extensions carry different hints, each one's hint goes onto the fields declared in it. A supergraph without hints doesn't change.

Errors: an earlier Federation version (`CACHE_CONTROL_UNSUPPORTED_FEDERATION_VERSION`), an invalid `maxAge` or `scope` (`CACHE_CONTROL_INVALID_ARGUMENT`), importing `@cacheControl` without `CacheControlScope` (`INVALID_LINK_DIRECTIVE_USAGE`), a definition that doesn't match the spec's, such as one that also allows `INTERFACE | UNION` (`DIRECTIVE_DEFINITION_INVALID`, saying what differs), a hint on an interface, an interface's field (`CACHE_CONTROL_INVALID_LOCATION`) or a union, and different hints on a type's definition and extensions when one of them declares no fields (`CACHE_CONTROL_BLOCK_WITHOUT_FIELDS`).
