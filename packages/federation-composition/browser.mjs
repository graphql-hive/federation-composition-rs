// The browser entry (the "browser" condition of package.json "exports"): browsers cannot load the
// Node-API addon, so this is the WebAssembly build, with the same API.
export {
  composeServices,
  composeServicesWithContracts,
} from "@graphql-hive/federation-composition-wasm";

export const backend = "wasm";
