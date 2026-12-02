//! Port of `src/contracts/supergraph-state-contract.ts`.
//!
//! NOTE(port): the TS filter mutates the state as it decides, through a generic
//! `set(obj, key, value)` that records an undo closure. Here the decisions are made first, from
//! the state read-only (none of them reads what the filter writes), and then applied, each
//! write logging the element's previous value by its position in the state, so
//! [`AppliedFilter::restore`] can put it back. The result is the same state as the TS's.

use std::collections::HashSet;

use super::tag_extraction::{
    build_schema_coordinate_tag_register, create_tag_directive_name_extraction_strategy,
    is_argument_excluded_by_filter, is_excluded_by_exclude_filter, is_excluded_by_filter, SchemaContractFilter,
    SchemaCoordinateToTagsRegistry,
};
use crate::graphql_core::{Atom, ConstDirective, Definition, Document, GraphQLError, OperationType};
use crate::subgraph::validation::rules::query_root_type_inaccessible_rule::create_query_root_type_inaccessible_error;
use crate::subgraph::validation::validate_subgraph::enrich_error_with_subgraph_name;
use crate::supergraph::composition::common::AtomSet;
use crate::supergraph::state::SupergraphState;
use crate::types::ParsedService;
use crate::utils::collections::{IndexMap, IndexSet};
use crate::utils::js::{JsError, JsResult};
use crate::utils::link::extract_link_implementations;

/// `GraphInfo`.
struct GraphInfo {
    name: String,
    /// Normalized root type name (Query, Mutation, Subscription) to the name used in the subgraph.
    local_root_type_names: IndexMap<&'static str, Atom>,
    /// Whether the node that gets `@inaccessible` when the root query type is excluded is a type
    /// definition (`rootQueryDefinition`). NOTE(port): errors keep no nodes, so the node itself
    /// is not kept.
    root_query_definition: bool,
    /// Fields of types annotated with `@external` (Federation v1), by the type names used in the
    /// subgraph.
    fields_of_external_types: HashSet<String>,
    /// Types declared in the subgraph that are not part of the supergraph (for example
    /// federation's own types). They are not in the supergraph state, but the filter applying
    /// `@inaccessible` to them still makes the supergraph use the spec.
    types_missing_in_supergraph: Vec<TypeMissingInSupergraph>,
}

/// `TypeMissingInSupergraph`.
struct TypeMissingInSupergraph {
    name: String,
    /// Scalars and unions are excluded by `include` too.
    is_leaf: bool,
    /// Fields, arguments and enum values.
    children: Vec<MissingTypeChild>,
}

struct MissingTypeChild {
    name: String,
    /// For an argument, the schema coordinate of its field.
    argument_of: Option<String>,
    external: bool,
}

/// `TagsLeftByFilter`: where `@tag` is left as it is by the filter.
#[derive(Default)]
struct TagsLeftByFilter {
    /// Whether any subgraph has `@tag` the filter does not remove.
    any: bool,
    /// `@tag` on scalar and union type extensions.
    by_type_name: IndexMap<String, IndexSet<Atom>>,
}

/// An element of the supergraph state that has `inaccessible` and `tags`, by its position.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Element {
    Object(usize),
    ObjectField(usize, usize),
    ObjectArg(usize, usize, usize),
    Interface(usize),
    InterfaceField(usize, usize),
    /// Arguments of interface fields have no `inaccessible` in the supergraph.
    InterfaceArg(usize, usize, usize),
    InputObject(usize),
    InputField(usize, usize),
    Enum(usize),
    EnumValue(usize, usize),
    Scalar(usize),
    Union(usize),
}

