//! Port of `src/validate.ts`.

use crate::graphql_core::Atom;
use std::rc::Rc;

use crate::graphql_core::{Definition, Document, GraphQLError};
use crate::utils::collections::{IndexMap, IndexSet};

use crate::graphql::helpers::move_schema_and_directive_definitions_to_top;
use crate::specifications::federation::{detect_federation_version, DetectedFederation, FederationVersion};
use crate::specifications::link::Link;
use crate::subgraph::state::{
    clean_subgraph_state_from_federation_spec, clean_subgraph_state_from_link_spec, create_subgraph_state_builder,
    GraphIndex, GraphInput, SubgraphStateBuilder,
};
use crate::subgraph::validation::validate_subgraph::{
    validate_subgraph as internal_validate_subgraph, validate_subgraph_core, ExtractedLinks, InternalOptions,
    SubgraphCoreInput, SubgraphInput,
};
use crate::supergraph::state::{create_supergraph_state_builder, SubgraphStates, SupergraphSpecs};
use crate::supergraph::validation::validate_supergraph::validate_supergraph;
use crate::utils::js::{locale_compare, JsError, JsResult};

/// The `subgraph` input of `validateSubgraph`/`validate`: `{ name, url?, typeDefs }`.
pub use crate::types::ParsedService as SubgraphInputDefinition;
use crate::types::{SubgraphSource, TypeDefs};

/// `numberAtStartRegex = /^\d/`.
fn starts_with_number(value: &str) -> bool {
    value.as_bytes().first().is_some_and(u8::is_ascii_digit)
}

/// An entry of `buildGraphList`'s `graphs`: `{ id, name, typeDefs, url? }`, with in
/// `type_defs` what the first pass over the subgraphs found (see [`validate_subgraphs`]).
#[derive(Clone, Debug, PartialEq)]
pub struct GraphListEntry<T> {
    pub id: String,
    pub name: String,
    pub type_defs: T,
    pub url: Option<String>,
}

/// The result of `buildGraphList`: `{ success: true, graphs }` or `{ success: false, errors }`.
#[derive(Clone, Debug, PartialEq)]
pub enum GraphList<T> {
    Success { graphs: Vec<GraphListEntry<T>> },
    Failure { errors: Vec<GraphQLError> },
}

/// `buildGraphList(subgraphs)`: assigns ids and sorts by id (`localeCompare`). Throws
/// `A subgraph named X already exists`. `subgraphs` are `(name, url, typeDefs)`.
fn build_graph_list<T>(subgraphs: Vec<(String, Option<String>, T)>) -> JsResult<GraphList<T>> {
    let errors: Vec<GraphQLError> = Vec::new();

    let mut graphs: Vec<GraphListEntry<T>> = Vec::new();

    // Set of visited names
    let mut names: IndexSet<Atom> = IndexSet::default();
    // A map of created IDs and their count
    let mut id_counter: IndexMap<Atom, u64> = IndexMap::default();

    for (name, url, type_defs) in subgraphs {
        let name_starts_with_number = starts_with_number(&name);

        if names.contains(name.as_str()) {
            return Err(JsError::error(format!("A subgraph named {name} already exists")));
        }

        names.insert(name.clone().into());

        // We do kind of a workaround here to make sure constantCase does not ignore special characters
        // We replace all non-alphanumeric characters with `_` and then we strip everything that is not `_` or alphanumeric
        let mut proposed_id = constant_case(&replace_non_alphanumeric(&name));

        if name_starts_with_number {
            proposed_id = format!("_{proposed_id}_");
        }

        // Check if ID was already created
        if let Some(&count) = id_counter.get(proposed_id.as_str()) {
            // It was created only once so far
            if count == 1 {
                // Let's add a `_1` suffix
                let graph = graphs
                    .iter_mut()
                    .find(|g| g.id == proposed_id)
                    .expect("a graph with the counted id exists");
                graph.id.push_str("_1");
            }

            // Push a new graph with `_N` suffix
            graphs.push(GraphListEntry {
                name,
                id: format!("{}_{}", proposed_id, count + 1),
                url,
                type_defs,
            });

            // Increase the counter
            id_counter.insert(proposed_id.into(), count + 1);
        } else {
            // It's the first time the ID was used
            id_counter.insert(proposed_id.clone().into(), 1);
            graphs.push(GraphListEntry {
                name,
                id: proposed_id,
                url,
                type_defs,
            });
        }
    }

    if !errors.is_empty() {
        return Ok(GraphList::Failure { errors });
    }

    // @apollo/composition sorts services by name A->Z
    // We will sort them by ID to make sure the order is deterministic.
    // The sorting part is critical to some of the composition logic (e.g. descriptions on type definitions - first one wins)

    graphs.sort_by(|a, b| locale_compare(&a.id, &b.id));

    Ok(GraphList::Success { graphs })
}

