/** A subgraph: its name, optional URL and SDL. */
export interface Service {
  name: string;
  url?: string | null;
  sdl: string;
}

/** A composition error: the message and `extensions.code` of upstream's `GraphQLError`. */
export interface CompositionError {
  message: string;
  code?: string | null;
}

/**
 * Frees the WebAssembly memory of a result now. Without it, the memory is freed only when a GC
 * collects the result, and V8 does not count WebAssembly memory towards scheduling one (which
 * then never shrinks), so call it once done with a result (or declare the result with `using`).
 */
export interface Disposable {
  /** Idempotent. */
  dispose(): void;
  [Symbol.dispose](): void;
}

/**
 * A successful contract composition: upstream's `CompositionSuccess`, as SDL. Both SDLs are read
 * when first read, as upstream, and kept. `publicSdl`, the public schema (the supergraph without
 * the federation machinery and the `@inaccessible` elements), throws then where upstream throws.
 *
 * After `dispose()`, the SDLs read before stay readable; reading one not read before throws.
 */
export interface ContractCompositionSuccess extends Disposable {
  readonly supergraphSdl: string;
  readonly publicSdl: string;
  errors?: undefined;
}

/**
 * A successful composition of the supergraph: a {@link ContractCompositionSuccess} plus its
 * `tags`. As the SDLs, `tags` is read when first read and kept.
 */
export interface CompositionSuccess extends ContractCompositionSuccess {
  /**
   * The distinct `@tag(name:)` values of the supergraph, sorted: the tags a contract's filter can
   * include or exclude. Collected while composing, so the SDL needs no parsing for them. Not in
   * upstream.
   */
  readonly tags: string[];
}

/** A failed composition: upstream's `CompositionFailure`. `dispose()` does nothing. */
export interface CompositionFailure extends Disposable {
  supergraphSdl?: undefined;
  publicSdl?: undefined;
  tags?: undefined;
  errors: CompositionError[];
}

export type CompositionResult = CompositionSuccess | CompositionFailure;

/** A contract's composition: without `tags`, as its tag filter replaced every `@tag`. */
export type ContractCompositionResult =
  | ContractCompositionSuccess
  | CompositionFailure;

/** Upstream's `__internal` argument of `composeServices` (upstream's test suite only). */
export interface InternalOptions {
  disableValidationRules?: string[] | null;
}

/**
 * Parses each subgraph's SDL and composes them: `composeServices` of
 * `@theguild/federation-composition`, with SDL strings instead of `DocumentNode`s.
 *
 * Throws where upstream throws, and for SDL that does not parse.
 */
export declare function composeServices(
  services: Service[],
  internal?: InternalOptions | null,
): CompositionResult;

/** The tag filter of a contract: upstream's `{ include, exclude }` sets, as arrays. */
export interface ContractFilter {
  include: string[];
  exclude: string[];
}

/** A schema contract: upstream's `{ filter, removeUnreachableTypes? }`. */
export interface SchemaContract {
  filter: ContractFilter;
  /**
   * Whether types the contract's public schema cannot reach become `@inaccessible`.
   * `true` when omitted, as upstream.
   */
  removeUnreachableTypes?: boolean | null;
}

/**
 * The supergraph's composition and each contract's, in the order of the contracts.
 * `dispose()` disposes the supergraph's and every contract's.
 */
export interface CompositionWithContractsResult extends Disposable {
  supergraph: CompositionResult;
  contracts: ContractCompositionResult[];
}

/**
 * Parses each subgraph's SDL and composes the supergraph and its schema contracts in one go:
 * `composeServicesWithContracts` of `@theguild/federation-composition`, with SDL strings.
 * The results are the same as `composeServices` and then a `composeSchemaContract` per
 * contract, but each contract is derived from the composed supergraph instead of composing
 * every subgraph again.
 *
 * Throws where upstream throws, and for SDL that does not parse.
 */
export declare function composeServicesWithContracts(
  services: Service[],
  contracts: SchemaContract[],
): CompositionWithContractsResult;

/**
 * Limits the WebAssembly memory to `bytes` (whole 64 KiB pages), or removes the limit (`null`).
 * In Node.js it also applies to the instances loaded after a trap.
 *
 * A call that needs more memory throws an `Error` with `code: "ERR_WASM_MEMORY_LIMIT"`: the
 * failed allocation traps the instance, so as after a panic, Node.js loads a fresh instance for
 * the next call and the browser throws until the page is reloaded. Memory already grown is kept,
 * as WebAssembly memory never shrinks.
 */
export declare function setMemoryLimit(bytes: number | null): void;

/** The size of the WebAssembly memory in bytes: the most it held, as it never shrinks. */
export declare function memoryUsage(): number;
