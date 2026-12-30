---
default: minor
---

# Support `@cacheTag`

Subgraphs linking Federation `v2.12` or later can now use `@cacheTag` instead of getting `UNSUPPORTED_FEATURE`. `@cacheTag(format:)` on root fields and resolvable entities (including `@interfaceObject` types) is composed the way Apollo composes it: `@join__directive(graphs:, name: "federation__cacheTag", args: {format:})` in the supergraph, with `@link(url: "https://specs.apollo.dev/cacheTag/v0.1", for: EXECUTION)`.

`@cacheTag` is validated with the same rules and error codes as Apollo's composition (`CACHE_TAG_INVALID_FORMAT`, `CACHE_TAG_APPLIED_TO_NON_ROOT_FIELD`, `CACHE_TAG_INVALID_FORMAT_ARGUMENT_ON_ROOT_FIELD`, `CACHE_TAG_INVALID_FORMAT_ARGUMENT_ON_ENTITY`, `CACHE_TAG_ENTITY_NOT_RESOLVABLE`): only on root fields and resolvable entities, root fields reference `{$args.…}`, entities reference `{$key.…}` fields present in every `@key`, and each reference ends on a non-list scalar or enum. A longer path goes through input objects in `$args` (`{$args.filter.id}`) and through object or interface fields in `$key`. No field on the way can be a list: Hive Router can't read a field from one, so `{$key.locs.id}` with `locs: [Loc!]!` is rejected like a path ending on a list, even though it can be part of a `@key`. The messages are our own, and name the format, where it is and the value at fault.

A format must also be one Hive Router can build tags from (`TagFormat`, in the public `cache` module), so some formats Apollo accepts are rejected:

- Values are plain paths: `{$key.upc}`, not `{$key { upc }}` (a selection set) or `{$key . upc}` (spaces inside the path), and a `}` can't appear outside a value (`CACHE_TAG_INVALID_FORMAT`).
- A format can't be empty, and its fixed text must be printable ASCII without spaces: no control characters (`\n`, `\t`), no non-ASCII characters (`CACHE_TAG_INVALID_FORMAT`). Hive Router sends tags in a CDN header (`Cache-Tag`, `Surrogate-Key`, `Edge-Cache-Tag` or a custom one), and none of them takes such a tag; one it can't send makes the response private. Values (`{$args.id}`) are runtime data and aren't checked.
- Fixed text can't start with `subgraph-` or `type-` (`CACHE_TAG_RESERVED_PREFIX`): Hive Router uses these for its own CDN cache tags (`subgraph-{subgraph}`, `type-{subgraph}-{type}`), so purging one would purge the other.

Upstream (`@theguild/federation-composition` v0.30.0) rejects `@cacheTag`, so this goes beyond it. Compositions that use neither `@cacheTag` nor Hive's cache spec give the same output as upstream.