/// `name.replace(/[^A-Z0-9]/gi, "_")`: every UTF-16 code unit that is not an ASCII letter or
/// digit becomes `_` (a character outside the BMP is two code units, so two `_`).
fn replace_non_alphanumeric(name: &str) -> String {
    let mut result = String::with_capacity(name.len());
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            result.push(c);
        } else {
            for _ in 0..c.len_utf16() {
                result.push('_');
            }
        }
    }
    result
}

/// The `constant-case` package's `constantCase(input, { stripRegexp: /[^A-Z0-9_]+/gi })`, as
/// `buildGraphList` calls it (after replacing `/[^A-Z0-9]/gi` with `_`).
/// NOTE(port): `no-case` 3.0.4: split with `/([a-z0-9])([A-Z])/g` then `/([A-Z])([A-Z][a-z])/g`
/// (`"$1\0$2"`), replace runs of `/[^A-Z0-9_]+/gi` with `\0`, trim `\0`, split on `\0`,
/// upper-case each part and join with `_`. All patterns are ASCII-only (no `u` flag).
fn constant_case(input: &str) -> String {
    let is_lower = |c: char| c.is_ascii_lowercase();
    let is_upper = |c: char| c.is_ascii_uppercase();

    // `/([a-z0-9])([A-Z])/g`
    let chars: Vec<char> = input.chars().collect();
    let mut step1: Vec<char> = Vec::with_capacity(chars.len());
    let mut i = 0;
    while i < chars.len() {
        if i + 1 < chars.len() && (is_lower(chars[i]) || chars[i].is_ascii_digit()) && is_upper(chars[i + 1]) {
            step1.push(chars[i]);
            step1.push('\0');
            step1.push(chars[i + 1]);
            i += 2;
        } else {
            step1.push(chars[i]);
            i += 1;
        }
    }

    // `/([A-Z])([A-Z][a-z])/g`
    let mut step2: Vec<char> = Vec::with_capacity(step1.len());
    let mut i = 0;
    while i < step1.len() {
        if i + 2 < step1.len() && is_upper(step1[i]) && is_upper(step1[i + 1]) && is_lower(step1[i + 2]) {
            step2.push(step1[i]);
            step2.push('\0');
            step2.push(step1[i + 1]);
            step2.push(step1[i + 2]);
            i += 3;
        } else {
            step2.push(step1[i]);
            i += 1;
        }
    }

    // `stripRegexp` `/[^A-Z0-9_]+/gi` -> `\0`
    let mut result = String::with_capacity(step2.len());
    let mut in_stripped_run = false;
    for c in step2 {
        if c.is_ascii_alphanumeric() || c == '_' {
            result.push(c);
            in_stripped_run = false;
        } else if !in_stripped_run {
            result.push('\0');
            in_stripped_run = true;
        }
    }

    // Trim the delimiter from around the output string, then transform each token.
    result
        .trim_matches('\0')
        .split('\0')
        .map(|token| token.to_ascii_uppercase())
        .collect::<Vec<_>>()
        .join("_")
}

/// The state both `validateSubgraph` and `validate` reach once every subgraph is validated.
struct ValidatedSubgraphs {
    subgraph_errors: Vec<GraphQLError>,
    detected_federation_spec: IndexMap<Atom, DetectedFederation>,
    subgraph_state_builders: IndexMap<Atom, SubgraphStateBuilder>,
    has_connect: bool,
}

/// What the first pass over a subgraph finds: its `@link`s and core errors, its federation
/// version, and the document if it was given parsed (SDL is parsed again by the second pass).
struct FirstPass<'a> {
    type_defs: TypeDefs<'a>,
    core: ExtractedLinks,
    detected: JsResult<DetectedFederation>,
}