impl Element {
    /// The element's `inaccessible`, `None` for one without (`hasInaccessibleFlag`).
    fn inaccessible(self, state: &mut SupergraphState) -> Option<&mut bool> {
        Some(match self {
            Element::Object(t) => &mut state.object_types[t].inaccessible,
            Element::ObjectField(t, f) => &mut state.object_types[t].fields[f].inaccessible,
            Element::ObjectArg(t, f, a) => &mut state.object_types[t].fields[f].args[a].inaccessible,
            Element::Interface(t) => &mut state.interface_types[t].inaccessible,
            Element::InterfaceField(t, f) => &mut state.interface_types[t].fields[f].inaccessible,
            Element::InterfaceArg(..) => return None,
            Element::InputObject(t) => &mut state.input_object_types[t].inaccessible,
            Element::InputField(t, f) => &mut state.input_object_types[t].fields[f].inaccessible,
            Element::Enum(t) => &mut state.enum_types[t].inaccessible,
            Element::EnumValue(t, v) => &mut state.enum_types[t].values[v].inaccessible,
            Element::Scalar(t) => &mut state.scalar_types[t].inaccessible,
            Element::Union(t) => &mut state.union_types[t].inaccessible,
        })
    }

    fn tags(self, state: &mut SupergraphState) -> &mut AtomSet {
        match self {
            Element::Object(t) => &mut state.object_types[t].tags,
            Element::ObjectField(t, f) => &mut state.object_types[t].fields[f].details_mut().tags,
            Element::ObjectArg(t, f, a) => &mut state.object_types[t].fields[f].args[a].tags,
            Element::Interface(t) => &mut state.interface_types[t].tags,
            Element::InterfaceField(t, f) => &mut state.interface_types[t].fields[f].tags,
            Element::InterfaceArg(t, f, a) => &mut state.interface_types[t].fields[f].args[a].tags,
            Element::InputObject(t) => &mut state.input_object_types[t].tags,
            Element::InputField(t, f) => &mut state.input_object_types[t].fields[f].tags,
            Element::Enum(t) => &mut state.enum_types[t].tags,
            Element::EnumValue(t, v) => &mut state.enum_types[t].values[v].tags,
            Element::Scalar(t) => &mut state.scalar_types[t].tags,
            Element::Union(t) => &mut state.union_types[t].tags,
        }
    }
}

/// One write of the filter, with what it replaced.
enum Undo {
    Inaccessible(Element, bool),
    Tags(Element, AtomSet),
    SpecTag(bool),
    SpecInaccessible(bool),
}

/// `createSupergraphStateContractFilter(services, state)`: prepares an already composed
/// supergraph state for deriving schema contracts from it. [`Self::apply`] applies a contract's
/// tag filter to the state, making the same decisions `applyTagFilterOnSubgraphs` makes for each
/// subgraph: elements excluded by the filter get `@inaccessible`, and `@tag` is removed.
pub(crate) struct SupergraphStateContractFilter {
    /// The decisions are made with the same tag register as the subgraph filter, which is keyed
    /// by the type names used in each subgraph (root types can be renamed).
    register: SchemaCoordinateToTagsRegistry,
    graphs: IndexMap<Atom, GraphInfo>,
    tags_left_by_filter: TagsLeftByFilter,
}

/// What [`SupergraphStateContractFilter::apply`] returns: the errors of the subgraphs, and the
/// writes to undo with [`AppliedFilter::restore`].
pub(crate) struct AppliedFilter {
    pub errors: Vec<GraphQLError>,
    undo: Vec<Undo>,
}

impl AppliedFilter {
    /// `restore()`: puts the state back the way it was, so several contracts can be derived from
    /// one composition, one after another.
    pub fn restore(self, state: &mut SupergraphState) {
        for undo in self.undo.into_iter().rev() {
            match undo {
                Undo::Inaccessible(element, previous) => {
                    if let Some(inaccessible) = element.inaccessible(state) {
                        *inaccessible = previous;
                    }
                }
                Undo::Tags(element, previous) => *element.tags(state) = previous,
                Undo::SpecTag(previous) => state.specs.tag = previous,
                Undo::SpecInaccessible(previous) => state.specs.inaccessible = previous,
            }
        }
    }
}

