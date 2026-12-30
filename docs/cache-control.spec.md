# Cache control spec, v0.1 (proposal)

`@cacheControl` lets a subgraph say how long its data can be cached, and whether it's per user. This spec covers how those hints get from subgraphs into the supergraph, and how a router reads them. Each hint stays tied to the subgraph that wrote it, so two subgraphs can give the same type different lifetimes.

Why per subgraph: other cross-cutting directives, like `@authenticated`, `@requiresScopes`, `@policy` and `@cost`, are merged across subgraphs into one value, because they describe the field whoever serves it. A lifetime describes how fresh one subgraph's copy of the data is. Merging would hold every subgraph to the shortest lifetime any of them asked for, so this spec keeps one hint per subgraph instead.

Three parts:

1. **Subgraphs** write `@cacheControl`, the same directive many GraphQL servers already support.
2. **Composition** carries every hint, as written, into a `@join__directive` that names the subgraphs it came from. It works nothing out from them.
3. **The router** reads those per subgraph and works out how long each fetch can be cached, and who it can be shared with.

`@cacheTag` isn't part of this spec. Subgraphs import it from Apollo's federation link, and it reaches the supergraph the way Apollo emits it (`federation__cacheTag`, `https://specs.apollo.dev/cacheTag/v0.1`).

## 1. Subgraphs

### The directive

```graphql
enum CacheControlScope {
  PUBLIC
  PRIVATE
}

directive @cacheControl(
  maxAge: Int
  scope: CacheControlScope
  inheritMaxAge: Boolean
) on FIELD_DEFINITION | OBJECT | INTERFACE | UNION
```

This is Apollo Server's definition, so one that's already in a subgraph works as is. `scope` may also be declared non-null (`scope: CacheControlScope!`), and some locations may be left out. No argument may have a default value: composition carries only the arguments written on each use (2.2), so `scope: CacheControlScope = PRIVATE` would be lost.

Where it can go:

| Location | Hint allowed? |
| --- | --- |
| Object type | Yes |
| Field of an object type | Yes |
| Interface | Yes. It replaces the lowest `maxAge` of its types (3.3, step 1). |
| Field of an interface | Error (2.4). Put it on that field of the types implementing the interface. |
| Union | Error (2.4). Put it on the union's members, or on the fields returning it. |

The two errors hold even though the definition allows `UNION` and `FIELD_DEFINITION`. `@join__directive` can't sit on a union. Apollo Server ignores hints on interface fields without a word, so someone could write `PRIVATE` there and believe the data is protected.

| Argument | Meaning |
| --- | --- |
| `maxAge` | Seconds the data can be cached. `0` means not at all. |
| `scope` | `PRIVATE`: the data belongs to one user and is cached per user, or not at all. `PUBLIC`: it can be shared, even when the request has credentials. Left out: shared, unless the request has credentials (3.4). |
| `inheritMaxAge` | `true`: this field, or fields returning this type, take the lifetime of the field above instead of counting as having none. A `maxAge` next to it is ignored. |

### Opting in

A subgraph opts in one way only: it links the cache spec and imports `@cacheControl` from it.

```graphql
extend schema
  @link(url: "https://specs.apollo.dev/federation/v2.8", import: ["@key"])
  @link(url: "https://specs.graphql-hive.com/cache/v0.1", import: ["@cacheControl", "CacheControlScope"])
```

The cache link works like Apollo's federation link:

- **Definitions come from composition**, the way `@key`'s do. The subgraph doesn't have to declare `@cacheControl` or `CacheControlScope`. If it does, for example because its server needs them, they must match the ones above.
- **The import is required.** Imports can be renamed, the same as any import from Apollo's links: `import: [{ name: "@cacheControl", as: "@cache" }]` is this spec's directive under another name. Linking the spec without importing `@cacheControl` isn't an opt-in, and `@cache__cacheControl` is an unknown directive (2.4).
- **The names are `"@cacheControl"` and `"CacheControlScope"`.** Importing anything else, `"cacheControl"` without the `@` included, is an error (2.4), as for Apollo's federation link.
- **`CacheControlScope` has to be imported to use `scope`.** A subgraph that never uses `scope` doesn't need it.
- **The federation version must be v2.8 or later**, the first that composes with `join/v0.5` (2.1). Apollo does the same with `@cacheTag`, which needs v2.12. Composition never raises the `join` version on its own.

Nothing else opts in. A subgraph's own `@cacheControl` definition, passed on with `@composeDirective` or not, is an ordinary directive and this spec doesn't apply to it, even when its definition matches the one above.