/// The subgraph's document with the schema and directive definitions first, as
/// `buildGraphList` stores it: SDL parsed again, or the document given.
fn document(type_defs: TypeDefs<'_>) -> JsResult<Document> {
    Ok(move_schema_and_directive_definitions_to_top(match type_defs {
        TypeDefs::Sdl(sdl) => crate::graphql_core::parse(sdl).map_err(JsError::GraphQL)?,
        TypeDefs::OwnedSdl(sdl) => crate::graphql_core::parse(&sdl).map_err(JsError::GraphQL)?,
        TypeDefs::Document(document) => document,
    }))
}

/// The part shared by `validateSubgraph` and `validate`: build the graph list, validate the
/// cores, then each subgraph. `Ok(Err(errors))` is an early `errors` return.
///
/// PERF: SDL is parsed twice, and each document dropped right after its pass, so at most one
/// subgraph's document is in memory: the first pass runs the core validation and the version
/// detection (what the TS runs on every subgraph before validating any), the second builds and
/// validates each subgraph's state. The results and the errors, thrown or returned, are the
/// TS ones: a syntax error throws in input order before anything else can, the core errors and
/// the detection's throw are reported in graph order once every subgraph has been through the
/// first pass, and the state of one subgraph depends on no other's.
///
/// `merge` takes each subgraph's state builder as soon as the subgraph is validated, while no
/// subgraph has errors yet (the states of a run with errors are never used); the others stay in
/// `subgraph_state_builders`.
fn validate_subgraphs(
    subgraphs: Vec<SubgraphSource<'_>>,
    internal: Option<&InternalOptions>,
    merge: &mut dyn FnMut(SubgraphStateBuilder, bool) -> JsResult<()>,
) -> JsResult<Result<ValidatedSubgraphs, Vec<GraphQLError>>> {
    let mut first_pass = Vec::with_capacity(subgraphs.len());
    // connector expansion needs the local types again after ordinary merge validation
    let mut has_connect = false;
    for SubgraphSource { name, url, type_defs } in subgraphs {
        let (document, type_defs) = match type_defs {
            TypeDefs::Sdl(sdl) => (document(TypeDefs::Sdl(sdl))?, TypeDefs::Sdl(sdl)),
            TypeDefs::OwnedSdl(sdl) => (document(TypeDefs::Sdl(&sdl))?, TypeDefs::OwnedSdl(sdl)),
            TypeDefs::Document(d) => {
                let d = move_schema_and_directive_definitions_to_top(d);
                (d.clone(), TypeDefs::Document(d))
            }
        };
        let core = validate_subgraph_core(SubgraphCoreInput {
            name: &name,
            type_defs: &document,
        });
        has_connect |= core.has_connect;
        let detected = detect_federation_version(&document);
        drop(document);
        first_pass.push((
            name,
            url,
            FirstPass {
                type_defs,
                core,
                detected,
            },
        ));
    }

    let graphs = match build_graph_list(first_pass)? {
        GraphList::Failure { errors } => return Ok(Err(errors)),
        GraphList::Success { graphs } => graphs,
    };

    // Validate the basics of basics before checking subgraphs.
    let core_errors: Vec<GraphQLError> = graphs
        .iter()
        .flat_map(|graph| graph.type_defs.core.errors.clone().unwrap_or_default())
        .collect();

    // If core-level errors are detected, we skip validation of subgraphs.
    // We do it because if a core is invalid the subgraph is going to be invalid anyway.
    // By core, we mean the validation of `@link` and other fundamental logic of Federation v2
    if !core_errors.is_empty() {
        return Ok(Err(core_errors));
    }

    let mut detected_federation_spec: IndexMap<Atom, DetectedFederation> = IndexMap::default();
    let mut rest = Vec::with_capacity(graphs.len());
    for graph in graphs {
        let GraphListEntry {
            id,
            name,
            type_defs:
                FirstPass {
                    type_defs,
                    core,
                    detected,
                },
            url,
        } = graph;
        detected_federation_spec.insert(id.clone().into(), detected?);
        rest.push((id, name, url, type_defs, core.links.unwrap_or_default()));
    }

    // A graph's index is its position: graphs with equal ids share one builder (see below), so
    // the index is unique per id among the states composed.
    let builder_of = |index: usize, id: &str, name: &str, url: &Option<String>, document: &Document, links: &[Link]| {
        create_subgraph_state_builder(
            &GraphInput {
                id: id.to_string(),
                index: GraphIndex(index as u32),
                name: name.into(),
                url: url.clone(),
            },
            document,
            detected_federation_spec[id].version,
            links,
        )
    };

    let mut subgraph_state_builders: IndexMap<Atom, SubgraphStateBuilder> = IndexMap::default();
    let mut subgraph_errors: Vec<GraphQLError> = Vec::new();
    let mut connector_errors = Vec::new();
    let unique_ids = {
        let mut ids = IndexSet::<&str>::default();
        rest.iter().all(|(id, ..)| ids.insert(id.as_str()))
    };
    if unique_ids {
        // Each subgraph: its document, its state builder, its validation.
        for (index, (id, name, url, type_defs, links)) in rest.into_iter().enumerate() {
            let mut document = document(type_defs)?;
            let mut builder = builder_of(index, &id, &name, &url, &document, &links);
            let federation = &detected_federation_spec[id.as_str()];
            subgraph_errors.extend(internal_validate_subgraph(
                SubgraphInput {
                    name: &name,
                    id: &id,
                    type_defs: &mut document,
                },
                &mut builder,
                federation,
                internal,
                &mut connector_errors,
            )?);
            drop(document);
            if subgraph_errors.is_empty() && connector_errors.is_empty() {
                merge(builder, has_connect)?;
            } else {
                subgraph_state_builders.insert(id.into(), builder);
            }
        }
    } else {
        // NOTE(port): `new Map(entries)`: a repeated id keeps its first position and the last
        // value, so subgraphs sharing an id share the last one's builder. Every builder is then
        // made before any subgraph is validated, as in the TS.
        let mut documents = Vec::with_capacity(rest.len());
        for (index, (id, name, url, type_defs, links)) in rest.into_iter().enumerate() {
            let document = document(type_defs)?;
            let builder = builder_of(index, &id, &name, &url, &document, &links);
            subgraph_state_builders.insert(id.clone().into(), builder);
            documents.push((id, name, document));
        }
        for (id, name, mut document) in documents {
            let builder = subgraph_state_builders
                .get_mut(id.as_str())
                .expect("a state builder exists for every graph");
            let federation = &detected_federation_spec[id.as_str()];
            subgraph_errors.extend(internal_validate_subgraph(
                SubgraphInput {
                    name: &name,
                    id: &id,
                    type_defs: &mut document,
                },
                builder,
                federation,
                internal,
                &mut connector_errors,
            )?);
        }
    }

    if !connector_errors.is_empty() {
        return Ok(Err(connector_errors));
    }
    Ok(Ok(ValidatedSubgraphs {
        subgraph_errors,
        detected_federation_spec,
        subgraph_state_builders,
        has_connect,
    }))
}

