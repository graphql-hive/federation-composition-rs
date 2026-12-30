---
default: minor
---

# Support `@cacheTag`

Subgraphs linking Federation `v2.12` or later can now use `@cacheTag` instead of getting `UNSUPPORTED_FEATURE`. `@cacheTag(format:)` on root fields and resolvable entities (including `@interfaceObject` types) is composed the way Apollo composes it: `@join__directive(graphs:, name: "federation__cacheTag", args: {format:})` in the supergraph, with `@link(url: "https://specs.apollo.dev/cacheTag/v0.1", for: EXECUTION)`.

`@cacheTag` is validated like Apollo's composition does (same messages and codes: `CACHE_TAG_INVALID_FORMAT`, `CACHE_TAG_APPLIED_TO_NON_ROOT_FIELD`, `CACHE_TAG_INVALID_FORMAT_ARGUMENT_ON_ROOT_FIELD`, `CACHE_TAG_INVALID_FORMAT_ARGUMENT_ON_ENTITY`, `CACHE_TAG_ENTITY_NOT_RESOLVABLE`): only on root fields and resolvable entities, root fields reference `{$args.…}`, entities reference `{$key.…}` fields present in every `@key`, and each reference ends on a non-list scalar or enum.

Two more checks, for Hive Router, reject formats Apollo accepts:

- `{$key { upc }}` (a selection set) or `{$key . upc}` (spaces in the path): write the path, `{$key.upc}`. Hive Router reads only paths, and a format it can't read stops caching for its whole type or field.
- A `}` that closes no `{`, such as `p}-{$args.id}`: the format isn't a `TagFormat` (the public `cache` module), so Hive Router can't read it.
- Fixed text starting with `subgraph-` or `type-` (`CACHE_TAG_RESERVED_PREFIX`): Hive Router uses these for its own CDN cache tags (`subgraph-{subgraph}`, `type-{subgraph}-{type}`), so purging one would purge the other.

Upstream (`@theguild/federation-composition` v0.30.0) rejects `@cacheTag`, so this goes beyond it. Compositions that use neither `@cacheTag` nor Hive's cache spec give the same output as upstream.