pub(crate) fn create_supergraph_state_contract_filter(
    services: &[ParsedService],
    state: &SupergraphState,
) -> JsResult<SupergraphStateContractFilter> {
    let register =
        build_schema_coordinate_tag_register(&services.iter().map(|service| &service.type_defs).collect::<Vec<_>>())?;
    let type_defs_by_name: IndexMap<&str, &Document> = services
        .iter()
        .map(|service| (service.name.as_str(), &service.type_defs))
        .collect();
    let supergraph_type_names: HashSet<&str> = state
        .object_types
        .keys()
        .chain(state.interface_types.keys())
        .chain(state.input_object_types.keys())
        .chain(state.enum_types.keys())
        .chain(state.scalar_types.keys())
        .chain(state.union_types.keys())
        .map(|name| name.as_str())
        .collect();
    let mut tags_left_by_filter = TagsLeftByFilter::default();
    let mut graphs = IndexMap::default();

    for (graph_id, subgraph_state) in &state.subgraphs {
        let Some(type_defs) = type_defs_by_name.get(subgraph_state.graph.name.as_str()) else {
            return Err(JsError::error(format!(
                "Could not find subgraph {}",
                subgraph_state.graph.name
            )));
        };

        graphs.insert(
            graph_id.clone(),
            describe_graph(
                &subgraph_state.graph.name,
                type_defs,
                &supergraph_type_names,
                &mut tags_left_by_filter,
            )?,
        );
    }

    Ok(SupergraphStateContractFilter {
        register,
        graphs,
        tags_left_by_filter,
    })
}

/// The changes the filter decided, before they are applied.
#[derive(Default)]
struct Decisions {
    errors: Vec<GraphQLError>,
    applied_inaccessible: bool,
    has_remaining_tags: bool,
    inaccessible: Vec<Element>,
    tags: Vec<(Element, AtomSet)>,
}

impl Decisions {
    /// `markInaccessible(element)`.
    fn mark_inaccessible(&mut self, element: Element) {
        self.applied_inaccessible = true;
        self.inaccessible.push(element);
    }

    /// `setTags(element, tags)`, with the element's current tags.
    fn set_tags(&mut self, element: Element, current: &AtomSet, tags: AtomSet) {
        if !tags.is_empty() {
            self.has_remaining_tags = true;
        }

        if !current.is_empty() || !tags.is_empty() {
            self.tags.push((element, tags));
        }
    }
}

impl SupergraphStateContractFilter {
    fn local_type_name<'a>(&'a self, graph_id: &str, type_name: &'a str) -> &'a str {
        self.graphs[graph_id]
            .local_root_type_names
            .get(type_name)
            .map_or(type_name, |name| name.as_str())
    }

    fn tags_of(&self, coordinate: &str) -> &IndexSet<Atom> {
        static EMPTY: std::sync::LazyLock<IndexSet<Atom>> = std::sync::LazyLock::new(IndexSet::default);
        self.register.get(coordinate).unwrap_or(&EMPTY)
    }

    fn is_argument_excluded(&self, field_coordinate: &str, arg_name: &str, filter: &SchemaContractFilter) -> bool {
        is_argument_excluded_by_filter(
            self.tags_of(&format!("{field_coordinate}({arg_name}:)")),
            || self.tags_of(field_coordinate),
            filter,
        )
    }

    /// `applyTagFilter(filter)`: applies `filter` to `state`; [`AppliedFilter::restore`] undoes it.
    pub fn apply(&self, state: &mut SupergraphState, filter: &SchemaContractFilter) -> AppliedFilter {
        let decisions = self.decide(state, filter);
        let mut undo = Vec::new();

        for element in decisions.inaccessible {
            // Arguments of interface fields have no `@inaccessible` in the supergraph, but
            // applying it in a subgraph still makes the supergraph use the spec.
            if let Some(inaccessible) = element.inaccessible(state) {
                if !*inaccessible {
                    *inaccessible = true;
                    undo.push(Undo::Inaccessible(element, false));
                }
            }
        }
        for (element, tags) in decisions.tags {
            let previous = std::mem::replace(element.tags(state), tags);
            undo.push(Undo::Tags(element, previous));
        }
        if !decisions.has_remaining_tags && state.specs.tag {
            state.specs.tag = false;
            undo.push(Undo::SpecTag(true));
        }
        if decisions.applied_inaccessible && !state.specs.inaccessible {
            state.specs.inaccessible = true;
            undo.push(Undo::SpecInaccessible(false));
        }

        AppliedFilter {
            errors: decisions.errors,
            undo,
        }
    }