/// `validateSubgraph(subgraph)` (the public one in `validate.ts`).
pub fn validate_subgraph(subgraph: SubgraphInputDefinition) -> JsResult<Vec<GraphQLError>> {
    validate_subgraph_source(subgraph.into())
}

/// [`validate_subgraph`] of an SDL or parsed subgraph.
pub(crate) fn validate_subgraph_source(subgraph: SubgraphSource<'_>) -> JsResult<Vec<GraphQLError>> {
    match validate_subgraphs(vec![subgraph], None, &mut |_, _| Ok(()))? {
        Err(errors) => Ok(errors),
        Ok(validated) => Ok(validated.subgraph_errors),
    }
}

/// The subgraphs passed validation: upstream's `validate` result with `success: true`.
#[derive(Clone, Debug)]
pub struct ValidationSuccess {
    pub(crate) supergraph: Vec<Definition>,
    pub(crate) links: Vec<Link>,
    pub(crate) specs: SupergraphSpecs,
    pub(crate) federation_version: FederationVersion,
}

impl ValidationSuccess {
    /// The supergraph's type and directive definitions (`supergraph`), without the schema
    /// definition and the federation specifications' definitions that
    /// [`compose_services`](crate::compose_services) adds.
    pub fn supergraph(&self) -> &[Definition] {
        &self.supergraph
    }

    /// The highest Federation version the subgraphs use (`federationVersion`), e.g. `"v2.3"`.
    pub fn federation_version(&self) -> &'static str {
        self.federation_version.as_str()
    }

    /// `links`. Not part of the stable API.
    #[doc(hidden)]
    pub fn links(&self) -> &[Link] {
        &self.links
    }

    /// `specs`. Not part of the stable API.
    #[doc(hidden)]
    pub fn specs(&self) -> &SupergraphSpecs {
        &self.specs
    }
}