A server that already turns `@cacheControl` into its own `Cache-Control` response header can keep doing so. Where the two differ, see 3.7. The router's lifetime is never longer than the header's, and it's never shared when the header says private.

## 2. Composition

### 2.1 When the spec is added

Only when at least one subgraph uses `@cacheControl` on at least one type or field. A supergraph without any use gets nothing from this spec: no `@link`, no definitions, no `@join__directive`. Routers that don't know the spec see the same supergraph as before.

When it's added, the supergraph gets:

```graphql
schema
  @link(url: "https://specs.apollo.dev/link/v1.0")
  @link(url: "https://specs.apollo.dev/join/v0.5", for: EXECUTION)
  @link(url: "https://specs.graphql-hive.com/cache/v0.1", for: EXECUTION)
{
  query: Query
}
```

`for: EXECUTION`, because a router that ignores the hints would cache differently than the subgraphs asked. It must refuse the supergraph instead. `join/v0.5` or later, the first with `@join__directive`. Subgraphs already get it from the federation version they need (1, Opting in).

Neither `@cacheControl` nor `CacheControlScope` is added to the supergraph. Composition always turns an imported `@cacheControl` into the form below. A subgraph's own `@cacheControl` (1, Opting in) isn't this spec's, so it's left to the usual composition rules and never becomes a `hive__cacheControl` application.

### 2.2 The form

```graphql
@join__directive(graphs: [<graph>, ...], name: "hive__cacheControl", args: {<arguments>})
```

- `name` is always `"hive__cacheControl"`, whatever the subgraph imported it as.
- `graphs` lists the subgraphs with these exact arguments at this location. Subgraphs with the same arguments share one application. Each subgraph appears in at most one application per location.
- `args` carries the arguments the subgraph wrote, normalized. Composition adds nothing of its own.
  - `inheritMaxAge: true` drops `maxAge`. `inheritMaxAge: false` is left out.
  - `scope: PUBLIC` is kept. It lets a router tell data that's safe to share from data nobody said anything about (3.4).
  - A `maxAge` that isn't a non-negative `Int` (0 to 2147483647) is a composition error.
  - An application left with no arguments isn't emitted. It says nothing.

Locations:

| Subgraph location | Supergraph |
| --- | --- |
| Object type | On the type, one application per distinct argument set |
| Field of an object type | On the field |
| Interface | On the interface |
| Type extension (`extend type`) | Same as the type: a type has one hint |
| `@interfaceObject` | On the interface, for that subgraph |
| Interface field, union | Error (2.4) |

A type has one hint per subgraph, whichever of its definition and extensions it's on, and it covers every field. Repeating the same arguments is fine. Different ones are an error (2.4), since there's no right way to read them: a field that needs its own hint should carry it itself. `scope: PUBLIC` and no `scope` are different too, because they mean different things when a request has credentials (3.4).

Nothing is derived. An interface without a hint of its own gets no application, whatever its implementations say, and an interface's field never gets one. Working those out is the router's job (3.3), because composition can't: what a missing `maxAge` means is router configuration (4), a union can't carry the result, and one hint on an interface's field would hold every type to the shortest lifetime, even in a fetch that's only about one of them (5.4).

### 2.3 Example

Subgraph A:

```graphql
type User @key(fields: "id") @cacheControl(maxAge: 30) {
  id: ID!
  name: String
  email: String @cacheControl(scope: PRIVATE)
}
```

Subgraph B:

```graphql
type User @key(fields: "id") @cacheControl(maxAge: 30) {
  id: ID!
  name: String @shareable
  friends: [User] @cacheControl(inheritMaxAge: true)
}
```

Subgraph C:

```graphql
type User @key(fields: "id") @cacheControl(maxAge: 60, scope: PRIVATE) {
  id: ID!
  plan: Plan
}

type Plan { tier: String }
```

Supergraph:

```graphql
type User
  @join__type(graph: A, key: "id")
  @join__type(graph: B, key: "id")
  @join__type(graph: C, key: "id")
  @join__directive(graphs: [A, B], name: "hive__cacheControl", args: {maxAge: 30})
  @join__directive(graphs: [C], name: "hive__cacheControl", args: {maxAge: 60, scope: PRIVATE})
{
  id: ID!
  name: String @join__field(graph: A) @join__field(graph: B)
  email: String
    @join__field(graph: A)
    @join__directive(graphs: [A], name: "hive__cacheControl", args: {scope: PRIVATE})
  friends: [User]
    @join__field(graph: B)
    @join__directive(graphs: [B], name: "hive__cacheControl", args: {inheritMaxAge: true})
  plan: Plan @join__field(graph: C)
}
```

### 2.4 Checks

Errors, the supergraph isn't produced:

