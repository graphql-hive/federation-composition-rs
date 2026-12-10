# hive-federation-composition-wasm

WebAssembly bindings of [federation-composition](../federation-composition), wrapped by [`packages/federation-composition-wasm/index.js`](../../packages/federation-composition-wasm/index.js) as the npm package `@graphql-hive/federation-composition-wasm`. Its API is the one of the Node-API addon ([`crates/federation-composition-napi`](../federation-composition-napi), [`packages/federation-composition-napi`](../../packages/federation-composition-napi)): `composeServices` and `composeServicesWithContracts`, with each subgraph's SDL as a string in and the supergraph and public SDL out, plus `setMemoryLimit` and `memoryUsage` to cap and read the WebAssembly memory. See [packages/federation-composition-wasm/README.md](../../packages/federation-composition-wasm/README.md).

## Credits

Based on `@theguild/federation-composition` by [The Guild](https://the-guild.dev), under its MIT license. See [LICENSE](LICENSE).