/// The result of [`validate`](crate::validate): upstream's `{ success: true, ... }` or
/// `{ success: false, errors }`.
#[derive(Clone, Debug)]
pub enum ValidationResult {
    /// The subgraphs are valid and compose.
    Success(ValidationSuccess),
    /// The subgraphs are invalid or do not compose.
    Failure {
        /// The validation errors, each with an `extensions.code`.
        errors: Vec<GraphQLError>,
    },
}

/// `validate(subgraphs, __internal?)`.
pub fn validate(
    subgraphs: Vec<SubgraphInputDefinition>,
    internal: Option<&InternalOptions>,
) -> JsResult<ValidationResult> {
    validate_sources(subgraphs.into_iter().map(SubgraphSource::from).collect(), internal)
}

/// [`validate`] of SDL or parsed subgraphs.
pub(crate) fn validate_sources(
    subgraphs: Vec<SubgraphSource<'_>>,
    internal: Option<&InternalOptions>,
) -> JsResult<ValidationResult> {
    let ValidatedSupergraph {
        mut state,
        federation_version,
    } = match validate_to_state(subgraphs, internal)? {
        Err(errors) => return Ok(ValidationResult::Failure { errors }),
        Ok(validated) => validated,
    };

    let nodes = state.build()?;

    Ok(ValidationResult::Success(ValidationSuccess {
        supergraph: nodes,
        links: state.links(),
        specs: state.get_supergraph_state().specs.clone(),
        federation_version,
    }))
}

/// A successful `validate` before the supergraph definitions are built from its state.
pub(crate) struct ValidatedSupergraph {
    pub state: crate::supergraph::state::SupergraphStateBuilder,
    /// `federationVersion`: the highest version of the subgraphs.
    pub federation_version: FederationVersion,
}

/// `validate` up to the supergraph state: `Ok(Err(errors))` is a failure.
pub(crate) fn validate_to_state(
    subgraphs: Vec<SubgraphSource<'_>>,
    internal: Option<&InternalOptions>,
) -> JsResult<Result<ValidatedSupergraph, Vec<GraphQLError>>> {
    // Each subgraph's state is merged into the supergraph state as soon as it is validated, and
    // only its metadata is kept (see `SupergraphStateBuilder::merge_subgraph`), so the subgraphs'
    // full states are never all in memory at once.
    // connector compositions are the exception: the satisfiability merge needs the local types.
    let mut state = create_supergraph_state_builder();
    let mut subgraph_states: SubgraphStates = IndexMap::default();
    let mut expansion_inputs = Vec::new();
    let mut merge = |builder: SubgraphStateBuilder, expand: bool| -> JsResult<()> {
        let full = Rc::new(clean_subgraph_state_from_federation_spec(
            clean_subgraph_state_from_link_spec(builder.into_state()),
        ));
        if expand {
            expansion_inputs.push(full.clone());
        }
        let without_types = state.merge_subgraph(full)?;
        subgraph_states.insert(without_types.graph.id.clone(), without_types);
        Ok(())
    };
    let ValidatedSubgraphs {
        subgraph_errors,
        detected_federation_spec,
        subgraph_state_builders,
        has_connect,
    } = match validate_subgraphs(subgraphs, internal, &mut merge)? {
        Err(errors) => return Ok(Err(errors)),
        Ok(validated) => validated,
    };

    // If subgraph-level errors are detected, we skip validation of a supergraph.
    // We do it because if a subgraph is invalid the supergraph is going to be invalid anyway.
    if !subgraph_errors.is_empty() {
        return Ok(Err(subgraph_errors));
    }

    // The subgraphs that were not merged while validating (subgraphs sharing an id, see
    // `validate_subgraphs`), in graph order.
    for (_, builder) in subgraph_state_builders {
        merge(builder, has_connect)?;
    }
    let supergraph_errors = validate_supergraph(subgraph_states, &mut state, expansion_inputs, internal)?;

    // If supergraph-level errors are detected, we skip the generation of a supergraph.
    // It's corrupted anyway...
    if !supergraph_errors.is_empty() {
        return Ok(Err(supergraph_errors));
    }

    let mut max_federation_version = FederationVersion::V1_0;

    for detected in detected_federation_spec.values() {
        if is_version_higher(detected.version, max_federation_version) {
            max_federation_version = detected.version;
        }
    }

    Ok(Ok(ValidatedSupergraph {
        state,
        federation_version: max_federation_version,
    }))
}

