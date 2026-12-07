export {
  composeServices,
  composeServicesWithContracts,
} from "@graphql-hive/federation-composition-napi";
export type * from "@graphql-hive/federation-composition-napi";

/**
 * The implementation in use: `"napi"`, the native addon, where it has a binary for this platform,
 * else `"wasm"`, the WebAssembly build (always in browsers). `FEDERATION_COMPOSITION_BACKEND=napi|wasm`
 * forces one in Node.js.
 */
export declare const backend: "napi" | "wasm";
