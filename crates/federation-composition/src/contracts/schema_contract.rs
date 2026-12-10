//! Port of `src/contracts/schema-contract.ts`.

use super::add_inaccessible_to_unreachable_types::add_inaccessible_to_unreachable_types;
use super::supergraph_state_contract::create_supergraph_state_contract_filter;
use super::tag_extraction::{apply_tag_filter_on_subgraphs, SchemaContractFilter};
use crate::compose::{compose_services, create_supergraph, CompositionFailure, CompositionResult, CompositionSuccess};
use crate::subgraph::validation::validate_subgraph::InternalOptions;
use crate::supergraph::validation::validate_supergraph::validate_inaccessible_usage;
use crate::types::{ParsedService, SubgraphSource};
use crate::utils::js::JsResult;
use crate::utils::link::extract_link_implementations;
use crate::validate::{validate_to_state, ValidatedSupergraph};

/// The `options` of `composeSchemaContract`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ComposeSchemaContractOptions {
    /// `skipSatisfiability`: skip the satisfiability check, the most expensive part of
    /// composition.
    ///
    /// Only set it when the same services already composed successfully without a contract. A
    /// contract only adds `@inaccessible`, and satisfiability ignores inaccessible fields in the
    /// paths it requires while still using them to resolve those paths, so a contract of a
    /// satisfiable graph is satisfiable too.
    pub skip_satisfiability: bool,
}

/// `composeSchemaContract(services, tagFilter, removeUnreachableTypes = true, options?)`:
/// composes a federation schema contract using a tag filter.
pub fn compose_schema_contract(
    services: Vec<ParsedService>,
    tag_filter: &SchemaContractFilter,
    remove_unreachable_types: bool,
    options: Option<&ComposeSchemaContractOptions>,
) -> JsResult<CompositionResult> {
    let filtered_subgraphs = apply_tag_filter_on_subgraphs(&services, tag_filter)?;
    drop(services);
    let internal = options
        .is_some_and(|options| options.skip_satisfiability)
        .then(|| InternalOptions {
            disable_validation_rules: Some(vec!["SatisfiabilityRule".to_string()]),
        });
    let composition_result = compose_services(filtered_subgraphs, internal.as_ref())?;

    // `!compositionResult.errors && compositionResult.supergraphDocumentNode && removeUnreachableTypes`
    if let CompositionResult::Success(success) = &composition_result {
        if remove_unreachable_types {
            return Ok(CompositionResult::Success(remove_unreachable(success)?));
        }
    }

    Ok(composition_result)
}

/// `addInaccessibleToUnreachableTypes(resolveImportName, compositionResult)`, with the names the
/// supergraph resolves.
fn remove_unreachable(success: &CompositionSuccess) -> JsResult<CompositionSuccess> {
    // PERF: the schema definitions, not `supergraphDocumentNode`: the `@link`s are only there, and
    // parsing the whole supergraph would cache its document in `success`.
    let link_implementations = extract_link_implementations(&success.schema_definitions())?;
    let resolve_import_name = |identity: &str, name: &str| link_implementations.resolve_import_name(identity, name);
    add_inaccessible_to_unreachable_types(&resolve_import_name, success)
}

/// `SchemaContract`: a contract of [`compose_services_with_contracts`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SchemaContract {
    /// The filter of tag names to include and/or exclude.
    pub filter: SchemaContractFilter,
    /// Whether types that are not referenced by the schema contracts public schema should be
    /// annotated with `@inaccessible`. Defaults to `true`.
    pub remove_unreachable_types: Option<bool>,
}

/// The result of [`compose_services_with_contracts`]: `{ supergraph, contracts }`.
#[derive(Debug)]
pub struct ComposedWithContracts {
    /// The composition of the services.
    pub supergraph: CompositionResult,
    /// The composition of each contract, in the order of the contracts.
    pub contracts: Vec<CompositionResult>,
}

/// `composeServicesWithContracts(services, contracts)`: composes a federation schema and its
/// schema contracts.
///
/// The result is the same as `composeServices` followed by `composeSchemaContract` for each
/// contract, but a contract is derived from the composed supergraph instead of composing all the
/// subgraphs again. A contract only adds `@inaccessible`, so the only checks it needs are the
/// ones about `@inaccessible`.
/// NOTE(port): the TS documents of the contracts share the definitions that print the same as
/// the supergraph's (`createDefinitionSharing`), to save memory; a success here is its SDL, so
/// there is nothing to share, and the output is the same.
pub fn compose_services_with_contracts(
    services: &[ParsedService],
    contracts: &[SchemaContract],
) -> JsResult<ComposedWithContracts> {
    // Equal names share one allocation across the subgraphs, the states and the supergraph.
    let _scope = crate::graphql_core::InternScope::enter();
    // `validateAndKeepState(services)`.
    let validated = validate_to_state(services.iter().cloned().map(SubgraphSource::from).collect(), None)?;

    let ValidatedSupergraph {
        mut state,
        federation_version,
    } = match validated {
        Ok(validated) => validated,
        Err(errors) => {
            // There is no composed supergraph to derive the contracts from, so compose each of
            // them in full.
            return Ok(ComposedWithContracts {
                supergraph: CompositionResult::Failure(CompositionFailure { errors }),
                contracts: contracts
                    .iter()
                    .map(|contract| {
                        compose_schema_contract(
                            services.to_vec(),
                            &contract.filter,
                            contract.remove_unreachable_types.unwrap_or(true),
                            None,
                        )
                    })
                    .collect::<JsResult<_>>()?,
            });
        }
    };

    let supergraph = CompositionResult::Success(create_supergraph(&mut state, federation_version)?);
    let filter = create_supergraph_state_contract_filter(services, state.get_supergraph_state())?;

    let mut results = Vec::with_capacity(contracts.len());
    for contract in contracts {
        let filtered = filter.apply(state.get_supergraph_state_mut(), &contract.filter);

        let result = (|| -> JsResult<CompositionResult> {
            // A subgraph that fails validation stops the composition before the supergraph is
            // validated.
            if !filtered.errors.is_empty() {
                return Ok(CompositionResult::Failure(CompositionFailure {
                    errors: filtered.errors.clone(),
                }));
            }

            let supergraph_state = state.get_supergraph_state();
            let errors = validate_inaccessible_usage(supergraph_state.subgraphs.clone(), supergraph_state)?;

            if !errors.is_empty() {
                return Ok(CompositionResult::Failure(CompositionFailure { errors }));
            }

            let composition_result = create_supergraph(&mut state, federation_version)?;

            if contract.remove_unreachable_types == Some(false) {
                return Ok(CompositionResult::Success(composition_result));
            }

            Ok(CompositionResult::Success(remove_unreachable(&composition_result)?))
        })();

        // `finally { filtered.restore() }`.
        filtered.restore(state.get_supergraph_state_mut());
        results.push(result?);
    }

    Ok(ComposedWithContracts {
        supergraph,
        contracts: results,
    })
}
