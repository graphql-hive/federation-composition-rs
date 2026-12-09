---
default: minor
---

# Support Hive's `@cacheControl`

Subgraphs on Federation `v2.8` or later can import `@cacheControl` from `https://specs.graphql-hive.com/cache/v0.1`. Composition supplies its definitions, like it does for `@key`, and imports can be renamed. The import is the only way to opt in: a subgraph's own `@cacheControl`, with `@composeDirective` or without, is an ordinary directive.

```graphql
extend schema
  @link(url: "https://specs.apollo.dev/federation/v2.8", import: ["@key"])
  @link(url: "https://specs.graphql-hive.com/cache/v0.1", import: ["@cacheControl"])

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

Errors: an earlier Federation version (`CACHE_CONTROL_UNSUPPORTED_FEDERATION_VERSION`), an invalid `maxAge` or `scope` (`CACHE_CONTROL_INVALID_ARGUMENT`), a definition that doesn't match the spec's (`DIRECTIVE_DEFINITION_INVALID`), a hint on an interface, an interface's field (`CACHE_CONTROL_INVALID_LOCATION`) or a union, and different hints on a type's definition and extensions when one of them declares no fields (`CACHE_CONTROL_BLOCK_WITHOUT_FIELDS`).