| Code | When |
| --- | --- |
| `DIRECTIVE_DEFINITION_INVALID` | The subgraph's own definition of the imported `@cacheControl` or `CacheControlScope` doesn't match 1. The error says what differs. |
| `INVALID_LINK_DIRECTIVE_USAGE` | The cache link imports something other than `@cacheControl` and `CacheControlScope`, such as `cacheControl` without the `@`. Or `scope` is used, and `CacheControlScope` isn't imported from the cache spec. |
| `UNKNOWN_LINK_VERSION` | A subgraph links a version of the cache spec other than v0.1, or no version, whether or not it imports anything. |
| `CACHE_CONTROL_UNSUPPORTED_FEDERATION_VERSION` | `@cacheControl` is used in a subgraph on a federation version before v2.8. |
| `CACHE_CONTROL_INVALID_ARGUMENT` | A `maxAge` that's negative or not an `Int` (a signed 32-bit number, so at most 2147483647), or a `scope` other than `PUBLIC` and `PRIVATE`. |
| `CACHE_CONTROL_INVALID_LOCATION` | `@cacheControl` on a field of an interface, or on a union. |
| `CACHE_CONTROL_CONFLICTING_HINTS` | A type's definition and extensions have different arguments in one subgraph. |

`@cache__cacheControl`, used without importing `@cacheControl`, fails as any unknown directive does.

These aren't errors, and composition says nothing about them:

- `maxAge` next to `inheritMaxAge: true`. The `maxAge` is dropped.
- A `@shareable` field, or a type defined in several subgraphs, with different hints across them. Each subgraph's data lives by its own hint. Be careful with `scope`: a field that's `PRIVATE` in one subgraph and not in another is only private when it's fetched from the first.

## 3. Router

### 3.1 Turning it on

A router supports the spec by reading `@join__directive(name: "hive__cacheControl")` when the supergraph links `https://specs.graphql-hive.com/cache/v0.1`.

- No link: the spec is off. Subgraph `Cache-Control` headers decide alone.
- A link to a version the router doesn't support: the router refuses the supergraph (it's `for: EXECUTION`). This holds on reload too: the router keeps the supergraph it has.
- `graphs` values map to subgraph names through `join__Graph` and its `@join__graph(name:)`.

A router reads nothing else. A plain `@cacheControl` in the supergraph is ignored.

### 3.2 Which subgraphs use it

A subgraph **uses the spec** when it appears in the `graphs` of at least one `hive__cacheControl` application. The rest don't: their fetches are cached by their `Cache-Control` header alone, as if the spec weren't there. The rules below only apply to fetches sent to a subgraph that uses the spec, with that subgraph's hints. Another subgraph's hints never apply.

### 3.3 A fetch's lifetime

The router works out a hint for each fetch from the operation it sends to the subgraph. A hint is a `maxAge`, or none, and who may get the data (3.4).

Every field in that operation counts, the ones the planner added for a `@requires` or `@key` included: their data is in the response, and so in the cache. Hints on `@inaccessible` types and fields count for the same reason, so they're read from the whole supergraph and not from the public schema. `__typename` counts as nothing.

1. **A type's hint** is its own when it's an object type. An interface or union gets its hint from the object types it can be in that subgraph (`@join__implements(graph:)`, `@join__unionMember(graph:)`):
   - An interface's own `maxAge` or `inheritMaxAge` wins. A union can't have one.
   - Otherwise its `maxAge` is the lowest of its types. When all of them say `inheritMaxAge: true`, so does it. When one has neither, it counts as having no `maxAge` (step 3).
   - It's `PRIVATE` when it, or any of its types, is.
   - An `@interfaceObject` is like an object type in its subgraph: it has only its own hint.
2. **A field's hint** takes its `maxAge` from the field itself, or from its return type when the field has none. So a field's `maxAge` wins over its type's, and a field's `inheritMaxAge` only counts when its return type has no `maxAge`. The return type is the one the field has in that subgraph (`@join__field(type:)`).
3. **A field with no `maxAge` after step 2** counts as:
   - `0` when it's a root field, even with `inheritMaxAge`, since there's no field above it;
   - `0` when it returns an object, interface or union, unless the field or its return type says `inheritMaxAge: true`;
   - nothing of its own otherwise: scalars and enums, and fields with `inheritMaxAge`. The field above decides.

   The `0` here is what `missing_max_age: zero` does, the default. With `missing_max_age: unlimited`, a missing `maxAge` never limits anything: every field without one, root fields included, takes the field above's lifetime, or leaves it to the header.