    fn decide(&self, state: &SupergraphState, filter: &SchemaContractFilter) -> Decisions {
        let mut d = Decisions {
            has_remaining_tags: self.tags_left_by_filter.any,
            ..Decisions::default()
        };
        let is_excluded = |tags: &IndexSet<Atom>| is_excluded_by_filter(tags, filter);
        let is_excluded_by_exclude = |tags: &IndexSet<Atom>| is_excluded_by_exclude_filter(tags, filter);

        // Whether all fields (or enum values) of a type are excluded, by the type name used in
        // subgraphs. A type gets `@inaccessible` when that is true in every subgraph that has it.
        let mut all_children_excluded: IndexMap<String, bool> = IndexMap::default();
        // Supergraph types by the type names used in subgraphs.
        let mut types_by_local_name: IndexMap<String, IndexSet<Element>> = IndexMap::default();

        let mut track_children = |graph_id: &str, type_name: &str, element: Element, some_accessible: bool| {
            let local = self.local_type_name(graph_id, type_name);
            let root_query_name = self.graphs[graph_id]
                .local_root_type_names
                .get("Query")
                .map_or("Query", |name| name.as_str());

            // The root query type can't be made inaccessible, even when none of its fields are
            // part of the contract.
            if local == root_query_name {
                return;
            }

            let excluded = all_children_excluded.get(local).copied().unwrap_or(true) && !some_accessible;
            all_children_excluded.insert(local.to_string(), excluded);
            types_by_local_name
                .entry(local.to_string())
                .or_default()
                .insert(element);
        };

        // `[...state.objectTypes.values(), ...state.interfaceTypes.values()]`.
        for (t, object_type) in state.object_types.values().enumerate() {
            let mut some_accessible_in_graph: HashSet<&str> = HashSet::new();

            for (f, field) in object_type.fields.values().enumerate() {
                for (a, arg) in field.args.values().enumerate() {
                    for graph_id in arg.by_graph.keys() {
                        let field_coordinate =
                            format!("{}.{}", self.local_type_name(graph_id, &object_type.name), field.name);
                        if self.is_argument_excluded(&field_coordinate, &arg.name, filter) {
                            d.mark_inaccessible(Element::ObjectArg(t, f, a));
                        }
                    }

                    d.set_tags(Element::ObjectArg(t, f, a), &arg.tags, AtomSet::new());
                }

                let mut remaining_tags = AtomSet::new();

                for (graph_id, field_in_graph) in field.by_graph.iter() {
                    let type_in_graph = object_type.by_graph.get(graph_id);
                    let coordinate = format!("{}.{}", self.local_type_name(graph_id, &object_type.name), field.name);

                    // `@inaccessible` can't be applied to an external field, so a subgraph where
                    // the field is external leaves it, and its `@tag`, as it is.
                    if field_in_graph.external()
                        || type_in_graph.is_some_and(|type_in_graph| type_in_graph.external)
                        || self.graphs[graph_id].fields_of_external_types.contains(&coordinate)
                    {
                        if let Some(field_tags) = field_tags_in_graph(state, graph_id, &object_type.name, &field.name) {
                            if !field_tags.is_empty() {
                                remaining_tags = remaining_tags.iter().chain(field_tags).cloned().collect();
                            }
                        }

                        continue;
                    }

                    if is_excluded(self.tags_of(&coordinate)) {
                        d.mark_inaccessible(Element::ObjectField(t, f));
                    } else {
                        some_accessible_in_graph.insert(graph_id);
                    }
                }

                d.set_tags(Element::ObjectField(t, f), &field.details().tags, remaining_tags);
            }

            for graph_id in object_type.by_graph.keys() {
                if is_excluded_by_exclude(self.tags_of(self.local_type_name(graph_id, &object_type.name))) {
                    d.mark_inaccessible(Element::Object(t));

                    let graph = &self.graphs[graph_id];
                    if object_type.name == "Query" && graph.root_query_definition {
                        d.errors.push(enrich_error_with_subgraph_name(
                            create_query_root_type_inaccessible_error(),
                            &graph.name,
                        ));
                    }
                }

                track_children(
                    graph_id,
                    &object_type.name,
                    Element::Object(t),
                    some_accessible_in_graph.contains(graph_id),
                );
            }

            d.set_tags(Element::Object(t), &object_type.tags, AtomSet::new());
        }

        for (t, interface_type) in state.interface_types.values().enumerate() {
            let mut some_accessible_in_graph: HashSet<&str> = HashSet::new();

            for (f, field) in interface_type.fields.values().enumerate() {
                for (a, arg) in field.args.values().enumerate() {
                    for graph_id in arg.by_graph.keys() {
                        let field_coordinate = format!(
                            "{}.{}",
                            self.local_type_name(graph_id, &interface_type.name),
                            field.name
                        );
                        if self.is_argument_excluded(&field_coordinate, &arg.name, filter) {
                            d.mark_inaccessible(Element::InterfaceArg(t, f, a));
                        }
                    }

                    d.set_tags(Element::InterfaceArg(t, f, a), &arg.tags, AtomSet::new());
                }

                let mut remaining_tags = AtomSet::new();

                for (graph_id, field_in_graph) in field.by_graph.iter() {
                    let coordinate = format!(
                        "{}.{}",
                        self.local_type_name(graph_id, &interface_type.name),
                        field.name
                    );

                    // NOTE(port): `"external" in typeInGraph` is false for an interface.
                    if field_in_graph.external || self.graphs[graph_id].fields_of_external_types.contains(&coordinate) {
                        if let Some(field_tags) =
                            field_tags_in_graph(state, graph_id, &interface_type.name, &field.name)
                        {
                            if !field_tags.is_empty() {
                                remaining_tags = remaining_tags.iter().chain(field_tags).cloned().collect();
                            }
                        }

                        continue;
                    }

                    if is_excluded(self.tags_of(&coordinate)) {
                        d.mark_inaccessible(Element::InterfaceField(t, f));
                    } else {
                        some_accessible_in_graph.insert(graph_id);
                    }
                }

                d.set_tags(Element::InterfaceField(t, f), &field.tags, remaining_tags);
            }

            for graph_id in interface_type.by_graph.keys() {
                if is_excluded_by_exclude(self.tags_of(self.local_type_name(graph_id, &interface_type.name))) {
                    d.mark_inaccessible(Element::Interface(t));

                    let graph = &self.graphs[graph_id];
                    if interface_type.name == "Query" && graph.root_query_definition {
                        d.errors.push(enrich_error_with_subgraph_name(
                            create_query_root_type_inaccessible_error(),
                            &graph.name,
                        ));
                    }
                }

                track_children(
                    graph_id,
                    &interface_type.name,
                    Element::Interface(t),
                    some_accessible_in_graph.contains(graph_id),
                );
            }

            d.set_tags(Element::Interface(t), &interface_type.tags, AtomSet::new());
        }

        for (t, input_object_type) in state.input_object_types.values().enumerate() {
            let mut some_accessible_in_graph: HashSet<&str> = HashSet::new();

            for (f, field) in input_object_type.fields.values().enumerate() {
                for graph_id in field.by_graph.keys() {
                    if is_excluded(self.tags_of(&format!("{}.{}", input_object_type.name, field.name))) {
                        d.mark_inaccessible(Element::InputField(t, f));
                    } else {
                        some_accessible_in_graph.insert(graph_id);
                    }
                }

                d.set_tags(Element::InputField(t, f), &field.tags, AtomSet::new());
            }

            if is_excluded_by_exclude(self.tags_of(&input_object_type.name)) {
                d.mark_inaccessible(Element::InputObject(t));
            }

            for graph_id in input_object_type.by_graph.keys() {
                track_children(
                    graph_id,
                    &input_object_type.name,
                    Element::InputObject(t),
                    some_accessible_in_graph.contains(graph_id),
                );
            }

            d.set_tags(Element::InputObject(t), &input_object_type.tags, AtomSet::new());
        }

        for (t, enum_type) in state.enum_types.values().enumerate() {
            let mut some_accessible_in_graph: HashSet<&str> = HashSet::new();

            for (v, value) in enum_type.values.values().enumerate() {
                for graph_id in value.by_graph.keys() {
                    if is_excluded(self.tags_of(&format!("{}.{}", enum_type.name, value.name))) {
                        d.mark_inaccessible(Element::EnumValue(t, v));
                    } else {
                        some_accessible_in_graph.insert(graph_id);
                    }
                }

                d.set_tags(Element::EnumValue(t, v), &value.tags, AtomSet::new());
            }

            if is_excluded_by_exclude(self.tags_of(&enum_type.name)) {
                // An excluded enum is not tracked, it is inaccessible already.
                d.mark_inaccessible(Element::Enum(t));
            } else {
                for graph_id in enum_type.by_graph.keys() {
                    track_children(
                        graph_id,
                        &enum_type.name,
                        Element::Enum(t),
                        some_accessible_in_graph.contains(graph_id),
                    );
                }
            }

            d.set_tags(Element::Enum(t), &enum_type.tags, AtomSet::new());
        }

        // `[...state.scalarTypes.values(), ...state.unionTypes.values()]`.
        let leaf_types = state
            .scalar_types
            .values()
            .enumerate()
            .map(|(t, ty)| (Element::Scalar(t), &ty.name, &ty.tags))
            .chain(
                state
                    .union_types
                    .values()
                    .enumerate()
                    .map(|(t, ty)| (Element::Union(t), &ty.name, &ty.tags)),
            );
        for (element, name, tags) in leaf_types {
            if is_excluded(self.tags_of(name)) {
                d.mark_inaccessible(element);
            }

            // `@tag` on a type extension of a scalar or union is not removed by the filter.
            let tags_left = match self.tags_left_by_filter.by_type_name.get(name.as_str()) {
                Some(tags_left) => tags.iter().filter(|tag| tags_left.contains(*tag)).cloned().collect(),
                None => AtomSet::new(),
            };
            d.set_tags(element, tags, tags_left);
        }

        if !d.applied_inaccessible {
            for graph in self.graphs.values() {
                for ty in &graph.types_missing_in_supergraph {
                    let type_excluded = if ty.is_leaf {
                        is_excluded(self.tags_of(&ty.name))
                    } else {
                        is_excluded_by_exclude(self.tags_of(&ty.name))
                    };
                    if type_excluded
                        || ty.children.iter().any(|child| {
                            !child.external
                                && match &child.argument_of {
                                    Some(argument_of) => self.is_argument_excluded(argument_of, &child.name, filter),
                                    None => is_excluded(self.tags_of(&format!("{}.{}", ty.name, child.name))),
                                }
                        })
                    {
                        d.applied_inaccessible = true;
                    }
                }
            }
        }

        for (local_name, excluded) in &all_children_excluded {
            if *excluded {
                for element in &types_by_local_name[local_name.as_str()] {
                    d.mark_inaccessible(*element);
                }
            }
        }

        d
    }
}

