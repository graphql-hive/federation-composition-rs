---
default: minor
---

# `tags` of a composed supergraph

A successful composition now has `tags`: the distinct `@tag(name:)` values of the supergraph, sorted. These are the tags a contract can include or exclude, so they no longer have to be found by parsing `supergraphSdl`. They are collected while the supergraph is printed, which keeps only one string per distinct tag in memory.

In Rust it is `CompositionSuccess::tags()`. A contract's supergraph has no tags, as its tag filter replaces every `@tag`.