4. **A field selected on an interface** counts once for every object type the object can be, each with that type's own field hint. A fragment (`... on Book`) adds no hint of its own. It narrows down which types the object can be, so inside it only those types' fields count.
5. **The fetch's hint** is the lowest `maxAge` of every field it selects (lower means the smaller number). A `maxAge` on the root type itself caps each of its fetches.
6. **Entity fetches** (`_entities`) get one hint per entity, picked by the `__typename` of its representation. That's the concrete object type, even when the planner got there through an interface, so the type's own hint applies, not the interface's. With an `@interfaceObject` the `__typename` is the interface. No field returns the entity here, so its type's `maxAge` is the default for its fields, and each one can live shorter or longer:
   - A field with its own `maxAge` counts as that.
   - `__typename`, and the scalar fields of its `@key`, count as nothing without their own. The entity is looked up by its key, so the key can't be out of date. With several resolvable `@key`s, that's only the fields in all of them.
   - Any other field counts as the type's `maxAge`. One that returns an object, interface or union counts as in steps 2 and 3 as well.
   - When that leaves nothing, as in `{ __typename id }`, the entity counts as the type's `maxAge`.

   A type with no `maxAge` counts as `0` under `missing_max_age: zero`, even with `inheritMaxAge`, since nothing sits above it in the fetch, and as no limit under `unlimited`. `PRIVATE` on the type covers all its fields. Each type is decided on its own: one type at `0` doesn't stop other types in the same fetch from being cached. When a fetch has several `_entities` fields under aliases, each alias is decided on its own too, by what it selects.

So the `maxAge` of a field returning an object, interface or union is the first of these: the field's own, its return type's own, and for an interface or union the lowest of its types.

And a type's `maxAge` covers any field that returns the type without its own, and, in entity fetches, the type's fields without their own. In a root fetch a field can't raise the lifetime of what's above it: `{ users { name } }` holds the list as well as the names, and only `users` can say how long the list stays fresh (5.2).

What a router can't read, or doesn't know in that subgraph, counts as `maxAge: 0`.

Example of the `@requires` rule: subgraph B has `Product.shippingEstimate @requires(fields: "dimensions { weight }")`, and `dimensions` lives in subgraph A with no hint. A query that asks for `shippingEstimate` makes the planner fetch `Product { dimensions { weight } }` from A. Under `zero` that fetch isn't cached, even though the client didn't ask for `dimensions`. `inheritMaxAge: true` on `dimensions` lets it take `Product`'s lifetime.

### 3.4 Who gets it

A request **has credentials** when the subgraph request carries `Authorization`, `Proxy-Authorization` or `Cookie`, or forwarded JWT claims.

1. **`PRIVATE` always wins.** The data is private when any field the fetch selects, or the type it returns (3.3, step 2), says `PRIVATE`. A `PUBLIC` elsewhere doesn't undo it.
2. **The header's `private`** makes it private too, whatever the hints say.
3. **Without credentials**, the rest is shared.
4. **With credentials**, it's shared when the header allows it, with `public`, `s-maxage` or `must-revalidate`, or when every hint the fetch reads says `PUBLIC`. It's private otherwise:
   - when a hint has no `scope`. `missing_scope: public` counts it as `PUBLIC` instead (4).
   - when a root field or an entity type has no hint at all, on it or its return type, or a type behind an interface or union has none next to others that do. `missing_scope` doesn't change that: nobody said anything about that data.

   Any other field without a hint is as shared as the field above it.

With credentials, and no `Cache-Control` from the subgraph:

| Hint | `missing_scope: private` (default) | `missing_scope: public` |
| --- | --- | --- |
| `@cacheControl(maxAge: 60, scope: PUBLIC)` | shared | shared |
| `@cacheControl(maxAge: 60)` | private | shared |
| `@cacheControl(maxAge: 60, scope: PRIVATE)` | private | private |

### 3.5 What the hint does