/// `getFieldTagsInGraph(state, graphId, typeName, fieldName)`. NOTE(port): the subgraph states
/// of the supergraph keep their fields' tags in [`SubgraphState::field_tags`], not their types,
/// and only for fields that have tags; an untagged field gives `None` instead of an empty set,
/// which the caller treats the same.
///
/// [`SubgraphState::field_tags`]: crate::subgraph::state::SubgraphState::field_tags
fn field_tags_in_graph<'s>(
    state: &'s SupergraphState,
    graph_id: &str,
    type_name: &str,
    field_name: &str,
) -> Option<&'s IndexSet<Atom>> {
    state
        .subgraphs
        .get(graph_id)?
        .field_tags
        .get(type_name)?
        .get(field_name)
}

/// The definition's directives, for the kinds `describeGraph` reads.
fn directives_of(definition: &Definition) -> &[ConstDirective] {
    match definition {
        Definition::SchemaDefinition(d) => &d.directives,
        Definition::SchemaExtension(d) => &d.directives,
        Definition::ScalarTypeDefinition(d) => &d.directives,
        Definition::ScalarTypeExtension(d) => &d.directives,
        Definition::ObjectTypeDefinition(d) => &d.directives,
        Definition::ObjectTypeExtension(d) => &d.directives,
        Definition::InterfaceTypeDefinition(d) => &d.directives,
        Definition::InterfaceTypeExtension(d) => &d.directives,
        Definition::UnionTypeDefinition(d) => &d.directives,
        Definition::UnionTypeExtension(d) => &d.directives,
        Definition::EnumTypeDefinition(d) => &d.directives,
        Definition::EnumTypeExtension(d) => &d.directives,
        Definition::InputObjectTypeDefinition(d) => &d.directives,
        Definition::InputObjectTypeExtension(d) => &d.directives,
        _ => &[],
    }
}

