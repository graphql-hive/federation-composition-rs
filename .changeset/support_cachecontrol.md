---
default: minor
---

# Support Hive's `@cacheControl`

Subgraphs on Federation `v2.8` or later can import `@cacheControl` from `https://specs.graphql-hive.com/cache/v0.1`. Composition supplies its definitions, like it does for `@key`, and imports can be renamed. Without an import it's `@cache__cacheControl`. A subgraph can also keep its own matching definition and pass it on with `@composeDirective`.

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

The supergraph links the same spec, `https://specs.graphql-hive.com/cache/v0.1`, for `EXECUTION`. Interfaces also get their implementations' hints, per subgraph: the lowest `maxAge`, and `PRIVATE` if any implementation is. A supergraph without hints doesn't change.

Errors: an earlier Federation version (`CACHE_CONTROL_UNSUPPORTED_FEDERATION_VERSION`), an invalid `maxAge` or `scope` (`CACHE_CONTROL_INVALID_ARGUMENT`), and a definition that doesn't match the spec's (`DIRECTIVE_DEFINITION_INVALID`). A hint on a union is dropped.
