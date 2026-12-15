# Connector fixtures

The subdirectories are copied from [graphql-hive/router at 98e5870](https://github.com/graphql-hive/router/tree/98e5870583316dbe085d00cbd9d2721d99e25ccc/bin/router/src/query_planner/tests/fixtures/connectors). Each `supergraph.graphql` is the original Rover 2.14.1 output for its `supergraph.yaml`.

- `inventory`, `library`, `nodes`, `override` and `runtime` use no federation v2.14 features. Only their subgraph federation links were lowered to v2.13, the highest supported version here.
- `nested-key` intentionally links federation v2.10 with connect v0.2. Rover upgrades this silently. We reject it and compare the `nested-key-v2.11` copy, whose only change is the federation link, against the same output.
- `reports` is omitted because it uses `@cacheTag`.

The standalone `posts.graphql` and `users.graphql` are this repository's own fixtures.