/// `isVersionHigher(sourceVersion, targetVersion)`: `Number("2.1") > Number("2.0")`.
fn is_version_higher(source_version: FederationVersion, target_version: FederationVersion) -> bool {
    source_version.major_minor() > target_version.major_minor()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn subgraph(name: &str) -> (String, Option<String>, ()) {
        (name.to_string(), None, ())
    }

    fn graph_ids(names: &[&str]) -> Vec<(String, String)> {
        let subgraphs: Vec<_> = names.iter().map(|n| subgraph(n)).collect();
        match build_graph_list(subgraphs).unwrap() {
            GraphList::Success { graphs } => graphs.into_iter().map(|g| (g.name, g.id)).collect(),
            GraphList::Failure { .. } => panic!("unexpected failure"),
        }
    }

    // Expected values generated with `constant-case` 3.0.4 in Node, as `buildGraphList` calls it.
    #[test]
    fn constant_case_matches_constant_case_package() {
        let cases = [
            ("my-service", "MY_SERVICE"),
            ("myService", "MY_SERVICE"),
            ("Users2", "USERS2"),
            ("ABCDef", "ABC_DEF"),
            ("a__b", "A__B"),
            ("_leading", "_LEADING"),
            ("trailing_", "TRAILING_"),
            ("foo.bar baz", "FOO_BAR_BAZ"),
            ("XMLHttpRequest", "XML_HTTP_REQUEST"),
            ("v2Api", "V2_API"),
            ("123abc", "123ABC"),
            ("a1B2c3D", "A1_B2C3_D"),
            ("AaAaA", "AA_AA_A"),
            ("ÄpfelBaum", "_PFEL_BAUM"),
            ("emoji😀name", "EMOJI__NAME"),
            ("", ""),
            ("--", "__"),
            ("Product-Service_v1", "PRODUCT_SERVICE_V1"),
            ("fooBAR", "FOO_BAR"),
            ("FOOBar", "FOO_BAR"),
        ];
        for (name, expected) in cases {
            assert_eq!(constant_case(&replace_non_alphanumeric(name)), expected, "{name}");
        }
        // Without the pre-replacement, runs of other characters become one delimiter.
        assert_eq!(constant_case("foo bar"), "FOO_BAR");
        assert_eq!(constant_case("foo..Bar"), "FOO_BAR");
        assert_eq!(constant_case("\0x"), "X");
        assert_eq!(constant_case("a-B"), "A_B");
    }

    fn pairs(items: &[(&str, &str)]) -> Vec<(String, String)> {
        items.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    // Expected values generated in Node with the TS `buildGraphList` logic.
    #[test]
    fn graph_list_ids_and_order() {
        assert_eq!(
            graph_ids(&["users", "1products", "Users-", "users_", "Users"]),
            pairs(&[
                ("1products", "_1PRODUCTS_"),
                ("Users-", "USERS__1"),
                ("users_", "USERS__2"),
                ("users", "USERS_1"),
                ("Users", "USERS_2"),
            ])
        );
        assert_eq!(
            graph_ids(&["a", "A", "a-", "b_c", "bC"]),
            pairs(&[
                ("a-", "A_"),
                ("a", "A_1"),
                ("A", "A_2"),
                ("b_c", "B_C_1"),
                ("bC", "B_C_2")
            ])
        );
    }

    #[test]
    fn duplicate_subgraph_name_throws() {
        let subgraphs = vec![subgraph("a"), subgraph("a")];
        assert_eq!(
            build_graph_list(subgraphs).unwrap_err().to_js_string(),
            "Error: A subgraph named a already exists"
        );
    }

    #[test]
    fn version_comparison() {
        assert!(is_version_higher(FederationVersion::V2_1, FederationVersion::V2_0));
        assert!(!is_version_higher(FederationVersion::V2_0, FederationVersion::V2_0));
        assert!(is_version_higher(FederationVersion::V2_0, FederationVersion::V1_0));
        assert!(is_version_higher(FederationVersion::V2_9, FederationVersion::V2_8));
        assert!(!is_version_higher(FederationVersion::V1_0, FederationVersion::V2_9));
        assert!(is_version_higher(FederationVersion::V2_10, FederationVersion::V2_9));
        assert!(is_version_higher(FederationVersion::V2_12, FederationVersion::V2_11));
    }
}
