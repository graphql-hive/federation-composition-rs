---
default: minor
---

# Compose Apollo Connectors v0.1 to v0.4

Subgraphs can use `@source` and `@connect` to resolve fields from an HTTP API. For example:

```graphql
extend schema
  @link(url: "https://specs.apollo.dev/federation/v2.13")
  @link(url: "https://specs.apollo.dev/connect/v0.4", import: ["@connect", "@source"])
  @source(name: "store", http: { baseURL: "https://store.example.com" })

type Query {
  price(id: ID!): Int
    @connect(source: "store", http: { GET: "/products/{$args.id}" }, selection: "$.price")
}
```

Connect v0.1, v0.2, v0.3 and v0.4 require at least federation v2.10, v2.11, v2.12 and v2.13, respectively. Composition validates the connectors and checks that Hive Router can plan queries against them. It rejects declarations that Hive Router cannot load, even when Rover accepts them, including URL paths with dot segments, reserved transport headers, nonpositive batch sizes and unknown sources on requestless connectors. The supergraph carries the connector directives for execution; the public schema exposes only the API.

The new public `connectors` module provides the connector models, validation, expansion and JSONSelection parsing used by composition and Hive Router.