fn describe_graph(
    name: &str,
    type_defs: &Document,
    supergraph_type_names: &HashSet<&str>,
    tags_left_by_filter: &mut TagsLeftByFilter,
) -> JsResult<GraphInfo> {
    let link_implementations = extract_link_implementations(type_defs)?;
    let extract_tag = create_tag_directive_name_extraction_strategy(
        &link_implementations.resolve_import_name("https://specs.apollo.dev/federation", "@tag"),
    );
    let external_directive_name =
        link_implementations.resolve_import_name("https://specs.apollo.dev/federation", "@external");

    let tags_on = |directives: &[ConstDirective]| -> IndexSet<Atom> {
        directives
            .iter()
            .filter_map(|directive| extract_tag(directive))
            .map(Atom::from)
            .collect()
    };
    let is_external = |directives: &[ConstDirective]| {
        directives
            .iter()
            .any(|directive| directive.name.value == external_directive_name)
    };

    let mut local_root_type_names: IndexMap<&'static str, Atom> = IndexMap::default();

    for definition in &type_defs.definitions {
        let operation_types = match definition {
            Definition::SchemaDefinition(d) => &d.operation_types,
            Definition::SchemaExtension(d) => &d.operation_types,
            _ => continue,
        };
        for operation_type in operation_types {
            let normalized = match operation_type.operation {
                OperationType::Query => "Query",
                OperationType::Mutation => "Mutation",
                OperationType::Subscription => "Subscription",
            };
            local_root_type_names.insert(normalized, operation_type.ty.name.value.clone());
        }
    }

    // `@inaccessible` goes on the first node of the type, and it is reported only when that is a
    // type definition.
    let root_query_name = local_root_type_names.get("Query").map_or("Query", |name| name.as_str());
    let first_root_query_node = type_defs.definitions.iter().find(|definition| match definition {
        Definition::ObjectTypeDefinition(d) => d.name.value == root_query_name,
        Definition::ObjectTypeExtension(d) => d.name.value == root_query_name,
        _ => false,
    });
    let root_query_definition = matches!(first_root_query_node, Some(Definition::ObjectTypeDefinition(_)));

    let mut fields_of_external_types = HashSet::new();
    let mut types_missing_in_supergraph = Vec::new();
    let local_root_names: HashSet<&str> = local_root_type_names.values().map(|name| name.as_str()).collect();

    for definition in &type_defs.definitions {
        match definition {
            Definition::SchemaDefinition(_) | Definition::SchemaExtension(_) => {
                if !tags_on(directives_of(definition)).is_empty() {
                    tags_left_by_filter.any = true;
                }
            }
            Definition::DirectiveDefinition(d) => {
                if d.arguments.iter().any(|arg| !tags_on(&arg.directives).is_empty()) {
                    tags_left_by_filter.any = true;
                }
            }
            Definition::ScalarTypeExtension(_) | Definition::UnionTypeExtension(_) => {
                let tags = tags_on(directives_of(definition));
                if !tags.is_empty() {
                    tags_left_by_filter.any = true;
                    let type_name = match definition {
                        Definition::ScalarTypeExtension(d) => d.name.value.to_string(),
                        Definition::UnionTypeExtension(d) => d.name.value.to_string(),
                        _ => unreachable!(),
                    };
                    let tags_of_type = tags_left_by_filter.by_type_name.entry(type_name).or_default();
                    for tag in tags {
                        tags_of_type.insert(tag);
                    }
                }
            }
            Definition::ObjectTypeDefinition(_)
            | Definition::ObjectTypeExtension(_)
            | Definition::InterfaceTypeDefinition(_)
            | Definition::InterfaceTypeExtension(_)
            | Definition::InputObjectTypeDefinition(_)
            | Definition::InputObjectTypeExtension(_)
            | Definition::EnumTypeDefinition(_)
            | Definition::EnumTypeExtension(_)
            | Definition::ScalarTypeDefinition(_)
            | Definition::UnionTypeDefinition(_) => {
                let type_name = definition_name(definition);
                let is_external_type = is_external(directives_of(definition));
                // `"fields" in definition ? (definition.fields ?? []) : []`: the fields, with
                // their arguments for output types.
                let fields: Vec<FieldParts<'_>> = match definition {
                    Definition::ObjectTypeDefinition(d) => output_fields(&d.fields),
                    Definition::ObjectTypeExtension(d) => output_fields(&d.fields),
                    Definition::InterfaceTypeDefinition(d) => output_fields(&d.fields),
                    Definition::InterfaceTypeExtension(d) => output_fields(&d.fields),
                    Definition::InputObjectTypeDefinition(d) => input_fields(&d.fields),
                    Definition::InputObjectTypeExtension(d) => input_fields(&d.fields),
                    _ => Vec::new(),
                };

                if is_external_type {
                    for (field_name, _, _) in &fields {
                        fields_of_external_types.insert(format!("{type_name}.{field_name}"));
                    }
                }

                if supergraph_type_names.contains(type_name) || local_root_names.contains(type_name) {
                    continue;
                }

                let mut children = Vec::new();

                for (field_name, field_directives, arguments) in &fields {
                    children.push(MissingTypeChild {
                        name: field_name.to_string(),
                        argument_of: None,
                        external: is_external_type || is_external(field_directives),
                    });

                    for arg in arguments.unwrap_or_default() {
                        children.push(MissingTypeChild {
                            name: arg.name.value.to_string(),
                            argument_of: Some(format!("{type_name}.{field_name}")),
                            external: is_external(&arg.directives),
                        });
                    }
                }

                let values = match definition {
                    Definition::EnumTypeDefinition(d) => d.values.as_slice(),
                    Definition::EnumTypeExtension(d) => d.values.as_slice(),
                    _ => &[],
                };
                for value in values {
                    children.push(MissingTypeChild {
                        name: value.name.value.to_string(),
                        argument_of: None,
                        external: false,
                    });
                }

                types_missing_in_supergraph.push(TypeMissingInSupergraph {
                    name: type_name.to_string(),
                    is_leaf: matches!(
                        definition,
                        Definition::ScalarTypeDefinition(_) | Definition::UnionTypeDefinition(_)
                    ),
                    children,
                });
            }
            _ => {}
        }
    }

    Ok(GraphInfo {
        name: name.to_string(),
        local_root_type_names,
        root_query_definition,
        fields_of_external_types,
        types_missing_in_supergraph,
    })
}

