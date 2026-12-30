---
default: minor
---

# Support Hive's `@cacheControl`

Subgraphs on Federation `v2.8` or later can import `@cacheControl` and `CacheControlScope` from `https://specs.graphql-hive.com/cache/v0.1`, and imports can be renamed. The import is the only way to opt in: a subgraph's own `@cacheControl`, with `@composeDirective` or without, is an ordinary directive. Composition supplies the definitions, Apollo Server's. Subgraph servers don't know the spec, so a subgraph may declare them for its own server; that copy must match, with `scope` nullable or not, and without argument defaults:

```graphql
extend schema
  @link(url: "https://specs.apollo.dev/federation/v2.8", import: ["@key"])
  @link(url: "https://specs.graphql-hive.com/cache/v0.1", import: ["@cacheControl", "CacheControlScope"])

enum CacheControlScope { PUBLIC PRIVATE }
directive @cacheControl(maxAge: Int, scope: CacheControlScope, inheritMaxAge: Boolean) on FIELD_DEFINITION | OBJECT | INTERFACE | UNION

type User @key(fields: "id") @cacheControl(maxAge: 30) {
  id: ID!
  email: String @cacheControl(scope: PRIVATE)
}
```

Composition doesn't interpret hints. Each one goes, as written, to the same object type, interface or field in the supergraph, tied to the subgraph that wrote it, so two subgraphs can give the same type different lifetimes. Working out a lifetime from them is the router's job:

```graphql
type User
  @join__directive(graphs: [A, B], name: "hive__cacheControl", args: {maxAge: 30})
  @join__directive(graphs: [C], name: "hive__cacheControl", args: {maxAge: 60, scope: PRIVATE})
```

As in Apollo Server, `inheritMaxAge: true` drops `maxAge`. `scope: PUBLIC` is kept, so a router can tell data that's safe to share from data nobody said anything about. Nothing is derived: an interface has only its own hint. The supergraph links the same spec, `https://specs.graphql-hive.com/cache/v0.1`, for `EXECUTION`. A supergraph without hints doesn't change.

Errors:

- `UNKNOWN_LINK_VERSION`: a link to a version of the cache spec other than `v0.1`.
- `CACHE_CONTROL_UNSUPPORTED_FEDERATION_VERSION`: an earlier Federation version.
- `CACHE_CONTROL_INVALID_ARGUMENT`: an invalid `maxAge` (not from 0 to 2147483647, the largest GraphQL `Int`) or `scope`.
- `CACHE_CONTROL_INVALID_LOCATION`: a hint on an interface's field, which goes on that field of the implementing types, or on a union, which goes on its members or the fields returning it.
- `CACHE_CONTROL_CONFLICTING_HINTS`: a type's definition and extensions with different hints. The same hint repeated is fine.
- `INVALID_LINK_DIRECTIVE_USAGE`: importing anything but `@cacheControl` and `CacheControlScope` (`cacheControl` without the `@` included), or using `scope` without importing `CacheControlScope`. A subgraph that never uses `scope` doesn't need the import.
- `DIRECTIVE_DEFINITION_INVALID`: a definition that doesn't match the one above, saying what differs.

## Shared with Hive Router

The public `cache` module has what composition writes and Hive Router reads, so the two can't disagree: the spec's versions (`CacheVersion`), a hint (`CacheControl`, read the way Apollo Server reads it), the `@join__directive` names, the `@cacheTag` formats Hive Router can build tags from (`TagFormat`), and the cache tag prefixes it keeps for itself.
