// Shim of src/contracts/schema-contract.ts.
import { type DefinitionNode, type DocumentNode, print } from "graphql";
import {
  type CompositionOut,
  type CompositionResult,
  createCompositionSuccessReadCacheContainer,
  fromCompositionOut,
} from "../compose.js";
import { call, servicesToJSON } from "../runtime.js";
import type { ServiceDefinition } from "../types.js";
import { filterToJSON, type SchemaContractFilter } from "./tag-extraction.js";

/** Compose a federation schema contract using a filter. */
export function composeSchemaContract(
  services: ServiceDefinition[],
  tagFilter: SchemaContractFilter,
  /** Whether types that are not referenced by the schema contracts public schema should be annotated with `@inaccessible`. */
  removeUnreachableTypes = true,
  options?: {
    /**
     * Skip the satisfiability check, the most expensive part of composition.
     *
     * Only set it when the same services already composed successfully without a contract.
     */
    skipSatisfiability?: boolean;
  },
) {
  return fromCompositionOut(
    call(
      "compose_schema_contract",
      servicesToJSON(services),
      filterToJSON(tagFilter),
      Boolean(removeUnreachableTypes),
      Boolean(options?.skipSatisfiability),
    ),
  );
}

export type SchemaContract = {
  /** The filter of tag names to include and/or exclude. */
  filter: SchemaContractFilter;
  /** Whether types that are not referenced by the schema contracts public schema should be annotated with `@inaccessible`. Defaults to `true`. */
  removeUnreachableTypes?: boolean;
};

/**
 * Compose a federation schema and its schema contracts.
 *
 * The result is the same as `composeServices` followed by `composeSchemaContract` for each contract,
 * but a contract is derived from the composed supergraph instead of composing all the subgraphs again.
 */
export function composeServicesWithContracts(
  services: ServiceDefinition[],
  contracts: SchemaContract[],
): {
  supergraph: CompositionResult;
  contracts: CompositionResult[];
} {
  const [supergraphOut, ...contractOuts] = call(
    "compose_services_with_contracts",
    servicesToJSON(services),
    JSON.stringify(
      contracts.map((contract) => ({
        include: Array.from(contract.filter.include),
        exclude: Array.from(contract.filter.exclude),
        removeUnreachableTypes: contract.removeUnreachableTypes,
      })),
    ),
  ) as CompositionOut[];

  const supergraph = fromCompositionOut(supergraphOut);
  const shareDefinitions = supergraph.errors
    ? null
    : createDefinitionSharing(supergraph.supergraphDocumentNode);

  return {
    supergraph,
    contracts: contractOuts.map((out) => {
      const contract = fromCompositionOut(out);
      return shareDefinitions && !contract.errors
        ? createCompositionSuccessReadCacheContainer(
            shareDefinitions(contract.supergraphDocumentNode),
          )
        : contract;
    }),
  };
}

/**
 * A contract changes only a few definitions of the supergraph,
 * so its document reuses the definitions of the supergraph's document that print the same,
 * instead of keeping a copy of each of them for every contract.
 */
function createDefinitionSharing(supergraphDocument: DocumentNode) {
  let printedDefinitions: Map<
    string,
    { node: DefinitionNode; printed: string }
  > | null = null;

  return function shareDefinitions(document: DocumentNode): DocumentNode {
    if (!printedDefinitions) {
      printedDefinitions = new Map();
      for (const node of supergraphDocument.definitions) {
        printedDefinitions.set(definitionKey(node), {
          node,
          printed: print(node),
        });
      }
    }

    const definitions = printedDefinitions;

    return {
      ...document,
      definitions: document.definitions.map((node) => {
        const existing = definitions.get(definitionKey(node));
        return existing && existing.printed === print(node)
          ? existing.node
          : node;
      }),
    };
  };
}

function definitionKey(node: DefinitionNode) {
  return "name" in node && node.name
    ? `${node.kind}:${node.name.value}`
    : node.kind;
}