type FieldParts<'a> = (
    &'a str,
    &'a [ConstDirective],
    Option<&'a [crate::graphql_core::InputValueDefinition]>,
);

fn output_fields(fields: &[crate::graphql_core::FieldDefinition]) -> Vec<FieldParts<'_>> {
    fields
        .iter()
        .map(|field| {
            (
                field.name.value.as_str(),
                field.directives.as_slice(),
                Some(field.arguments.as_slice()),
            )
        })
        .collect()
}

fn input_fields(fields: &[crate::graphql_core::InputValueDefinition]) -> Vec<FieldParts<'_>> {
    fields
        .iter()
        .map(|field| (field.name.value.as_str(), field.directives.as_slice(), None))
        .collect()
}

fn definition_name(definition: &Definition) -> &str {
    match definition {
        Definition::ObjectTypeDefinition(d) => &d.name.value,
        Definition::ObjectTypeExtension(d) => &d.name.value,
        Definition::InterfaceTypeDefinition(d) => &d.name.value,
        Definition::InterfaceTypeExtension(d) => &d.name.value,
        Definition::InputObjectTypeDefinition(d) => &d.name.value,
        Definition::InputObjectTypeExtension(d) => &d.name.value,
        Definition::EnumTypeDefinition(d) => &d.name.value,
        Definition::EnumTypeExtension(d) => &d.name.value,
        Definition::ScalarTypeDefinition(d) => &d.name.value,
        Definition::UnionTypeDefinition(d) => &d.name.value,
        _ => "",
    }
}
