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

/** `supergraphSdl` on success, `errors` on failure. */
export interface CompositionResult {
  supergraphSdl?: string | null;
  errors?: CompositionError[] | null;
}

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