- `0`: the data isn't cached.
- A `maxAge`: the data is cached for the lower of it and the subgraph's `Cache-Control` lifetime, both minus the response's `Age`. With no header lifetime, the `maxAge` alone is enough.
- No `maxAge`, only possible with `missing_max_age: unlimited`: the header decides alone.
- Private: the data is cached per user (the router's scope id), or not at all without one. Same as `Cache-Control: private`.
- The header can still refuse: `no-store`, `no-cache`, an error status, GraphQL errors, `Set-Cookie` and an unkeyed `Vary` refuse whatever the hint says.

### 3.6 The client's `Cache-Control`

The client response gets the lowest lifetime of everything in it, so a `0` anywhere makes it uncacheable. A hint only ever lowers the header's lifetime. It's private if any part was.

### 3.7 Agreement with servers that set their own header

Servers that turn `@cacheControl` into a `Cache-Control` header follow the rules in 3.3 with `missing_max_age: zero`, per response, including a field's `maxAge` winning over its type's. So for a subgraph that sends such a header, the hint and the header usually say the same thing, and taking the lower of them changes nothing. The router-side rules matter for subgraphs that write `@cacheControl` but don't send a header from it.

When there's a header, the lower lifetime of the two wins, and so does a `private` in either, so the router is never looser than the server. It can be stricter:

- `PRIVATE` on a field's return type keeps the field private, even when the field says `PUBLIC`.
- An interface or union is private when any type it can be is, and a field selected on it counts for all of those types, not only the one that came back.
- A hint without a `scope` isn't shared between requests with credentials, unless the header allows it or `missing_scope` is `public`. Apollo Server reads a missing `scope` as `PUBLIC`.

Without a header, two rules are looser:

- An interface or union without its own `maxAge` gets the lowest of its types, where Apollo Server counts it as `0`.
- In an entity fetch, a field's `maxAge` can be longer than its type's, where Apollo Server takes the lowest.

## 4. Router configuration

```yaml
response_cache:
  enabled: true
  subgraphs:
    all:
      cache_control:
        missing_max_age: zero   # default
        missing_scope: private  # default
    products:
      cache_control:
        missing_max_age: unlimited
```

| Option | Values | Default |
| --- | --- | --- |
| `missing_max_age` | `zero`: a root field, a field returning an object, interface or union, or an entity type with no `maxAge` counts as `0` (3.3, steps 3 and 6). `unlimited`: a missing `maxAge` adds no limit, the field above or the header decides. | `zero` |
| `missing_scope` | `private`: a hint without a `scope` is private when the request has credentials, unless the header allows sharing (3.4). `public`: it's the same as `scope: PUBLIC`. Only for subgraphs that mark all user data `PRIVATE`. | `private` |

They only apply to subgraphs that use the spec (3.2).

## 5. Examples

All with `missing_max_age: zero`, unless a table says otherwise, and no `Cache-Control` header. A fetch that starts with `{` is a root fetch, one that starts with a type is an entity fetch. Lifetimes are in seconds, and `0` means not cached. "Private" is what a `PRIVATE` hint makes it. Requests with credentials have more rules (3.4).

Hive Router's tests check every row of 5.2 to 5.5, from a copy in `bin/router/src/response_cache/cache_control_examples.md`. Change both together.

### 5.1 Missing `maxAge`

Hints, all in one subgraph that uses the spec:

```graphql
type Query {
  products: [Product] @cacheControl(maxAge: 60)
  storeHours: StoreHours @cacheControl(maxAge: 3600)
  version: String
}

type Product @key(fields: "upc") @cacheControl(maxAge: 30) {
  upc: String!
  name: String
  price: Int @cacheControl(maxAge: 10)
  seller: Seller
  reviews: [Review] @cacheControl(inheritMaxAge: true)
}

type Seller @key(fields: "id") { id: ID! name: String }
type Review { body: String }
type StoreHours { openingTimes: [OpeningTime] holidays: Holidays }
type OpeningTime { day: String }
type Holidays @cacheControl(inheritMaxAge: true) { dates: [String] }
```

| Fetch | `zero` (default) | `unlimited` |
| --- | --- | --- |
| `{ products { upc name } }` | 60 | 60 |
| `{ products { upc price } }` | 10 | 10 |
| `{ products { seller { name } } }` | 0 | 60 |
| `{ products { reviews { body } } }` | 60 | 60 |
| `{ version }` | 0 | header |
| `{ storeHours { openingTimes { day } } }` | 0 | 3600 |
| `{ storeHours { holidays { dates } } }` | 3600 | 3600 |
| `_entities` with `Product { name }` and `Seller { name }` | Product 30, Seller 0 | Product 30, Seller: header |

`products` is 60, not `Product`'s 30: the field's `maxAge` wins over its type's (3.3, step 2). In `_entities` there's no field above, so `Product`'s own 30 applies. Under `zero`, `Seller` is `0` in the last row: an entity has nothing above it to inherit from. Under `unlimited`, the header decides.

### 5.2 Root fields and lists

In a root fetch, the root field decides how long a list or object lives, and what's selected under it can only lower that. The size and order of a list are data too: if `{ users { name } }` took `name`'s 3600, a new user could be missing from it for an hour.

```graphql
type Query {
  me: User
  users: [User]
  recentUsers: [User] @cacheControl(maxAge: 30)
  topUsers: [User] @cacheControl(maxAge: 600)
  teams: [Team]
  userCount: Int
  signups: Int @cacheControl(maxAge: 20)
}

type User @key(fields: "id") @cacheControl(maxAge: 60) {
  id: ID!
  name: String @cacheControl(maxAge: 3600)
  bio: String
  status: String @cacheControl(maxAge: 5)
  email: String @cacheControl(scope: PRIVATE)
  bestFriend: User
  friends: [User] @cacheControl(maxAge: 10)
  address: Address @cacheControl(inheritMaxAge: true)
  team: Team
}

type Address {
  city: String
}

type Team {
  name: String
  slogan: String @cacheControl(maxAge: 300)
}
```

The root field has no hint, so its return type's counts:

| Root fetch | Lifetime |
| --- | --- |
| `{ users { __typename } }` | 60: counting them is reading the list |
| `{ users { id } }` | 60 |
| `{ users { bio } }` | 60 |
| `{ users { name } }` | 60: a field can't raise it |
| `{ users { status } }` | 5: a field can lower it |
| `{ users { name status } }` | 5 |
| `{ users { email } }` | 60, private |
| `{ me { name } }` | 60: a single object is the same as a list |
| `{ teams { __typename } }` | 0: neither `teams` nor `Team` has a `maxAge` |
| `{ teams { slogan } }` | 0 |

The root field has its own, which replaces the type's:

| Root fetch | Lifetime |
| --- | --- |
| `{ recentUsers { __typename } }` | 30 |
| `{ recentUsers { name } }` | 30 |
| `{ recentUsers { status } }` | 5 |
| `{ topUsers { __typename } }` | 600 |
| `{ topUsers { bio } }` | 600: `User`'s 60 doesn't count here |
| `{ topUsers { status } }` | 5 |

Objects and lists under it:

| Root fetch | Lifetime |
| --- | --- |
| `{ topUsers { bestFriend { name } } }` | 60: `bestFriend` has no hint, so it's `User`'s |
| `{ topUsers { friends { __typename } } }` | 10 |
| `{ topUsers { friends { status } } }` | 5 |
| `{ topUsers { address { city } } }` | 600: inherited from `topUsers` |
| `{ users { address { city } } }` | 60 |
| `{ topUsers { team { name } } }` | 0: neither `team` nor `Team` has a `maxAge` |
| `{ topUsers { team { slogan } } }` | 0 |

Scalars, several root fields, aliases and fragments:

| Root fetch | Lifetime |
| --- | --- |
| `{ signups }` | 20 |
| `{ userCount }` | 0: a root field without a `maxAge` |
| `{ topUsers { name } signups }` | 20: one fetch is one entry, so the lowest wins |
| `{ topUsers { name } userCount }` | 0 |
| `{ a: topUsers { name } b: topUsers { status } }` | 5 |
| `{ topUsers { ... on User { status } } }` | 5 |
| `{ topUsers { ...F } } fragment F on User { status }` | 5 |

### 5.3 Entities

In an entity fetch there's no list, and the type's `maxAge` is the default for its fields (3.3, step 6). With the schema of 5.2:

| Entity fetch | Lifetime |
| --- | --- |
| `User { name }` | 3600 |
| `User { id name }` | 3600: the key doesn't count |
| `User { __typename id }` | 60: nothing else is left |
| `User { bio }` | 60: a new field without a hint gets the default |
| `User { name bio }` | 60: they share one entry, so the lowest wins |
| `User { status }` | 5 |
| `User { name status }` | 5 |
| `User { name email }` | 60, private: `email` has a hint, but no `maxAge` |
| `User { name bestFriend { name } }` | 60 |
| `User { name friends { __typename } }` | 10 |
| `User { name address { city } }` | 60: inherited from `User` |
| `User { name team { slogan } }` | 0 |

Types without a `maxAge`, and with several keys:

```graphql
type Query {
  brand: Brand
}

type Brand @key(fields: "id") {
  id: ID!
  name: String @cacheControl(maxAge: 300)
  country: String
}

type Product @key(fields: "id") @key(fields: "upc") @cacheControl(maxAge: 60) {
  id: ID!
  upc: String!
  name: String @cacheControl(maxAge: 3600)
}
```

| Fetch | Lifetime |
| --- | --- |
| `{ brand { name } }` | 0: `brand` has no lifetime, whatever `name` says |
| `Brand { id name }` | 300 |
| `Brand { name country }` | 0: `country` has no default to take |
| `Brand { id }` | 0 |
| `Product { name }` | 3600 |
| `Product { id name }` | 60: the lookup may have been by `upc`, so `id` can be out of date |

### 5.4 Interfaces

```graphql
type Query {
  media: [Media]
  latest: [Media] @cacheControl(maxAge: 30)
  archive: [Media] @cacheControl(maxAge: 600)
  shelf: Shelf
}

type Shelf @cacheControl(maxAge: 600) {
  items: [Media]
}

interface Media {
  id: ID!
  title: String
  creator: Person
}

type Book implements Media @key(fields: "id") @cacheControl(maxAge: 300) {
  id: ID!
  title: String @cacheControl(maxAge: 3600)
  creator: Person
  pages: Int
}

type Movie implements Media @key(fields: "id") @cacheControl(maxAge: 60) {
  id: ID!
  title: String @cacheControl(maxAge: 10)
  creator: Person @cacheControl(maxAge: 40)
  runtime: Int @cacheControl(maxAge: 20)
}

type Person @key(fields: "id") @cacheControl(maxAge: 900) {
  id: ID!
  name: String
}
```

The root field has no hint, and neither does `Media`, so it's the lowest of `Book` and `Movie`:

| Root fetch | Lifetime |
| --- | --- |
| `{ media { __typename } }` | 60 |
| `{ media { id } }` | 60 |
| `{ media { title } }` | 10: the object can be a `Movie`, so `Movie.title` counts |
| `{ media { creator { name } } }` | 40: `Movie.creator` counts too |
| `{ media { ... on Book { title } } }` | 60: only `Book.title` counts, but movies are still in the list |
| `{ media { ... on Movie { title } } }` | 10 |
| `{ media { ... on Book { pages } ... on Movie { runtime } } }` | 20 |
| `{ media { title ... on Book { pages } } }` | 10 |
| `{ shelf { __typename } }` | 600 |
| `{ shelf { items { __typename } } }` | 60 |
| `{ shelf { items { title } } }` | 10 |

The root field has its own, which replaces that:

| Root fetch | Lifetime |
| --- | --- |
| `{ latest { __typename } }` | 30 |
| `{ latest { title } }` | 10 |
| `{ archive { __typename } }` | 600 |
| `{ archive { title } }` | 10 |
| `{ archive { ... on Book { title } } }` | 600 |
| `{ archive { ... on Movie { id } } }` | 600: `Movie`'s 60 doesn't count here |
| `{ archive { ... on Movie { runtime } } }` | 20 |
| `{ archive { ... on Book { creator { name } } } }` | 600: `Person`'s 900 can't raise it |
| `{ archive { ...F } } fragment F on Media { title }` | 10 |
| `{ archive { ... on Book { ...F } } } fragment F on Media { title }` | 600: inside `... on Book` it's only a `Book` |

Entity fetches go by the entity's own type, even when it's selected through the interface:

| Entity fetch | Lifetime |
| --- | --- |
| `Book { title }` | 3600 |
| `Media { title }` of a `Book` | 3600 |
| `Book { title pages }` | 300 |
| `Book { title creator { name } }` | 300 |
| `Movie { title }` | 10 |
| `Media { title }` of a `Movie` | 10 |
| `Media { id }` of a `Movie` | 60 |
| `Movie { runtime }` | 20 |

#### An interface with its own `maxAge`

It replaces the lowest of its types, and isn't passed down to them.

```graphql
type Query {
  media: [Media]
  latest: [Media] @cacheControl(maxAge: 30)
}

interface Media @cacheControl(maxAge: 120) {
  id: ID!
  title: String
}

type Book implements Media @key(fields: "id") @cacheControl(maxAge: 300) {
  id: ID!
  title: String
}

type Movie implements Media @key(fields: "id") @cacheControl(maxAge: 60) {
  id: ID!
  title: String @cacheControl(maxAge: 10)
}
```

| Fetch | Lifetime |
| --- | --- |
| `{ media { __typename } }` | 120, even though `Movie` says 60 |
| `{ media { ... on Movie { id } } }` | 120 |
| `{ media { title } }` | 10 |
| `{ latest { __typename } }` | 30 |
| `Media { id }` of a `Movie` | 60 |
| `Book { title }` | 300 |

#### A type without a `maxAge`

```graphql
type Query {
  media: [Media]
  latest: [Media] @cacheControl(maxAge: 30)
}

interface Media {
  id: ID!
  title: String
}

type Book implements Media @key(fields: "id") @cacheControl(maxAge: 300) {
  id: ID!
  title: String
}

type Movie implements Media @key(fields: "id") {
  id: ID!
  title: String
}
```

| Fetch | Lifetime |
| --- | --- |
| `{ media { __typename } }` | 0: `Movie` has none, so `Media` has none |
| `{ media { ... on Book { title } } }` | 0 |
| `{ latest { title } }` | 30: `latest` says how long |
| `Book { title }` | 300 |
| `Movie { title }` | 0 |

#### A type with `inheritMaxAge`

```graphql
type Query {
  media: [Media]
  latest: [Media] @cacheControl(maxAge: 30)
}

interface Media {
  id: ID!
  title: String
}

type Book implements Media @key(fields: "id") @cacheControl(maxAge: 300) {
  id: ID!
  title: String
}

type Movie implements Media @key(fields: "id") @cacheControl(inheritMaxAge: true) {
  id: ID!
  title: String
}
```

| Fetch | Lifetime |
| --- | --- |
| `{ media { title } }` | 300: `Movie` adds no limit |
| `{ latest { title } }` | 30 |
| `Movie { title }` | 0: an entity has nothing above it to inherit from |

#### Private types and fields

```graphql
type Query {
  media: [Media]
  latest: [Media] @cacheControl(maxAge: 30, scope: PUBLIC)
  books: [Book]
}

interface Media {
  id: ID!
  title: String
}

type Book implements Media @key(fields: "id") @cacheControl(maxAge: 300) {
  id: ID!
  title: String
  notes: String @cacheControl(scope: PRIVATE)
}

type Movie implements Media @key(fields: "id") @cacheControl(maxAge: 60, scope: PRIVATE) {
  id: ID!
  title: String
}
```

| Fetch | Lifetime |
| --- | --- |
| `{ media { __typename } }` | 60, private: it can hold a `Movie` |
| `{ media { ... on Book { title } } }` | 60, private |
| `{ latest { title } }` | 30, private: `PUBLIC` doesn't undo `PRIVATE` |
| `{ books { title } }` | 300 |
| `{ books { notes } }` | 300, private: only when `notes` is selected |
| `Media { title }` of a `Book` | 300 |
| `Book { notes }` | 300, private |
| `Movie { title }` | 60, private |

### 5.5 Unions

A union works like an interface without a hint. It has no fields, so everything but `__typename` is selected through a fragment.

```graphql
type Query {
  search: [SearchResult]
  suggestions: [SearchResult] @cacheControl(maxAge: 30)
  bestMatch: SearchResult @cacheControl(maxAge: 600)
}

union SearchResult = Book | Movie

interface Titled {
  title: String
}

type Book implements Titled @key(fields: "id") @cacheControl(maxAge: 300) {
  id: ID!
  title: String @cacheControl(maxAge: 3600)
  pages: Int
}

type Movie implements Titled @key(fields: "id") @cacheControl(maxAge: 60) {
  id: ID!
  title: String @cacheControl(maxAge: 10)
}
```

| Fetch | Lifetime |
| --- | --- |
| `{ search { __typename } }` | 60, the lowest of the members |
| `{ search { ... on Book { title } } }` | 60: movies are in the list too, as empty objects |
| `{ search { ... on Movie { title } } }` | 10 |
| `{ search { ... on Book { title } ... on Movie { id } } }` | 60 |
| `{ search { ... on Titled { title } } }` | 10: it can be either |
| `{ suggestions { __typename } }` | 30 |
| `{ suggestions { ... on Movie { title } } }` | 10 |
| `{ bestMatch { __typename } }` | 600 |
| `{ bestMatch { ... on Book { title pages } } }` | 600 |
| `{ bestMatch { ... on Movie { title } } }` | 10 |
| `Book { title }` | 3600 |
| `Movie { title }` | 10 |

#### A member without a `maxAge`, and a private one

```graphql
type Query {
  search: [SearchResult]
  suggestions: [SearchResult] @cacheControl(maxAge: 30)
}

union SearchResult = Book | Movie | Note

type Book @key(fields: "id") @cacheControl(maxAge: 300) {
  id: ID!
}

type Movie @key(fields: "id") {
  id: ID!
}

type Note @key(fields: "id") @cacheControl(maxAge: 60, scope: PRIVATE) {
  id: ID!
}
```

| Fetch | Lifetime |
| --- | --- |
| `{ search { ... on Book { id } } }` | 0, private: `Movie` has no `maxAge`, and it can hold a `Note` |
| `{ suggestions { ... on Book { id } } }` | 30, private |
| `Book { id }` | 300 |

### 5.6 Hints per subgraph

With the 2.3 supergraph, as entity fetches:

| Fetch | Lifetime |
| --- | --- |
| `User { name }` from A | 30 |
| `User { name }` from B | 30 |
| `User { email }` from A | 30, private |
| `User { friends { id } }` from B | 30: `User` says 30 in B, so `friends`' `inheritMaxAge` doesn't count (3.3, step 2) |
| `User { plan { tier } }` from C | 0: `plan` returns `Plan`, which says nothing in C |
| `User { id }` from C | 60, private |
