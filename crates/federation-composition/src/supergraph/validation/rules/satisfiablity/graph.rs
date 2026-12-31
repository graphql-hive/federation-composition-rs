//! Port of `src/supergraph/validation/rules/satisfiablity/graph.ts`.
//!
//! Arena representation: `nodes[i]` is the single node of the TS `nodesByTypeIndex[i]`
//! (`NodeId::new(i)`), `edges` holds every edge (`EdgeId`), and the head/tail indexes hold edge ids.
//! A graph is built with `&mut self` (`add_from_roots`, `join_subgraphs`, ...); the walk only
//! needs `&self` (what it records on nodes and edges is in `RefCell`s), so a built graph is
//! shared as `Rc<Graph>`. Nodes and moves borrow their names from the supergraph state. `addSubgraph(graph)` moves the subgraph graph's nodes and edges into this one,
//! remapping their ids (in TS the same objects move and `node.index` is reassigned).
//!
//! The edges of `replaceEdgeAt` are pushed to the arena without `addEdge` (as in TS, where they
//! are only placed in the head/tail indexes), see [`Graph::push_edge`].

use crate::graphql_core::Atom;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use smallvec::SmallVec;

use crate::graphql_core::specified_scalar_type;
use crate::utils::collections::{IndexMap, IndexSet};

use super::constants::GraphId;
use super::contexts::{ContextMask, Contexts};
use super::edge::{
    assert_abstract_edge, assert_field_edge, is_abstract_edge, Edge, EdgeId, EdgeResolvabilityResult, Resolvability,
};
use super::finder::{IndirectSearch, Visited};
use super::helpers::{is_truthy_str, score_key_fields};
use super::moves::{FieldMove, FieldMoveOverride, Move, MoveId, Moves};
use super::node::{
    push_edge_index, EdgeIndexes, FieldName, FieldNames, GraphNameId, GraphNameSet, GraphNames, GraphOrigin, Node,
    NodeId, NodeTypeState,
};
use super::selection::{Field, Fragment, Selection, SelectionNode, SelectionResolver};
use crate::specifications::federation::FederationVersion;
use crate::subgraph::state::{FromContext, GraphIndex};
use crate::supergraph::composition::enum_type::EnumTypeState;
use crate::supergraph::composition::interface_type::{InterfaceTypeFieldState, InterfaceTypeState};
use crate::supergraph::composition::object_type::{ObjectTypeFieldState, ObjectTypeState};
use crate::supergraph::composition::union_type::UnionTypeState;
use crate::supergraph::state::SupergraphState;
use crate::utils::js::{JsError, JsResult};
use crate::utils::logger::Logger;

/// An entry of the `queue` used while adding `@provides` fields: `{ head, providedFields }`.
#[derive(Clone, Debug)]
pub struct ProvidedFieldsQueueItem<'s> {
    pub head: NodeId,
    pub provided_fields: Vec<SelectionNode<'s>>,
}

/// A field state passed to `requiredContextsOfField`.
#[derive(Clone, Copy, Debug)]
pub enum FieldStateRef<'s> {
    Object(&'s ObjectTypeFieldState),
    Interface(&'s InterfaceTypeFieldState),
}

/// PERF: the types defined in each subgraph (`typeState.byGraph.has(graphId)`), each list in
/// `SupergraphState` order. `addFromEntities` and `addUnreachableTypes` loop over every type of
/// the supergraph for every subgraph; this index gives the same types in the same order.
#[derive(Debug, Default)]
pub struct TypesBySubgraph<'s> {
    by_graph_id: IndexMap<&'s str, SubgraphTypes<'s>>,
}

/// The types of one subgraph, see [`TypesBySubgraph`].
#[derive(Debug, Default)]
pub struct SubgraphTypes<'s> {
    object_types: Vec<(&'s str, &'s ObjectTypeState)>,
    scalar_types: Vec<&'s str>,
    enum_types: Vec<&'s EnumTypeState>,
    union_types: Vec<&'s UnionTypeState>,
    interface_types: Vec<&'s InterfaceTypeState>,
}

impl<'s> TypesBySubgraph<'s> {
    pub fn new(state: &'s SupergraphState) -> Self {
        let mut index = TypesBySubgraph::default();
        for (type_name, s) in &state.object_types {
            for graph_id in s.by_graph.keys() {
                index.of_mut(graph_id).object_types.push((type_name, s));
            }
        }
        for (type_name, s) in &state.scalar_types {
            for graph_id in s.by_graph.keys() {
                index.of_mut(graph_id).scalar_types.push(type_name);
            }
        }
        for s in state.enum_types.values() {
            for graph_id in s.by_graph.keys() {
                index.of_mut(graph_id).enum_types.push(s);
            }
        }
        for s in state.union_types.values() {
            for graph_id in s.by_graph.keys() {
                index.of_mut(graph_id).union_types.push(s);
            }
        }
        for s in state.interface_types.values() {
            for graph_id in s.by_graph.keys() {
                index.of_mut(graph_id).interface_types.push(s);
            }
        }
        index
    }

    fn of_mut(&mut self, graph_id: &'s str) -> &mut SubgraphTypes<'s> {
        self.by_graph_id.entry(graph_id).or_default()
    }

    /// The types of the subgraph with this id (none if it defines no type).
    pub fn of(&self, graph_id: &str) -> Option<&SubgraphTypes<'s>> {
        self.by_graph_id.get(graph_id)
    }
}

/// The resolved keys of an entity node, see `Graph::resolve_tail_keys`.
#[derive(Clone)]
struct TailKeys<'s> {
    is_object: bool,
    keys: Rc<[Rc<Selection<'s>>]>,
}

/// The edges of one head returned by the `*EdgesOfHead` lookups.
pub type EdgeList = SmallVec<[EdgeId; 8]>;

/// An edge of `indirectEdgesOfHead` with what the path finder filters it on, so skipping one
/// reads only this entry and not the edge and its nodes.
#[derive(Clone, Copy, Debug)]
pub struct IndirectEdge {
    pub edge: EdgeId,
    /// The tail's graph, with [`ABSTRACT_EDGE`].
    tail: u32,
    /// The id of the move's key fields ([`Selection::id`]), [`NO_KEY`] for a move without.
    key: u32,
}

const NO_KEY: u32 = u32::MAX;

const ABSTRACT_EDGE: u32 = 1 << 31;

impl IndirectEdge {
    pub fn tail_graph(&self) -> GraphNameId {
        GraphNameId::from_index(self.tail & !ABSTRACT_EDGE)
    }

    pub fn is_abstract(&self) -> bool {
        self.tail & ABSTRACT_EDGE != 0
    }
}

/// The indirect edges of a node with many of them (an entity in many subgraphs), arranged so a
/// walk reaches the edges into the graphs it has not visited or resolved without reading the rest.
#[derive(Debug)]
struct WideIndirectEdges {
    /// The tail graphs of the edges, a bit set over the graph names.
    tail_graphs: Box<[u64]>,
    /// How many graphs `tail_graphs` holds.
    tail_graph_count: u32,
    /// The positions of the edges, ordered by tail graph and then position.
    by_graph: Box<[u32]>,
}

/// A list of edges per node: growable lists while the graph is built, then, once it is
/// [`frozen`](Adjacency::freeze), one array with each node's list at its offset.
#[derive(Debug, Default)]
struct Adjacency {
    lists: Vec<Vec<EdgeId>>,
    /// Node `i`'s list is `items[offsets[i]..offsets[i + 1]]` once frozen.
    offsets: Vec<u32>,
    items: Vec<EdgeId>,
}

impl Adjacency {
    fn push_node(&mut self) {
        self.lists.push(Vec::new());
    }

    fn of(&self, node: usize) -> &[EdgeId] {
        if self.offsets.is_empty() {
            &self.lists[node]
        } else {
            &self.items[self.offsets[node] as usize..self.offsets[node + 1] as usize]
        }
    }

    fn list_mut(&mut self, node: usize) -> &mut Vec<EdgeId> {
        debug_assert!(self.offsets.is_empty(), "a frozen graph does not change");
        &mut self.lists[node]
    }

    fn freeze(&mut self) {
        let lists = std::mem::take(&mut self.lists);
        self.offsets = Vec::with_capacity(lists.len() + 1);
        self.items = Vec::with_capacity(lists.iter().map(Vec::len).sum());
        self.offsets.push(0);
        for list in lists {
            self.items.extend(list);
            self.offsets.push(self.items.len() as u32);
        }
    }
}

/// `field__X` of every node's `childrenIndex` once the graph is frozen: node `i`'s fields are
/// `fields[nodes[i]..nodes[i + 1]]`, sorted by field id, and field `k`'s edge positions are
/// `positions[starts[k]..starts[k + 1]]`. Empty until then (the nodes hold their own).
#[derive(Debug, Default)]
struct FieldEdges {
    nodes: Vec<u32>,
    fields: Vec<u32>,
    starts: Vec<u32>,
    positions: Vec<u32>,
}

impl FieldEdges {
    fn of(&self, node: usize, field: u32) -> &[u32] {
        let fields = &self.fields[self.nodes[node] as usize..self.nodes[node + 1] as usize];
        match fields.binary_search(&field) {
            Ok(k) => {
                let k = self.nodes[node] as usize + k;
                &self.positions[self.starts[k] as usize..self.starts[k + 1] as usize]
            }
            Err(_) => &[],
        }
    }
}

/// The move of an edge `joinSubgraphs` makes: an existing edge's move, or a new one.
enum JoinMove<'s> {
    Same(MoveId),
    Entity(Rc<Selection<'s>>),
    Abstract(Rc<Selection<'s>>),
}

/// A run of [`Graph::generate_join_edges`]: a dry run only counts the edges.
struct JoinRun<'s> {
    dry: bool,
    count: usize,
    /// `(head type, field)` of the fields with an `@override` somewhere: the override passes
    /// read and change their edges, so their copies stay edges (see [`FieldCopies`]).
    overridden: IndexSet<(&'s str, u32)>,
}

/// The copies `join_subgraphs` makes of a field edge into a union or interface node `of`, by
/// head (see `Graph::field_copies_of_head`): one edge `head -(move)-> other` per other node of the type, `others` being how many nodes the
/// type had then (later ones are copies of nodes). In the head's edge list they follow its
/// other edges, the last other node's first.
///
/// PERF: they are recorded here instead of as edges (the TS adds them; on a 745-subgraph schema
/// they are 1.2M of its 1.4M edges). They go to another graph, so the path finder skips each
/// (`find_direct_paths` takes no cross-graph edge, the indirect search no field move); only
/// [`Graph::field_copy_tails`] reads them, for the errors of a field no edge resolves. The
/// copies of a field with an `@override` stay edges: the override passes change them.
#[derive(Clone, Copy, Debug)]
struct FieldCopies {
    r#move: MoveId,
    of: NodeId,
    others: u32,
}

/// Nodes with more indirect edges than this get a [`WideIndirectEdges`].
const WIDE: usize = 64;

/// `Graph`.
#[derive(Debug)]
pub struct Graph<'s> {
    warned_about_incorrect_edge: Cell<bool>,
    /// `nodesByTypeIndex` (one node per index).
    nodes: Vec<Node<'s>>,
    edges: Vec<Edge>,
    /// The data of the edges' moves.
    moves: Moves<'s>,
    /// The ignored edges (`edge.isIgnored()`), a bit per edge.
    ignored: Vec<u64>,
    /// `edge.resolvable` of every edge, recorded while walking.
    resolvability: RefCell<Resolvability<'s>>,
    /// The buffers of the searches made on this graph, reused from one search to the next
    /// (searches nest, so one per level of nesting).
    indirect_searches: RefCell<Vec<IndirectSearch>>,
    visited_contexts: RefCell<Vec<Visited>>,
    edges_by_head_type_index: Adjacency,
    field_edges: FieldEdges,
    /// `field__X` of each node's `childrenIndex` while the graph is built, sorted by field id;
    /// laid out in `field_edges` by [`Graph::freeze`].
    building_field_edges: Vec<Vec<(u32, EdgeIndexes)>>,
    /// Only read while the graph is built: [`Graph::freeze`] drops it.
    edges_by_tail_type_index: Adjacency,
    /// `indirectEdgesOfHead` of every node, laid out by [`Graph::index_indirect_edges`] once the
    /// graph is built: node `i`'s edges are `indirect_edges[indirect_edge_offsets[i]..indirect_edge_offsets[i + 1]]`.
    indirect_edges: Vec<IndirectEdge>,
    indirect_edge_offsets: Vec<u32>,
    /// Per node, its position in `wide_indirect_edges`, `u32::MAX` if it has few indirect edges.
    wide_indirect_edges_at: Vec<u32>,
    wide_indirect_edges: Vec<WideIndirectEdges>,
    /// The nodes of each type; few types have more than two (one per subgraph in the merged
    /// graph).
    type_name_to_node_indexes: IndexMap<&'s str, SmallVec<[u32; 2]>>,
    is_subgraph: bool,
    /// `idSymbol`.
    id: GraphId<'s>,
    /// `id`: the subgraph id, or the symbol's `toString()`.
    id_str: &'s str,
    /// The subgraph's index; `None` for the supergraph and merged graphs.
    index: Option<GraphIndex>,
    /// The interned graph names of the `Supergraph` this graph belongs to.
    pub graph_names: Rc<GraphNames<'s>>,
    /// The interned field names of the `Supergraph` this graph belongs to.
    field_names: Rc<FieldNames<'s>>,
    /// What the nodes created by this graph share.
    origin: Rc<GraphOrigin<'s>>,
    supergraph_state: &'s SupergraphState,
    selection_resolver: Rc<SelectionResolver<'s>>,
    ignore_inaccessible: bool,
    contexts: Option<Rc<Contexts>>,
    // When I detect a Edge<FieldMove> with override(label:), I need to store it
    // so I can later have two edges:
    //   type User { name: String @override(label: "feature") }            in subgraph A
    //   type User { name: String @override(label: "feature", from: "A") } in subgraph B
    // User/A -> (name ["feature" === true]) -> String/A
    // User/B -> (name ["feature" === false]) -> String/B
    field_edges_with_progressive_override: Vec<EdgeId>,
    // When I detect a Edge<FieldMove> with override(from:), I need to store it
    field_edges_with_override: Vec<EdgeId>,
    super_field_edges_to_apply_override: Vec<EdgeId>,
    /// The field edges `join_subgraphs` copies without storing them, see [`FieldCopies`].
    field_copies: Vec<FieldCopies>,
    /// The positions in `field_copies` of each head's copies, in the order they were made.
    field_copies_of_head: IndexMap<NodeId, SmallVec<[u32; 2]>>,
}

/// The `fromContext` of each argument of a field in a graph.
fn from_contexts_in_graph<'a>(field: FieldStateRef<'a>, graph: Option<GraphIndex>) -> Vec<Option<&'a FromContext>> {
    match field {
        FieldStateRef::Object(f) => f
            .args
            .values()
            .map(|arg| arg.by_graph.get_in(graph).and_then(|a| a.from_context.as_ref()))
            .collect(),
        FieldStateRef::Interface(f) => f
            .args
            .values()
            .map(|arg| arg.by_graph.get_in(graph).and_then(|a| a.from_context.as_ref()))
            .collect(),
    }
}

/// `{ ...providedField, typeName }`.
fn with_type_name<'s>(selection: &SelectionNode<'s>, type_name: &'s str) -> SelectionNode<'s> {
    match selection {
        SelectionNode::Field(f) => SelectionNode::Field(Field {
            type_name,
            field_name: f.field_name,
            selection_set: f.selection_set.clone(),
        }),
        SelectionNode::Fragment(f) => SelectionNode::Fragment(Fragment {
            type_name,
            selection_set: f.selection_set.clone(),
        }),
    }
}

impl<'s> Graph<'s> {
    // TS: the constructor's seven parameters, plus the port's shared `GraphNames` interner.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        _logger: &Logger,
        id: GraphId<'s>,
        index: Option<GraphIndex>,
        name: &'s str,
        supergraph_state: &'s SupergraphState,
        selection_resolver: Rc<SelectionResolver<'s>>,
        ignore_inaccessible: bool,
        contexts: Option<Rc<Contexts>>,
        graph_names: Rc<GraphNames<'s>>,
        field_names: Rc<FieldNames<'s>>,
    ) -> Self {
        let is_subgraph = match &id {
            GraphId::Subgraph(_) => true,
            other => *other != GraphId::Supergraph,
        };
        let id_str = id.as_str();
        let name_id = graph_names.intern(name);
        // keep synthetic graphs distinct in the walk, but report their original names
        let connector_origin = supergraph_state.connector_origins.get(id_str);

        Graph {
            warned_about_incorrect_edge: Cell::new(false),
            nodes: Vec::new(),
            edges: Vec::new(),
            moves: Moves::default(),
            ignored: Vec::new(),
            resolvability: RefCell::default(),
            indirect_searches: RefCell::default(),
            visited_contexts: RefCell::default(),
            edges_by_head_type_index: Adjacency::default(),
            field_edges: FieldEdges::default(),
            building_field_edges: Vec::new(),
            edges_by_tail_type_index: Adjacency::default(),
            indirect_edges: Vec::new(),
            indirect_edge_offsets: Vec::new(),
            wide_indirect_edges_at: Vec::new(),
            wide_indirect_edges: Vec::new(),
            type_name_to_node_indexes: IndexMap::default(),
            is_subgraph,
            id,
            id_str,
            index,
            graph_names,
            field_names,
            origin: Rc::new(GraphOrigin {
                id: id_str,
                index,
                name: connector_origin.map_or(name, |n| n.as_str()),
                name_id,
                is_connector: connector_origin.is_some(),
            }),
            supergraph_state,
            selection_resolver,
            ignore_inaccessible,
            contexts,
            field_edges_with_progressive_override: Vec::new(),
            field_edges_with_override: Vec::new(),
            super_field_edges_to_apply_override: Vec::new(),
            field_copies: Vec::new(),
            field_copies_of_head: IndexMap::default(),
        }
    }

    /// The node with the given id.
    pub fn node(&self, id: NodeId) -> &Node<'s> {
        &self.nodes[id.index()]
    }

    /// The edge with the given id.
    pub fn edge(&self, id: EdgeId) -> &Edge {
        &self.edges[id.index()]
    }

    /// `edge.move`.
    pub fn move_of(&self, edge: EdgeId) -> Move<'_, 's> {
        self.moves.get(self.edges[edge.index()].r#move)
    }

    /// The move with the given id.
    pub fn get_move(&self, r#move: MoveId) -> Move<'_, 's> {
        self.moves.get(r#move)
    }

    /// `edge.isIgnored()`.
    pub fn is_ignored(&self, edge: EdgeId) -> bool {
        self.ignored
            .get(edge.index() / 64)
            .is_some_and(|word| word & (1 << (edge.index() % 64)) != 0)
    }

    /// `edge.getResolvability(graphNames, labelValues)`, see [`Resolvability::get`].
    /// Buffers for a `findIndirectPaths` search; give them back with
    /// [`give_indirect_search`](Self::give_indirect_search).
    pub fn take_indirect_search(&self) -> IndirectSearch {
        self.indirect_searches.borrow_mut().pop().unwrap_or_default()
    }

    pub fn give_indirect_search(&self, mut search: IndirectSearch) {
        search.clear();
        self.indirect_searches.borrow_mut().push(search);
    }

    /// Calls `f` with an empty [`Visited`] (whose buffers are reused across calls).
    pub fn with_visited<R>(&self, f: impl FnOnce(&mut Visited) -> R) -> R {
        let mut visited = self.visited_contexts.borrow_mut().pop().unwrap_or_default();
        let start = visited.mark();
        let result = f(&mut visited);
        visited.rollback(start);
        self.visited_contexts.borrow_mut().push(visited);
        result
    }

    pub fn get_resolvability(
        &self,
        edge: EdgeId,
        visited_graphs: &GraphNameSet,
        graph_name: GraphNameId,
        label_values: &super::helpers::OverrideLabels<'s>,
    ) -> Option<EdgeResolvabilityResult<'s>> {
        self.resolvability
            .borrow()
            .get(edge, visited_graphs, graph_name, label_values)
    }

    /// `edge.setResolvable(success, graphNames, labelValues, error?)`, see [`Resolvability::set`].
    pub fn set_resolvable(
        &self,
        edge: EdgeId,
        success: bool,
        graph_names: &GraphNameSet,
        label_values: &super::helpers::OverrideLabels<'s>,
    ) -> EdgeResolvabilityResult<'s> {
        self.resolvability
            .borrow_mut()
            .set(edge, success, graph_names, label_values)
    }

    pub fn has_connectors(&self) -> bool {
        !self.supergraph_state.connector_origins.is_empty()
    }

    /// `edge.isCrossGraphEdge()`.
    pub fn is_cross_graph_edge(&self, edge: EdgeId) -> bool {
        let e = self.edge(edge);
        !self.node(e.head).same_graph(self.node(e.tail))
    }

    /// `edge.toString()`: `${head} -(${move})-> ${tail}`.
    pub fn edge_to_string(&self, edge: EdgeId) -> String {
        let e = self.edge(edge);
        format!(
            "{} -({})-> {}",
            self.node(e.head),
            self.move_of(edge),
            self.node(e.tail)
        )
    }

    /// The `FieldMove` of an edge known to be a field edge (the override lists and the
    /// field-edge index only hold field edges).
    fn field_move_of(&self, edge: EdgeId) -> &FieldMove<'s> {
        self.move_of(edge)
            .as_field()
            .expect("only field edges are indexed as field edges")
    }

    /// PERF: `types` is this subgraph's entry of [`TypesBySubgraph`]: the types for which
    /// `byGraph.has(this.id)`, in the order the TS loops visit them.
    pub fn add_unreachable_types(&mut self, types: Option<&SubgraphTypes<'s>>) -> JsResult<&mut Self> {
        if !self.is_supergraph() {
            let Some(types) = types else {
                return Ok(self);
            };

            for &(type_name, _) in &types.object_types {
                self.create_nodes_and_edges_for_type(type_name)?;
            }

            for &type_name in &types.scalar_types {
                self.create_node_for_scalar_type(type_name)?;
            }

            for &s in &types.enum_types {
                self.create_node_for_enum_type(s)?;
            }

            for &s in &types.union_types {
                self.create_node_for_union_type(s)?;
            }

            for &s in &types.interface_types {
                self.create_node_for_interface_type(s)?;
            }
        }

        Ok(self)
    }

    pub fn add_from_roots(&mut self) -> JsResult<&mut Self> {
        let state = self.supergraph_state;
        for type_name in ["Query", "Mutation", "Subscription"] {
            if let Some(type_state) = state.object_types.get(type_name) {
                if self.true_or_if_subgraph_then(|| type_state.by_graph.contains_graph(self.index)) {
                    self.create_nodes_and_edges_for_type(&type_state.name)?;
                }
            }
        }

        Ok(self)
    }

    /// Adds fields from `@interfaceObject` types.
    /// NOTE(port): the TS returns `undefined`; returning `self` changes nothing for the callers.
    pub fn add_interface_object_fields(&mut self) -> JsResult<&mut Self> {
        if self.is_subgraph {
            return Err(JsError::error("Expected to be called only on supergraph"));
        }

        let state = self.supergraph_state;

        for interface_state in state.interface_types.values() {
            if !interface_state.has_interface_object {
                // This is a regular interface, we don't need to do anything
                continue;
            }

            for implemented_by in &interface_state.implemented_by {
                let Some(object_state) = state.object_types.get(implemented_by) else {
                    return Err(JsError::error(format!(
                        "Expected object type {implemented_by} to be defined as it implements {}",
                        interface_state.name
                    )));
                };

                // If a Node is not defined, it means it's not reachable from the root as we first start from the root and add all reachable nodes
                let Some(head) = self.node_of(&object_state.name, false)? else {
                    continue;
                };

                for (interface_field_name, interface_field) in &interface_state.fields {
                    if object_state.fields.contains_key(interface_field_name.as_str()) {
                        // It already has a field with the same name, we don't need to do anything
                        continue;
                    }

                    // even though it's an object type...
                    self.create_edge_for_interface_type_field(head, interface_field)?;
                }
            }

            for (type_name, s) in &state.object_types {
                if s.by_graph.contains_graph(self.index) {
                    self.create_nodes_and_edges_for_type(type_name)?;
                }
            }
        }

        Ok(self)
    }

    /// PERF: `types` as in `add_unreachable_types`; a subgraph graph only visits its own types.
    pub fn add_from_entities(&mut self, types: Option<&SubgraphTypes<'s>>) -> JsResult<&mut Self> {
        if self.is_subgraph {
            for &(_, type_state) in types.map(|t| t.object_types.as_slice()).unwrap_or_default() {
                if type_state.is_entity {
                    self.create_nodes_and_edges_for_type(&type_state.name)?;
                }
            }
            return Ok(self);
        }

        let state = self.supergraph_state;
        for type_state in state.object_types.values() {
            if type_state.is_entity && self.true_or_if_subgraph_then(|| type_state.by_graph.contains_graph(self.index))
            {
                self.create_nodes_and_edges_for_type(&type_state.name)?;
            }
        }

        Ok(self)
    }

    /// `addSubgraph(graph)`: moves the subgraph graph's nodes (`withoutState()`) and edges here.
    pub fn add_subgraph(&mut self, graph: Graph<'s>) {
        let offset = self.nodes.len();
        let Graph {
            nodes,
            edges,
            moves,
            edges_by_head_type_index,
            ..
        } = graph;
        let shift = self.moves.append(moves);

        // `graph.nodesByTypeIndex.flat()` is in index order, so node `i` becomes `offset + i`.
        for node in nodes {
            self.add_node(node.without_state());
        }

        let mut edges: Vec<Option<Edge>> = edges.into_iter().map(Some).collect();
        for head_edges in edges_by_head_type_index.lists {
            for edge_id in head_edges {
                // A subgraph graph only adds edges with `addEdge` (no `replaceEdgeAt`), so every
                // edge is in exactly one head list.
                let mut edge = edges[edge_id.index()]
                    .take()
                    .expect("a subgraph graph edge is listed once in the head index");
                edge.head = NodeId::new(offset + edge.head.index());
                edge.tail = NodeId::new(offset + edge.tail.index());
                edge.r#move = shift(edge.r#move);
                self.add_edge(edge);
            }
        }
    }

    /// Adds an edge made by `join_subgraphs` at the end of the edge array, without indexing it;
    /// a dry run only counts it (and makes no move).
    fn emit_join_edge(&mut self, run: &mut JoinRun<'s>, head: NodeId, r#move: JoinMove<'s>, tail: NodeId) {
        run.count += 1;
        if run.dry {
            return;
        }
        let r#move = match r#move {
            JoinMove::Same(r#move) => r#move,
            JoinMove::Entity(key_fields) => self.moves.entity(key_fields),
            JoinMove::Abstract(key_fields) => self.moves.abstract_move(Some(key_fields)),
        };
        self.edges.push(Edge::new(head, r#move, tail));
    }

    fn connect_union_or_interface(
        &mut self,
        node_index: usize,
        same_type_name_node_indexes: &[u32],
        run: &mut JoinRun<'s>,
    ) {
        // `nodesByTypeIndex[nodeIndex]` holds a single node.
        let head_node = NodeId::new(node_index);
        let edges = self.edges_of_tail(head_node);

        if edges.is_empty() {
            return;
        }

        for &other_node_index in same_type_name_node_indexes {
            let other_node_index = other_node_index as usize;
            if node_index == other_node_index {
                continue;
            }

            let tail_node = NodeId::new(other_node_index);
            if head_node == tail_node {
                continue;
            }

            for &edge in &edges {
                let e = *self.edge(edge);
                if self.copied_without_edges(run, edge) {
                    continue;
                }
                self.emit_join_edge(run, e.head, JoinMove::Same(e.r#move), tail_node);
            }
        }

        // The copies recorded instead of made, once per edge (see `FieldCopies`).
        let others = same_type_name_node_indexes.len() as u32;
        if run.dry || !same_type_name_node_indexes.iter().any(|&i| i as usize != node_index) {
            return;
        }
        for &edge in &edges {
            if self.copied_without_edges(run, edge) {
                let e = *self.edge(edge);
                self.field_copies_of_head
                    .entry(e.head)
                    .or_default()
                    .push(self.field_copies.len() as u32);
                self.field_copies.push(FieldCopies {
                    r#move: e.r#move,
                    of: head_node,
                    others,
                });
            }
        }
    }

    /// Whether the copies of `edge` into the other nodes of its tail's type are recorded
    /// instead of made: a field edge whose field has no `@override`.
    fn copied_without_edges(&self, run: &JoinRun<'s>, edge: EdgeId) -> bool {
        let Move::Field(m) = self.move_of(edge) else {
            return false;
        };
        let head_type = self.node(self.edge(edge).head).type_name;
        !run.overridden.contains(&(head_type, m.field_name.id()))
    }

    /// The tails of the copies of `head`'s `field_name` edges (see [`FieldCopies`]), with
    /// their move, in the order of the head's edge list.
    pub fn field_copy_tails(
        &self,
        head: NodeId,
        field_name: FieldName<'s>,
    ) -> impl Iterator<Item = (MoveId, NodeId)> + use<'_, 's> {
        let copies = self.field_copies_of_head.get(&head).map_or(&[][..], |c| c.as_slice());
        copies
            .iter()
            .map(|&i| self.field_copies[i as usize])
            .filter(move |c| {
                self.moves
                    .get(c.r#move)
                    .as_field()
                    .is_some_and(|m| m.field_name == field_name)
            })
            .flat_map(move |c| {
                let nodes = self
                    .get_indexes_of_type(self.node(c.of).type_name)
                    .map_or(&[][..], |n| &n[..c.others as usize]);
                nodes
                    .iter()
                    .rev()
                    .map(|&i| NodeId::new(i as usize))
                    .filter(move |&n| n != c.of)
                    .map(move |n| (c.r#move, n))
            })
    }

    /// For example, if we have
    /// Subgraph 1:
    ///  type A @interfaceObject @key(fields: "id") {}
    /// Subgraph 2:
    ///  interface A {}
    ///  type B implements A {}
    /// We need to add an edge from B to A (@interfaceObject).
    ///
    /// The general idea here is to allow to move from a type that implements an interface
    /// to an @interfaceObject (or entity interface) of the same interface.
    /// The implementing type does not need to be an entity,
    /// it only needs to be able to resolve the key fields (validated by the move).
    fn connect_implementations_to_interface_objects(
        &mut self,
        type_state: NodeTypeState<'s>,
        same_type_name_node_indexes: &[u32],
        run: &mut JoinRun<'s>,
    ) -> JsResult<()> {
        let interfaces = match type_state {
            NodeTypeState::Object(ts) => &ts.interfaces,
            NodeTypeState::Interface(ts) => &ts.interfaces,
            _ => return Ok(()),
        };

        for &h in same_type_name_node_indexes {
            let head = NodeId::new(h as usize);

            for interface_name in interfaces {
                let interface_nodes = self.nodes_of(interface_name, false)?;

                if interface_nodes.is_empty() {
                    continue;
                }

                let Some(NodeTypeState::Interface(interface_type_state)) = self.node(interface_nodes[0]).type_state
                else {
                    continue;
                };

                if !interface_type_state.has_interface_object {
                    continue;
                }

                for &interface_node in &interface_nodes {
                    let node = self.node(interface_node);
                    let Some(NodeTypeState::Interface(interface_state)) = node.type_state else {
                        return Err(JsError::error(format!(
                            "Expected interfaceNode {} to be an interface",
                            node
                        )));
                    };

                    let keys = match interface_state.by_graph.get_in(node.graph_index()).map(|g| &g.keys) {
                        Some(keys) if !keys.is_empty() => keys,
                        _ => continue,
                    };

                    for key in keys {
                        if !key.resolvable {
                            continue;
                        }

                        let key_fields = self.selection_resolver.resolve(interface_name, &key.fields)?;
                        self.emit_join_edge(run, head, JoinMove::Abstract(key_fields), interface_node);
                    }
                }
            }
        }

        Ok(())
    }

    /// Connects the entity node to the other nodes of its type, one edge per resolvable key of
    /// the other node. `tail_keys` holds each node's keys once resolved, so a node's keys are
    /// parsed once and shared by every edge into it.
    fn connect_entities(
        &mut self,
        node_index: usize,
        same_type_name_node_indexes: &[u32],
        tail_keys: &mut [Option<TailKeys<'s>>],
        run: &mut JoinRun<'s>,
    ) -> JsResult<()> {
        let head_node = NodeId::new(node_index);

        for &other_node_index in same_type_name_node_indexes {
            let other_node_index = other_node_index as usize;
            if node_index == other_node_index {
                continue;
            }

            let tail_node = NodeId::new(other_node_index);
            let keys = match &tail_keys[other_node_index] {
                Some(keys) => keys.clone(),
                None => {
                    let keys = self.resolve_tail_keys(tail_node)?;
                    tail_keys[other_node_index] = Some(keys.clone());
                    keys
                }
            };

            for key_fields in keys.keys.iter() {
                let r#move = if keys.is_object {
                    JoinMove::Entity(key_fields.clone())
                } else {
                    JoinMove::Abstract(key_fields.clone())
                };
                self.emit_join_edge(run, head_node, r#move, tail_node);
            }
        }

        Ok(())
    }

    /// The resolvable keys an entity move into `tail` can use, best scored first (none if the
    /// tail's type is not an entity).
    fn resolve_tail_keys(&self, tail_node: NodeId) -> JsResult<TailKeys<'s>> {
        let tail = self.node(tail_node);

        // `"isEntity" in tailNode.typeState`: objects and interfaces.
        let (is_entity, keys, is_object) = match tail.type_state {
            Some(NodeTypeState::Object(ts)) => (
                ts.is_entity,
                ts.by_graph.get_in(tail.graph_index()).map(|g| g.keys.as_slice()),
                true,
            ),
            Some(NodeTypeState::Interface(ts)) => (
                ts.is_entity,
                ts.by_graph.get_in(tail.graph_index()).map(|g| g.keys.as_slice()),
                false,
            ),
            _ => (false, None, false),
        };

        if !is_entity {
            return Ok(TailKeys {
                is_object,
                keys: Rc::from([]),
            });
        }

        let mut keys: Vec<_> = keys.map(|k| k.iter().collect()).unwrap_or_default();
        keys.sort_by_key(|a| score_key_fields(&a.fields));

        let keys = keys
            .into_iter()
            .filter(|key| key.resolvable)
            .map(|key| self.selection_resolver.resolve(tail.type_name, &key.fields))
            .collect::<JsResult<Rc<[_]>>>()?;
        Ok(TailKeys { is_object, keys })
    }

    /// `edgesByHeadTypeIndex[head.index][index]`, throwing `Expected edge to be defined` when
    /// it is missing.
    fn head_edge_at(&self, head: NodeId, index: usize) -> JsResult<EdgeId> {
        self.edges_by_head_type_index
            .of(head.index())
            .get(index)
            .copied()
            .ok_or_else(|| JsError::error("Expected edge to be defined"))
    }

    fn add_provided_interface_fields(
        &mut self,
        head: NodeId,
        provided_fields: &[SelectionNode<'s>],
        queue: &mut Vec<ProvidedFieldsQueueItem<'s>>,
    ) -> JsResult<()> {
        let head_type_name = self.node(head).type_name;
        let abstract_indexes = self.node(head).abstract_edge_indexes.clone();
        if abstract_indexes.is_empty() {
            return Err(JsError::error("Expected abstract indexes to be defined"));
        }

        let mut interface_fields: Vec<SelectionNode<'s>> = Vec::new();

        let mut fields_by_type: IndexMap<&'s str, Vec<SelectionNode<'s>>> = IndexMap::default();

        for provided_field in provided_fields {
            if provided_field.type_name() == head_type_name {
                interface_fields.push(provided_field.clone());
                continue;
            }

            fields_by_type
                .entry(provided_field.type_name())
                .or_default()
                .push(provided_field.clone());
        }

        let has_fragments = !fields_by_type.is_empty();
        for (type_name, provided_fields) in fields_by_type {
            let mut found: Option<(usize, EdgeId)> = None;
            for index in abstract_indexes.iter().map(|&i| i as usize) {
                let potential_edge = self.head_edge_at(head, index)?;

                if self.node(self.edge(potential_edge).tail).type_name == type_name {
                    found = Some((index, potential_edge));
                    break;
                }
            }

            let Some((edge_index, edge)) = found else {
                return Err(JsError::error(format!(
                    "Expected an abstract edge matching \"{type_name}\" to be defined"
                )));
            };

            let (edge_head, edge_tail, edge_move) = {
                let e = self.edge(edge);
                (e.head, e.tail, e.r#move)
            };
            let new_tail = self.duplicate_node(edge_tail);
            let new_edge = self.push_edge(Edge::new(edge_head, edge_move, new_tail));
            self.replace_edge_at(edge_head.index(), edge_tail.index(), new_edge, edge_index);

            queue.push(ProvidedFieldsQueueItem {
                head: new_tail,
                provided_fields,
            });
        }

        // NOTE(port): upstream copies every type again for the interface's own fields, which loses the ones
        // from its fragment. a connector's fragments list everything that a type provides
        if interface_fields.is_empty() || (has_fragments && self.node(head).graph().is_connector) {
            return Ok(());
        }

        for index in abstract_indexes.iter().map(|&i| i as usize) {
            let edge = self.head_edge_at(head, index)?;

            assert_abstract_edge(self, edge)?;

            if self.is_cross_graph_edge(edge) {
                continue;
            }

            let (edge_head, edge_tail) = {
                let e = self.edge(edge);
                (e.head, e.tail)
            };
            let new_tail = self.duplicate_node(edge_tail);
            let r#move = self.moves.abstract_move(None);
            let new_edge = self.push_edge(Edge::new(edge_head, r#move, new_tail));
            self.replace_edge_at(edge_head.index(), edge_tail.index(), new_edge, index);

            let new_tail_type_name = self.node(new_tail).type_name;
            queue.push(ProvidedFieldsQueueItem {
                head: new_tail,
                provided_fields: interface_fields
                    .iter()
                    .map(|f| with_type_name(f, new_tail_type_name))
                    .collect(),
            });
        }

        Ok(())
    }

    fn add_provided_union_fields(
        &mut self,
        head: NodeId,
        provided_fields: &[SelectionNode<'s>],
        queue: &mut Vec<ProvidedFieldsQueueItem<'s>>,
    ) -> JsResult<()> {
        let abstract_indexes = self.node(head).abstract_edge_indexes.clone();
        if abstract_indexes.is_empty() {
            return Err(JsError::error("Expected abstract indexes to be defined"));
        }

        let mut fields_by_type: IndexMap<&'s str, Vec<SelectionNode<'s>>> = IndexMap::default();

        for provided_field in provided_fields {
            let SelectionNode::Fragment(fragment) = provided_field else {
                return Err(JsError::error(
                    "Selection on union must be fragment. Received \"field\".",
                ));
            };

            fields_by_type
                .entry(fragment.type_name)
                .or_default()
                .extend(fragment.selection_set.iter().cloned());
        }

        for (type_name, provided_fields) in fields_by_type {
            let mut found: Option<(usize, EdgeId)> = None;
            for index in abstract_indexes.iter().map(|&i| i as usize) {
                // NOTE(port): the TS reads `potentialEdge.tail` without a check; a missing edge
                // would be a TypeError.
                let Some(&potential_edge) = self.edges_by_head_type_index.of(head.index()).get(index) else {
                    return Err(JsError::type_error(
                        "Cannot read properties of undefined (reading 'tail')",
                    ));
                };

                if self.node(self.edge(potential_edge).tail).type_name == type_name {
                    found = Some((index, potential_edge));
                    break;
                }
            }

            let Some((edge_index, edge)) = found else {
                return Err(JsError::error(format!(
                    "Expected an abstract edge matching \"{type_name}\" to be defined"
                )));
            };

            let (edge_head, edge_tail, edge_move) = {
                let e = self.edge(edge);
                (e.head, e.tail, e.r#move)
            };
            let new_tail = self.duplicate_node(edge_tail);
            let new_edge = self.push_edge(Edge::new(edge_head, edge_move, new_tail));
            self.replace_edge_at(edge_head.index(), edge_tail.index(), new_edge, edge_index);

            queue.push(ProvidedFieldsQueueItem {
                head: new_tail,
                provided_fields,
            });
        }

        Ok(())
    }

    fn add_provided_field(
        &mut self,
        head: NodeId,
        provided_field: &SelectionNode<'s>,
        queue: &mut Vec<ProvidedFieldsQueueItem<'s>>,
    ) -> JsResult<()> {
        let provided_field = match provided_field {
            // As we only need to check if all fields are reachable from the head, we can ignore __typename
            SelectionNode::Field(f) if f.field_name.as_str() == "__typename" => return Ok(()),
            SelectionNode::Fragment(fragment) => {
                queue.push(ProvidedFieldsQueueItem {
                    head,
                    provided_fields: fragment.selection_set.clone(),
                });
                return Ok(());
            }
            SelectionNode::Field(f) => f,
        };

        let indexes = match self.field_edge_positions(head, provided_field.field_name) {
            indexes if !indexes.is_empty() => EdgeIndexes::from_slice(indexes),
            _ => {
                let type_state = self.node(head).type_state;
                if matches!(type_state, Some(NodeTypeState::Object(_))) {
                    return Err(JsError::error(format!(
                        "Expected indexes to be defined: {}.{}",
                        provided_field.type_name, provided_field.field_name
                    )));
                } else {
                    return Err(JsError::error(format!(
                        "Expected {}.{} to be point to an object type, other kinds are not supported (received: {})",
                        provided_field.type_name,
                        provided_field.field_name,
                        type_state.map(|t| t.kind()).unwrap_or("undefined")
                    )));
                }
            }
        };

        for index in indexes.iter().map(|&i| i as usize) {
            let edge = self.head_edge_at(head, index)?;

            assert_field_edge(self, edge)?;

            if self.is_cross_graph_edge(edge) {
                continue;
            }

            let (edge_head, edge_tail) = {
                let e = self.edge(edge);
                (e.head, e.tail)
            };
            let field_move = self.field_move_of(edge).clone();
            let new_tail = self.duplicate_node(edge_tail);
            let required_contexts = field_move.required_contexts().clone();
            let r#move = self.moves.field(FieldMove::new(
                field_move.type_name,
                field_move.field_name,
                field_move.requires().cloned(),
                field_move.provides().cloned(),
                None,
                true,
                required_contexts,
            ));
            let new_edge = self.push_edge(Edge::new(edge_head, r#move, new_tail));
            self.replace_edge_at(edge_head.index(), edge_tail.index(), new_edge, index);

            if let Some(selection_set) = &provided_field.selection_set {
                // NOTE(port): upstream loses the @provides marker below the first level
                if self.has_connectors() {
                    self.nodes[new_tail.index()].path_local = true;
                }
                queue.push(ProvidedFieldsQueueItem {
                    head: new_tail,
                    provided_fields: selection_set.clone(),
                });
            }
        }

        Ok(())
    }

    /// The edges `joinSubgraphs` connects the subgraphs with, in the order the TS makes them,
    /// given to [`Self::emit_join_edge`].
    fn generate_join_edges(&mut self, tail_keys: &mut [Option<TailKeys<'s>>], run: &mut JoinRun<'s>) -> JsResult<()> {
        for i in 0..self.nodes.len() {
            let type_node = NodeId::new(i);
            let Some(type_state) = self.node(type_node).type_state else {
                continue;
            };

            let Some(other_nodes_indexes) = self.get_indexes_of_type(self.node(type_node).type_name).cloned() else {
                continue;
            };

            let is_entity = match type_state {
                NodeTypeState::Object(ts) => ts.is_entity,
                NodeTypeState::Interface(ts) => ts.is_entity,
                _ => false,
            };

            if is_entity {
                self.connect_entities(i, &other_nodes_indexes, tail_keys, run)?;

                self.connect_implementations_to_interface_objects(type_state, &other_nodes_indexes, run)?;
            } else if matches!(type_state, NodeTypeState::Object(_)) {
                // Non-entity object types can still jump to an @interfaceObject
                // (as long as they can resolve its key fields), e.g.
                // Subgraph 1:
                //  interface A { id: ID! }
                //  type B implements A { id: ID! }
                // Subgraph 2:
                //  type A @interfaceObject @key(fields: "id") { id: ID! other: String }
                self.connect_implementations_to_interface_objects(type_state, &other_nodes_indexes, run)?;
            } else if matches!(type_state, NodeTypeState::Union(_) | NodeTypeState::Interface(_)) {
                self.connect_union_or_interface(i, &other_nodes_indexes, run);
            }
        }

        Ok(())
    }

    pub fn join_subgraphs(&mut self) -> JsResult<&mut Self> {
        // for each entity type, we want to assign one entity node to a matching entity node in other subgraphs
        // for each interface type, we want to assign one interface node to a matching interface node in other subgraphs
        //
        // PERF: the TS collects the new edges, then adds them last to first. Here a dry run counts
        // them first (resolving the same keys, so it throws what the TS throws, where it
        // throws), the edge array grows once to fit them, and the second run writes them at its
        // end; that region is reversed and indexed in order, which gives each edge the id and
        // the places in the indexes the TS gives it. No list of edges is held on the side.
        let mut tail_keys: Vec<Option<TailKeys<'s>>> = vec![None; self.nodes.len()];
        let overridden: IndexSet<(&'s str, u32)> = self
            .field_edges_with_progressive_override
            .iter()
            .chain(&self.field_edges_with_override)
            .map(|&edge| {
                (
                    self.node(self.edge(edge).head).type_name,
                    self.field_move_of(edge).field_name.id(),
                )
            })
            .collect();
        let mut dry = JoinRun {
            dry: true,
            count: 0,
            overridden,
        };
        self.generate_join_edges(&mut tail_keys, &mut dry)?;
        // The `@provides` rewiring below adds a few more edges (copies of nodes' edges); the
        // headroom keeps them from doubling the whole array.
        self.edges.reserve_exact(dry.count + dry.count / 32 + 1024);
        let start = self.edges.len();
        let mut run = JoinRun {
            dry: false,
            count: 0,
            overridden: dry.overridden,
        };
        self.generate_join_edges(&mut tail_keys, &mut run)?;
        debug_assert_eq!(run.count, dry.count, "the dry run counts every edge");
        drop(tail_keys);
        self.edges[start..].reverse();
        for id in start..self.edges.len() {
            self.index_edge(EdgeId::new(id));
        }

        // iterate over all edges
        let head_edges_length = self.nodes.len();
        for head_index in 0..head_edges_length {
            let edges_length = self.edges_by_head_type_index.of(head_index).len();
            for edge_index in 0..edges_length {
                let edge = self.edges_by_head_type_index.of(head_index)[edge_index];

                // if it's a cross-graph edge, we don't want to resolve it
                if self.is_cross_graph_edge(edge) {
                    continue;
                }

                // ignore non-field edges
                let Some(provides) = self.move_of(edge).as_field().and_then(|m| m.provides().cloned()) else {
                    continue;
                };

                // find field edges that are provided and mark them as resolvable.
                // if they are not available, create them
                let (edge_head, edge_tail, edge_move) = {
                    let e = self.edge(edge);
                    (e.head, e.tail, e.r#move)
                };
                let new_tail = self.duplicate_node(edge_tail);
                let new_edge = self.push_edge(Edge::new(edge_head, edge_move, new_tail));
                self.replace_edge_at(head_index, edge_tail.index(), new_edge, edge_index);

                let mut queue: Vec<ProvidedFieldsQueueItem<'s>> = vec![ProvidedFieldsQueueItem {
                    head: new_tail,
                    provided_fields: provides.selection_set.clone(),
                }];

                while let Some(item) = queue.pop() {
                    let ProvidedFieldsQueueItem { head, provided_fields } = item;

                    match self.node(head).type_state {
                        Some(NodeTypeState::Interface(_)) => {
                            self.add_provided_interface_fields(head, &provided_fields, &mut queue)?;
                            continue;
                        }
                        Some(NodeTypeState::Union(_)) => {
                            self.add_provided_union_fields(head, &provided_fields, &mut queue)?;
                            continue;
                        }
                        _ => {}
                    }

                    for provided_field in &provided_fields {
                        self.add_provided_field(head, provided_field, &mut queue)?;
                    }
                }
            }
        }

        Ok(self)
    }

    pub fn add_overridden_fields(&mut self) -> JsResult<&mut Self> {
        if self.is_supergraph() {
            let state = self.supergraph_state;
            for super_field_edge in self.super_field_edges_to_apply_override.clone() {
                // We need to look for field states in graphs
                // and add two edges (override: on and off)
                // when a label is available
                let (type_name, field_name) = {
                    let m = self.field_move_of(super_field_edge);
                    (m.type_name, m.field_name)
                };
                let (head, tail) = {
                    let e = self.edge(super_field_edge);
                    (e.head, e.tail)
                };
                let Some(object_type_state) = state.object_types.get(type_name) else {
                    return Err(JsError::error("Expected to find object type state"));
                };

                let Some(field_state) = object_type_state.fields.get(field_name.as_str()) else {
                    return Err(JsError::error("Expected to find field state"));
                };

                if !is_truthy_str(&field_state.details().override_label) {
                    return Err(JsError::error("Expected a label on a field"));
                }

                for field_state_in_graph in field_state.by_graph.values() {
                    if is_truthy_str(&field_state_in_graph.override_label())
                        && is_truthy_str(&field_state_in_graph.r#override())
                    {
                        let from_graph_id = field_state_in_graph
                            .r#override()
                            .and_then(|graph_name| self.graph_name_to_id(graph_name));
                        let Some(from_graph_id) = from_graph_id.filter(|id| !id.is_empty()) else {
                            // Looks like there is no such graph, we ignore it
                            continue;
                        };

                        // When the label is on, use the field with `@override(from:)`
                        self.update_override(
                            super_field_edge,
                            FieldMoveOverride {
                                label: field_state_in_graph.override_label(),
                                value: true,
                                from_graph_id: Some(from_graph_id),
                            },
                        )?;

                        // When the label is off, use the other field
                        let r#move = self.moves.field(FieldMove::new(
                            type_name,
                            field_name,
                            None,
                            None,
                            Some(FieldMoveOverride {
                                label: field_state_in_graph.override_label(),
                                value: false,
                                from_graph_id: None,
                            }),
                            false,
                            ContextMask::zero(),
                        ));
                        self.add_edge(Edge::new(head, r#move, tail));
                    }
                }
            }
            return Ok(self);
        }

        if !self.is_merged_graph() {
            return Err(JsError::error("Expected to be called only on merged graph"));
        }

        for field_with_override in self.field_edges_with_progressive_override.clone() {
            let (head_type_name, field_name, from_graph_id) = {
                let m = self.field_move_of(field_with_override);
                let Some(r#override) = m.r#override() else {
                    return Err(JsError::error("Expected edge.move.override to be defined"));
                };

                let from_graph_id = match r#override.from_graph_id {
                    Some(id) if !id.is_empty() => id,
                    // This edge is the source of the override,
                    // it should contain the `@override(from:)` argument
                    _ => return Err(JsError::error("Expected fromGraphId to be defined")),
                };

                (
                    self.node(self.edge(field_with_override).head).type_name,
                    m.field_name,
                    from_graph_id,
                )
            };

            let nodes = self.nodes_of(head_type_name, true)?;
            for node in nodes {
                if self.node(node).graph_id() != from_graph_id {
                    // We're not in the right graph
                    continue;
                }

                let field_edges = self.field_edges_of_head(node, field_name);
                for field_edge in field_edges {
                    if self.field_move_of(field_edge).provided {
                        // We don't want to override provided fields
                        continue;
                    }

                    // `fieldWithOverride.move.override` is read again for every edge, as in TS
                    // (the edge itself may have been updated by this loop).
                    let (label, value) = match self.field_move_of(field_with_override).r#override() {
                        Some(o) => (o.label, o.value),
                        None => {
                            return Err(JsError::type_error("Cannot read properties of null (reading 'label')"));
                        }
                    };

                    self.update_override(
                        field_edge,
                        FieldMoveOverride {
                            label,
                            // we negate the value, because we want to have 2 possible values
                            // for a given progressive override
                            value: !value,
                            from_graph_id: None,
                        },
                    )?;
                }
            }
        }

        for field_with_override in self.field_edges_with_override.clone() {
            let (head_type_name, field_name, from_graph_id) = {
                let m = self.field_move_of(field_with_override);
                let Some(r#override) = m.r#override() else {
                    return Err(JsError::error("Expected edge.move.override to be defined"));
                };

                let from_graph_id = match r#override.from_graph_id {
                    Some(id) if !id.is_empty() => id,
                    // This edge is the source of the override,
                    // it should contain the `@override(from:)` argument
                    _ => return Err(JsError::error("Expected fromGraphId to be defined")),
                };

                (
                    self.node(self.edge(field_with_override).head).type_name,
                    m.field_name,
                    from_graph_id,
                )
            };

            let nodes = self.nodes_of(head_type_name, true)?;
            for node in nodes {
                if self.node(node).graph_id() != from_graph_id {
                    // We're not in the right graph
                    continue;
                }

                let field_edges = self.field_edges_of_head(node, field_name);
                for field_edge in field_edges {
                    if self.field_move_of(field_edge).provided {
                        // We don't want to override provided fields
                        continue;
                    }

                    self.ignore_edge(field_edge);
                }
            }
        }

        Ok(self)
    }

    /// `edge.updateOverride(override)`. Throws when the move is not a field move. The edge gets a
    /// move of its own, so the edges sharing its move keep theirs.
    fn update_override(&mut self, edge: EdgeId, r#override: FieldMoveOverride<'s>) -> JsResult<()> {
        let Some(m) = self.move_of(edge).as_field() else {
            return Err(JsError::error(format!(
                "Expected move to be FieldMove, but got {}",
                self.move_of(edge)
            )));
        };
        let mut m = m.clone();
        m.set_override(r#override);
        self.edges[edge.index()].r#move = self.moves.field(m);
        Ok(())
    }

    fn duplicate_node(&mut self, original_node: NodeId) -> NodeId {
        let (type_name, type_state, origin) = {
            let n = self.node(original_node);
            (n.type_name, n.type_state, n.graph().clone())
        };
        let new_node = self.create_node(type_name, type_state, origin);

        for edge in self.edges_of_head(original_node) {
            let e = self.edge(edge);
            let new_edge = Edge::new(new_node, e.r#move, e.tail);
            self.add_edge(new_edge);
        }
        // The copies of its edges follow them, as the copies' copies would.
        if let Some(copies) = self.field_copies_of_head.get(&original_node).cloned() {
            // The records are shared: only the head differs.
            self.field_copies_of_head.insert(new_node, copies);
        }

        new_node
    }

    fn replace_edge_at(&mut self, head_index: usize, tail_index: usize, new_edge: EdgeId, edge_index: usize) {
        self.edges_by_head_type_index.list_mut(head_index)[edge_index] = new_edge;

        let tail_edges = self.edges_by_tail_type_index.list_mut(tail_index);
        tail_edges.retain(|&edge| edge != new_edge);
        tail_edges.push(new_edge);
    }

    pub fn graph_name_to_id(&self, graph_name: &str) -> Option<&'s str> {
        let state = self.supergraph_state;
        state
            .subgraphs
            .iter()
            .find(|(_, subgraph_state)| subgraph_state.graph.name == graph_name)
            .map(|(id, _)| id.as_str())
    }

    /// `nodeOf(typeName, failIfMissing = true)`: throws when missing (if `fail_if_missing`) or
    /// when the type has more than one node.
    pub fn node_of(&self, type_name: &str, fail_if_missing: bool) -> JsResult<Option<NodeId>> {
        let Some(indexes) = self.get_indexes_of_type(type_name) else {
            if fail_if_missing {
                return Err(JsError::error(format!(
                    "Expected TypeNode({type_name}) to be inserted first in graph {}",
                    self.id_str
                )));
            }

            return Ok(None);
        };

        if indexes.len() > 1 {
            return Err(JsError::error(format!(
                "Expected only one node for {type_name} in graph {}",
                self.id_str
            )));
        }

        Ok(Some(NodeId::new(indexes[0] as usize)))
    }

    /// `nodesOf(typeName, failIfMissing = true)`.
    pub fn nodes_of(&self, type_name: &str, fail_if_missing: bool) -> JsResult<Vec<NodeId>> {
        let Some(indexes) = self.get_indexes_of_type(type_name) else {
            if fail_if_missing {
                return Err(JsError::error(format!(
                    "Expected TypeNode({type_name}) to be inserted first in graph {}",
                    self.id_str
                )));
            }

            return Ok(Vec::new());
        };

        Ok(indexes.iter().map(|&i| NodeId::new(i as usize)).collect())
    }

    /// `getSameGraphEdgesOfIndex(head, indexes, kind)`: the edges at these positions of the
    /// head's edge list that are not ignored and stay in the head's graph.
    /// NOTE(port): the TS throws `Expected edge to be defined at index X` for a position without
    /// an edge. Positions are recorded as edges are appended to the head's list, which never
    /// shrinks, so every position has an edge.
    fn same_graph_edges<'a, I>(&'a self, head: NodeId, indexes: I) -> impl Iterator<Item = EdgeId> + use<'a, 's, I>
    where
        I: Iterator<Item = (u32, &'static str)> + 'a,
    {
        let head_graph = self.node(head).graph_name_id();
        let head_edges = self.edges_by_head_type_index.of(head.index());
        indexes.filter_map(move |(i, kind)| {
            let edge = head_edges[i as usize];
            if self.is_ignored(edge) {
                return None;
            }
            let e = self.edge(edge);

            if self.node(e.head).graph_name_id() == head_graph {
                return Some(edge);
            }

            if !self.warned_about_incorrect_edge.get() {
                // NOTE(port): `console.error` in TS.
                eprintln!(
                    "Expected edge to be in the same graph as head ({kind}){}",
                    self.edge_to_string(edge)
                );
                self.warned_about_incorrect_edge.set(true);
            }
            None
        })
    }

    /// The positions of the field's edges in the head's edge list.
    fn field_edge_positions(&self, head: NodeId, field_name: FieldName<'_>) -> &[u32] {
        if self.field_edges.nodes.is_empty() {
            let fields = &self.building_field_edges[head.index()];
            match fields.binary_search_by_key(&field_name.id(), |(id, _)| *id) {
                Ok(i) => &fields[i].1,
                Err(_) => &[],
            }
        } else {
            self.field_edges.of(head.index(), field_name.id())
        }
    }

    pub fn field_edges_of_head(&self, head: NodeId, field_name: FieldName<'_>) -> EdgeList {
        let indexes = self.field_edge_positions(head, field_name);
        self.same_graph_edges(head, indexes.iter().map(|&i| (i, "field")))
            .collect()
    }

    pub fn abstract_edges_of_head(&self, head: NodeId) -> EdgeList {
        let indexes = &self.node(head).abstract_edge_indexes;
        self.same_graph_edges(head, indexes.iter().map(|&i| (i, "abstract")))
            .collect()
    }

    /// `indirectEdgesOfHead(head)`: the cross-graph edges, then the abstract edges that are not
    /// cross-graph edges too (`.filter((edge, i, all) => all.indexOf(edge) === i)`).
    /// Both position lists are increasing and an edge has one position in the head's list, so
    /// an abstract edge is a duplicate exactly when its position is a cross-graph one.
    ///
    /// The cross-graph positions are those whose edge goes to another graph (`cross-graph__X`
    /// of `childrenIndex`, recorded as edges are added; an edge replaced at a position goes to a
    /// copy of the same node, so the position stays one).
    fn scan_indirect_edges(&self, head: NodeId) -> impl Iterator<Item = EdgeId> + use<'_, 's> {
        let node = self.node(head);
        let cross_graph: EdgeIndexes = self
            .edges_by_head_type_index
            .of(head.index())
            .iter()
            .enumerate()
            .filter(|&(_, &edge)| !self.node(self.edge(edge).tail).same_graph(node))
            .map(|(i, _)| i as u32)
            .collect();
        let abstract_only = node
            .abstract_edge_indexes
            .iter()
            .filter(|i| cross_graph.binary_search(i).is_err())
            .map(|&i| (i, "abstract"));
        let abstract_only: EdgeIndexes = abstract_only.map(|(i, _)| i).collect();
        self.same_graph_edges(
            head,
            cross_graph
                .into_iter()
                .map(|i| (i, "cross-graph"))
                .chain(abstract_only.into_iter().map(|i| (i, "abstract"))),
        )
    }

    /// The indirect edges the path finder can take from `head`: those of
    /// [`scan_indirect_edges`](Self::scan_indirect_edges) without the field moves. Both of its
    /// searches skip a field move (one looks for entity and abstract moves, the other for
    /// abstract ones), so they are left out of the index instead. They are most of the
    /// cross-graph edges: `join_subgraphs` copies every field edge into a union or interface to
    /// the type's node in each other subgraph.
    fn path_finder_indirect_edges(&self, head: NodeId) -> impl Iterator<Item = EdgeId> + use<'_, 's> {
        self.scan_indirect_edges(head)
            .filter(|&edge| !self.edge(edge).r#move.is_field())
    }

    /// Lays out `indirectEdgesOfHead` of every node, without its field moves (see
    /// [`Graph::indirect_edges_of_head`]). Called once the graph is frozen.
    pub fn index_indirect_edges(&mut self) {
        // Counted first, so the array is made at its size instead of growing to it.
        let count: usize = (0..self.nodes.len())
            .map(|i| self.path_finder_indirect_edges(NodeId::new(i)).count())
            .sum();
        let mut edges = Vec::with_capacity(count);
        let mut offsets = Vec::with_capacity(self.nodes.len() + 1);
        offsets.push(0);
        for i in 0..self.nodes.len() {
            edges.extend(self.path_finder_indirect_edges(NodeId::new(i)).map(|edge| {
                let e = self.edge(edge);
                let tail_graph = self.node(e.tail).graph_name_id().index() as u32;
                debug_assert!(tail_graph < ABSTRACT_EDGE);
                IndirectEdge {
                    edge,
                    tail: tail_graph | if is_abstract_edge(e) { ABSTRACT_EDGE } else { 0 },
                    key: self.move_of(edge).key_fields().map_or(NO_KEY, |k| k.id()),
                }
            }));
            offsets.push(edges.len() as u32);
        }

        let words = self.graph_names.len().div_ceil(64);
        let mut wide_at = Vec::with_capacity(self.nodes.len());
        let mut wide = Vec::new();
        for range in offsets.windows(2) {
            let node_edges = &edges[range[0] as usize..range[1] as usize];
            if node_edges.len() <= WIDE {
                wide_at.push(u32::MAX);
                continue;
            }
            let mut tail_graphs = vec![0u64; words].into_boxed_slice();
            for e in node_edges {
                tail_graphs[e.tail_graph().index() / 64] |= 1 << (e.tail_graph().index() % 64);
            }
            let mut by_graph: Box<[u32]> = (0..node_edges.len() as u32).collect();
            by_graph.sort_by_key(|&p| (node_edges[p as usize].tail_graph().index(), p));
            wide_at.push(wide.len() as u32);
            let tail_graph_count = tail_graphs.iter().map(|w| w.count_ones()).sum();
            wide.push(WideIndirectEdges {
                tail_graphs,
                tail_graph_count,
                by_graph,
            });
        }

        edges.shrink_to_fit();
        self.indirect_edges = edges;
        self.indirect_edge_offsets = offsets;
        self.wide_indirect_edges_at = wide_at;
        self.wide_indirect_edges = wide;
    }

    /// Ends the building of the graph: the lists only read while building are dropped, the head
    /// lists are laid out in one array, and the arrays lose their spare capacity. The walk reads
    /// a frozen graph.
    ///
    /// PERF: this is the peak of a composition's memory, so what is dropped or shrunk goes
    /// first, and every new array is made at its size.
    pub fn freeze(&mut self) {
        self.edges_by_tail_type_index = Adjacency::default();
        self.nodes.shrink_to_fit();
        self.edges.shrink_to_fit();
        self.moves.shrink_to_fit();
        self.ignored.shrink_to_fit();
        self.type_name_to_node_indexes.shrink_to_fit();
        self.edges_by_head_type_index.freeze();
        let field_edges = &mut self.field_edges;
        let (fields, positions) = self
            .building_field_edges
            .iter()
            .flatten()
            .fold((0, 0), |(f, p), (_, positions)| (f + 1, p + positions.len()));
        field_edges.nodes.reserve_exact(self.nodes.len() + 1);
        field_edges.fields.reserve_exact(fields);
        field_edges.starts.reserve_exact(fields + 1);
        field_edges.positions.reserve_exact(positions);
        field_edges.nodes.push(0);
        field_edges.starts.push(0);
        for fields in std::mem::take(&mut self.building_field_edges) {
            for (field, positions) in fields {
                field_edges.fields.push(field);
                field_edges.positions.extend(positions);
                field_edges.starts.push(field_edges.positions.len() as u32);
            }
            field_edges.nodes.push(field_edges.fields.len() as u32);
        }
        let edges = self.edges.len();
        self.resolvability.get_mut().reserve_edges(edges);
    }

    /// Fills `out` with the positions in `indirect_edges_of_head(head)` of the edges whose tail
    /// graph is in neither `a` nor `b` and whose key fields are none of `visited_keys`, in order.
    pub fn indirect_edges_outside(
        &self,
        head: NodeId,
        a: &GraphNameSet,
        b: &GraphNameSet,
        visited_keys: &[u32],
        out: &mut Vec<u32>,
    ) {
        out.clear();
        let edges = self.indirect_edges_of_head(head);
        let Some(wide) = self
            .wide_indirect_edges
            .get(self.wide_indirect_edges_at[head.index()] as usize)
        else {
            out.extend((0..edges.len() as u32).filter(|&p| {
                let e = &edges[p as usize];
                !a.contains(e.tail_graph()) && !b.contains(e.tail_graph()) && !visited_keys.contains(&e.key)
            }));
            return;
        };

        // Bit `g % 64` of word `g / 64`: graph `g` has an edge here and is in neither set.
        let open: SmallVec<[u64; 16]> = wide
            .tail_graphs
            .iter()
            .enumerate()
            .map(|(w, &tails)| tails & !a.word(w) & !b.word(w))
            .collect();
        // Most graphs open (early in a search): one pass in order is cheaper than gathering.
        if open.iter().map(|w| w.count_ones()).sum::<u32>() * 4 > wide.tail_graph_count {
            out.extend((0..edges.len() as u32).filter(|&p| {
                let e = &edges[p as usize];
                let g = e.tail_graph().index();
                open[g / 64] & (1 << (g % 64)) != 0 && !visited_keys.contains(&e.key)
            }));
            return;
        }
        for (w, &word) in open.iter().enumerate() {
            let mut bits = word;
            while bits != 0 {
                let g = w * 64 + bits.trailing_zeros() as usize;
                bits &= bits - 1;
                let start = wide
                    .by_graph
                    .partition_point(|&p| edges[p as usize].tail_graph().index() < g);
                out.extend(
                    wide.by_graph[start..]
                        .iter()
                        .take_while(|&&p| edges[p as usize].tail_graph().index() == g)
                        .filter(|&&p| !visited_keys.contains(&edges[p as usize].key)),
                );
            }
        }
        out.sort_unstable();
    }

    /// `indirectEdgesOfHead(head)` of a graph laid out by [`Graph::index_indirect_edges`],
    /// without the field moves (see [`Graph::path_finder_indirect_edges`]).
    pub fn indirect_edges_of_head(&self, head: NodeId) -> &[IndirectEdge] {
        let i = head.index();
        &self.indirect_edges[self.indirect_edge_offsets[i] as usize..self.indirect_edge_offsets[i + 1] as usize]
    }

    pub fn edges_of_head(&self, head: NodeId) -> Vec<EdgeId> {
        self.edges_by_head_type_index
            .of(head.index())
            .iter()
            .copied()
            .filter(|&edge| {
                let e = self.edge(edge);
                e.head == head && !self.is_ignored(edge)
            })
            .collect()
    }

    pub fn edges_of_tail(&self, tail: NodeId) -> Vec<EdgeId> {
        self.edges_by_tail_type_index
            .of(tail.index())
            .iter()
            .copied()
            .filter(|&edge| {
                let e = self.edge(edge);
                e.tail == tail && !self.is_ignored(edge)
            })
            .collect()
    }

    /// `createNodesAndEdgesForType(typeName)`.
    ///
    /// NOTE(port): in the TS, creating the node of a type creates the nodes of its fields' output
    /// types (and of union members and interface implementations) recursively, before adding the
    /// edge to each, so long chains of types would overflow the stack. The `create*` functions
    /// here run the same calls in the same order with an explicit stack ([`CreateFrame`]): each
    /// function's code before its loop is `create_*_start`, one iteration of its loop is
    /// [`Self::create_step`], and a recursive call is a new frame.
    fn create_nodes_and_edges_for_type(&mut self, type_name: &str) -> JsResult<NodeId> {
        let started = self.create_start(type_name)?;
        self.run_create(started)
    }

    /// `createNodesAndEdgesForType(typeName)` up to its first recursive call.
    fn create_start(&mut self, type_name: &str) -> JsResult<CreateStarted<'s>> {
        // PERF: every branch below starts with `ensureNonOrSingleNode(typeName)` and returns the
        // existing node (or throws) when there is one, and a node only exists for a type of one
        // of these kinds, so checking first skips the type-state lookups for known types.
        if let Some(existing) = self.ensure_non_or_single_node(type_name)? {
            return Ok(CreateStarted::Done(existing));
        }

        let state = self.supergraph_state;

        if let Some(type_state) = state.object_types.get(type_name) {
            return self.create_object_type_start(type_state);
        }

        if let Some(specified) = specified_scalar_type(type_name) {
            return self
                .create_node_for_scalar_type(specified.name)
                .map(CreateStarted::Done);
        }

        if let Some((type_name, _)) = state.scalar_types.get_key_value(type_name) {
            return self.create_node_for_scalar_type(type_name).map(CreateStarted::Done);
        }

        if let Some(type_state) = state.enum_types.get(type_name) {
            return self.create_node_for_enum_type(type_state).map(CreateStarted::Done);
        }

        if let Some(type_state) = state.union_types.get(type_name) {
            return self.create_union_type_start(type_state);
        }

        if let Some(type_state) = state.interface_types.get(type_name) {
            return self.create_interface_type_start(type_state);
        }

        Err(JsError::error(format!(
            "Not implemented path: createNodesAndEdgesForType({type_name})"
        )))
    }

    /// Runs a started `create*` call and the calls it makes to completion: the node it returns.
    fn run_create(&mut self, started: CreateStarted<'s>) -> JsResult<NodeId> {
        let mut stack = match started {
            CreateStarted::Done(node) => return Ok(node),
            CreateStarted::Frame(frame) => vec![frame],
        };
        // The node the call that just finished returned, for the frame that made it.
        let mut tail: Option<NodeId> = None;
        while let Some(frame) = stack.last_mut() {
            match self.create_step(frame, tail.take())? {
                CreateStep::Create(type_name) => match self.create_start(type_name)? {
                    CreateStarted::Done(node) => tail = Some(node),
                    CreateStarted::Frame(frame) => stack.push(frame),
                },
                CreateStep::Done(head) => {
                    stack.pop();
                    tail = Some(head);
                }
            }
        }
        Ok(tail.expect("the last frame to finish returned its node"))
    }

    /// Resumes `frame` with the node its pending call returned (`tail`), and runs its loop until
    /// it needs another type's node or returns.
    fn create_step(&mut self, frame: &mut CreateFrame<'s>, tail: Option<NodeId>) -> JsResult<CreateStep<'s>> {
        let head = frame.head;
        if let Some(pending) = frame.pending.take() {
            let tail = tail.expect("a frame waiting for a node is resumed with it");
            match pending {
                PendingEdge::Abstract => {
                    // TODO: if it's inaccessible and this.ignoreInaccessible is true, we should not add the edge
                    let r#move = self.moves.abstract_move(None);
                    self.add_edge(Edge::new(head, r#move, tail));
                }
                PendingEdge::ObjectField(field, output_type_name) => {
                    self.end_edge_for_object_type_field(head, field, output_type_name, tail)?;
                }
                PendingEdge::InterfaceField(field, output_type_name) => {
                    self.end_edge_for_interface_type_field(head, field, output_type_name, tail)?;
                }
            }
        }
        match &mut frame.kind {
            CreateFrameKind::Object { type_state, next_field } => {
                let type_state: &'s ObjectTypeState = type_state;
                while let Some((_, field)) = type_state.fields.get_index(*next_field) {
                    *next_field += 1;
                    if self.true_or_if_subgraph_then(|| field.by_graph.contains_graph(self.index)) {
                        if let Some(output_type_name) = self.begin_edge_for_object_type_field(field) {
                            frame.pending = Some(PendingEdge::ObjectField(field, output_type_name));
                            return Ok(CreateStep::Create(output_type_name));
                        }
                    }
                }
            }
            CreateFrameKind::Union { members, next_member } => {
                if let Some(member_type_name) = members.and_then(|members| members.get_index(*next_member)) {
                    *next_member += 1;
                    frame.pending = Some(PendingEdge::Abstract);
                    return Ok(CreateStep::Create(member_type_name));
                }
            }
            CreateFrameKind::Interface {
                type_state,
                implemented_by,
                next_member,
                next_field,
            } => {
                let type_state: &'s InterfaceTypeState = type_state;
                if let Some(member_type_name) = implemented_by.and_then(|members| members.get_index(*next_member)) {
                    *next_member += 1;
                    frame.pending = Some(PendingEdge::Abstract);
                    return Ok(CreateStep::Create(member_type_name));
                }
                while let Some((_, field)) = type_state.fields.get_index(*next_field) {
                    *next_field += 1;
                    let adds_field = if type_state.has_interface_object && self.is_subgraph {
                        // We need to add fields of interface types with @interfaceObject
                        // but only add fields that are owned by the subgraph.
                        field.by_graph.contains_graph(self.index)
                    } else if self.is_subgraph {
                        // We're adding just leafs
                        field.is_leaf && field.by_graph.contains_graph(self.index)
                    } else {
                        false
                    };
                    if adds_field {
                        if let Some(output_type_name) = self.begin_edge_for_interface_type_field(field) {
                            frame.pending = Some(PendingEdge::InterfaceField(field, output_type_name));
                            return Ok(CreateStep::Create(output_type_name));
                        }
                    }
                }
            }
        }
        Ok(CreateStep::Done(head))
    }

    fn ensure_non_or_single_node(&self, type_name: &str) -> JsResult<Option<NodeId>> {
        let Some(indexes) = self.type_name_to_node_indexes.get(type_name) else {
            return Ok(None);
        };

        if indexes.len() > 1 {
            return Err(JsError::error(format!(
                "Expected only one node for {type_name} in graph {}",
                self.id_str
            )));
        }

        Ok(Some(NodeId::new(indexes[0] as usize)))
    }

    /// `createNodesAndEdgesForObjectType(typeState)` up to its loop over the fields.
    fn create_object_type_start(&mut self, type_state: &'s ObjectTypeState) -> JsResult<CreateStarted<'s>> {
        if let Some(existing) = self.ensure_non_or_single_node(&type_state.name)? {
            return Ok(CreateStarted::Done(existing));
        }

        let head = self.create_type_node(&type_state.name, Some(NodeTypeState::Object(type_state)))?;

        Ok(CreateStarted::Frame(CreateFrame::new(
            head,
            CreateFrameKind::Object {
                type_state,
                next_field: 0,
            },
        )))
    }

    fn create_node_for_scalar_type(&mut self, type_name: &'s str) -> JsResult<NodeId> {
        if let Some(existing) = self.ensure_non_or_single_node(type_name)? {
            return Ok(existing);
        }

        let state = self.supergraph_state;
        self.create_type_node(type_name, state.scalar_types.get(type_name).map(NodeTypeState::Scalar))
    }

    fn create_node_for_enum_type(&mut self, type_state: &'s EnumTypeState) -> JsResult<NodeId> {
        if let Some(existing) = self.ensure_non_or_single_node(&type_state.name)? {
            return Ok(existing);
        }

        self.create_type_node(&type_state.name, Some(NodeTypeState::Enum(type_state)))
    }

    fn create_node_for_union_type(&mut self, type_state: &'s UnionTypeState) -> JsResult<NodeId> {
        let started = self.create_union_type_start(type_state)?;
        self.run_create(started)
    }

    /// `createNodeForUnionType(typeState)` up to its loop over the members.
    fn create_union_type_start(&mut self, type_state: &'s UnionTypeState) -> JsResult<CreateStarted<'s>> {
        if let Some(existing) = self.ensure_non_or_single_node(&type_state.name)? {
            return Ok(CreateStarted::Done(existing));
        }

        let head = self.create_type_node(&type_state.name, Some(NodeTypeState::Union(type_state)))?;

        let members = if self.is_supergraph() {
            Some(&type_state.members)
        } else {
            type_state.by_graph.get_in(self.index).map(|g| &g.members)
        };

        Ok(CreateStarted::Frame(CreateFrame::new(
            head,
            CreateFrameKind::Union {
                members: members.map(|v| &**v),
                next_member: 0,
            },
        )))
    }

    fn create_node_for_interface_type(&mut self, type_state: &'s InterfaceTypeState) -> JsResult<NodeId> {
        let started = self.create_interface_type_start(type_state)?;
        self.run_create(started)
    }

    /// `createNodeForInterfaceType(typeState)` up to its loop over the implementations.
    fn create_interface_type_start(&mut self, type_state: &'s InterfaceTypeState) -> JsResult<CreateStarted<'s>> {
        if let Some(existing) = self.ensure_non_or_single_node(&type_state.name)? {
            return Ok(CreateStarted::Done(existing));
        }

        let head = self.create_type_node(&type_state.name, Some(NodeTypeState::Interface(type_state)))?;
        let implemented_by = if self.is_supergraph() {
            Some(&type_state.implemented_by)
        } else {
            type_state.by_graph.get_in(self.index).map(|g| &g.implemented_by)
        };

        Ok(CreateStarted::Frame(CreateFrame::new(
            head,
            CreateFrameKind::Interface {
                type_state,
                implemented_by: implemented_by.map(|v| &**v),
                next_member: 0,
                next_field: 0,
            },
        )))
    }

    fn create_edge_for_interface_type_field(
        &mut self,
        head: NodeId,
        field: &'s InterfaceTypeFieldState,
    ) -> JsResult<()> {
        let Some(output_type_name) = self.begin_edge_for_interface_type_field(field) else {
            return Ok(());
        };
        let tail = self.create_nodes_and_edges_for_type(output_type_name)?;
        self.end_edge_for_interface_type_field(head, field, output_type_name, tail)
    }

    /// `createEdgeForInterfaceTypeField(head, field)` before it creates the node of the field's
    /// output type: the name of that type, or `None` when the TS returns early.
    fn begin_edge_for_interface_type_field(&self, field: &'s InterfaceTypeFieldState) -> Option<&'s str> {
        if self.ignore_inaccessible && field.inaccessible {
            return None;
        }

        Some(self.output_type_name(&field.r#type))
    }

    /// `stripTypeModifiers(type)`: the named type inside a field type. Modifiers only wrap the
    /// name (`[`…`]`, `!`) and a name has none of those characters, so trimming them returns the
    /// same name, borrowed from the state.
    fn output_type_name(&self, field_type: &'s str) -> &'s str {
        field_type.trim_start_matches('[').trim_end_matches(['!', ']'])
    }

    /// `createEdgeForInterfaceTypeField(head, field)` after it created `tail`, the node of the
    /// field's output type `output_type_name`.
    fn end_edge_for_interface_type_field(
        &mut self,
        head: NodeId,
        field: &'s InterfaceTypeFieldState,
        output_type_name: &'s str,
        tail: NodeId,
    ) -> JsResult<()> {
        let head_type_name = self.node(head).type_name;
        let field_state_in_graph = field.by_graph.get_in(self.node(head).graph_index());
        let requires = field_state_in_graph.and_then(|f| f.requires.as_deref());
        let provides = field_state_in_graph.and_then(|f| f.provides.as_deref());

        let requires = match requires {
            Some(requires) if !requires.is_empty() => Some(self.selection_resolver.resolve(head_type_name, requires)?),
            _ => None,
        };
        let provides = match provides {
            Some(provides) if !provides.is_empty() => {
                Some(self.selection_resolver.resolve(output_type_name, provides)?)
            }
            _ => None,
        };
        let required_contexts = self.required_contexts_of_field(head, FieldStateRef::Interface(field));

        let field_name = self.field_names.intern(&field.name);
        let r#move = self.moves.field(FieldMove::new(
            head_type_name,
            field_name,
            requires,
            provides,
            None,
            false,
            required_contexts,
        ));
        self.add_edge(Edge::new(head, r#move, tail));

        Ok(())
    }

    /// Mask of contexts (prefixed with the subgraph name) that the field's `@fromContext`
    /// arguments read from, in the subgraph owning the head node.
    fn required_contexts_of_field(&self, head: NodeId, field: FieldStateRef<'_>) -> ContextMask {
        let Some(contexts) = &self.contexts else {
            return ContextMask::zero();
        };

        let mut required_contexts = ContextMask::zero();
        let head_node = self.node(head);

        for from_context in from_contexts_in_graph(field, head_node.graph_index()) {
            let Some(from_context) = from_context else {
                continue;
            };

            let context_name = format!(
                "{}__{}",
                self.graph_names.name(head_node.graph_name_id()),
                from_context.context
            );

            required_contexts.or_assign(&contexts.mask_of(&context_name));
        }

        required_contexts
    }

    /// `createEdgeForObjectTypeField(head, field)` before it creates the node of the field's
    /// output type: the name of that type, or `None` when the TS returns early.
    fn begin_edge_for_object_type_field(&self, field: &'s ObjectTypeFieldState) -> Option<&'s str> {
        if self.ignore_inaccessible && field.inaccessible {
            return None;
        }

        let state = self.supergraph_state;

        if self.is_supergraph() && field.by_graph.len() == 1 {
            if let Some((graph_id, field_in_graph)) = field.by_graph.first() {
                let is_external = field_in_graph.external();
                let is_federation_v1 = state
                    .subgraphs
                    .get(graph_id)
                    .is_some_and(|s| s.federation.version == FederationVersion::V1_0);

                if is_external && is_federation_v1 {
                    return None;
                }
            }
        }

        // We always want to connect it to the field type within our graph not the field type from another graph/supergraph
        let field_type = field
            .by_graph
            .get_in(self.index)
            .map(|f| f.r#type())
            .unwrap_or(&field.r#type);
        Some(self.output_type_name(field_type))
    }

    /// `createEdgeForObjectTypeField(head, field)` after it created `tail`, the node of the
    /// field's output type `output_type_name`.
    fn end_edge_for_object_type_field(
        &mut self,
        head: NodeId,
        field: &'s ObjectTypeFieldState,
        output_type_name: &'s str,
        tail: NodeId,
    ) -> JsResult<()> {
        let head_type_name = self.node(head).type_name;

        if self.is_supergraph() {
            // If the field has a @override(label:),
            // we should add two edges, for each label
            // - one for the case when the gateway should override the field
            // - one for the case when it should not
            // This is because we want to allow progressive overrides
            let field_name = self.field_names.intern(&field.name);
            let r#move = self.moves.field(FieldMove::new(
                head_type_name,
                field_name,
                None,
                None,
                None,
                false,
                ContextMask::zero(),
            ));
            let edge = Edge::new(head, r#move, tail);
            let apply_override =
                is_truthy_str(&field.details().r#override) && is_truthy_str(&field.details().override_label);
            let edge = self.add_edge(edge);
            if apply_override {
                self.super_field_edges_to_apply_override.push(edge);
            }
            return Ok(());
        }

        let field_state_in_graph = field.by_graph.get_in(self.node(head).graph_index());
        let requires = field_state_in_graph.and_then(|f| f.requires.as_deref());
        let provides = field_state_in_graph.and_then(|f| f.provides.as_deref());
        let r#override = field_state_in_graph.and_then(|f| f.r#override());
        let override_label = field_state_in_graph.and_then(|f| f.override_label());
        let override_from_graph_id = match r#override {
            Some(r#override) if !r#override.is_empty() => self.graph_name_to_id(r#override),
            _ => None,
        };

        let requires = match requires {
            Some(requires) if !requires.is_empty() => Some(self.selection_resolver.resolve(head_type_name, requires)?),
            _ => None,
        };
        let provides = match provides {
            Some(provides) if !provides.is_empty() => {
                Some(self.selection_resolver.resolve(output_type_name, provides)?)
            }
            _ => None,
        };
        let r#override = match override_from_graph_id {
            Some(from_graph_id) if !from_graph_id.is_empty() => Some(FieldMoveOverride {
                label: override_label,
                value: true,
                from_graph_id: Some(from_graph_id),
            }),
            _ => None,
        };
        let required_contexts = self.required_contexts_of_field(head, FieldStateRef::Object(field));

        let field_name = self.field_names.intern(&field.name);
        let r#move = self.moves.field(FieldMove::new(
            head_type_name,
            field_name,
            requires,
            provides,
            r#override,
            false,
            required_contexts,
        ));
        self.add_edge(Edge::new(head, r#move, tail));

        Ok(())
    }

    /// Throws `Node for X already exists in subgraph Y`.
    fn create_type_node(&mut self, type_name: &'s str, type_state: Option<NodeTypeState<'s>>) -> JsResult<NodeId> {
        if self.type_name_to_node_indexes.contains_key(type_name) {
            return Err(JsError::error(format!(
                "Node for {type_name} already exists in subgraph {}",
                self.id_str
            )));
        }

        Ok(self.create_node(type_name, type_state, self.origin.clone()))
    }

    fn create_node(
        &mut self,
        type_name: &'s str,
        type_state: Option<NodeTypeState<'s>>,
        origin: Rc<GraphOrigin<'s>>,
    ) -> NodeId {
        let contexts = self
            .contexts
            .as_ref()
            .and_then(|c| c.by_type_name.get(type_name).cloned())
            .unwrap_or_default();
        let index = NodeId::new(self.nodes.len());
        self.add_node(Node::new(index, type_name, type_state, origin, contexts))
    }

    /// `addNode(node)`: appends a node (new or from another graph), giving it a new index.
    fn add_node(&mut self, mut node: Node<'s>) -> NodeId {
        let index = NodeId::new(self.nodes.len());
        node.index = index;
        self.type_name_to_node_indexes
            .entry(node.type_name)
            .or_default()
            .push(index.index() as u32);
        self.nodes.push(node);
        self.building_field_edges.push(Vec::new());
        self.edges_by_head_type_index.push_node();
        self.edges_by_tail_type_index.push_node();
        index
    }

    /// Soft delete: removing an edge from every index is not worth it.
    fn ignore_edge(&mut self, edge: EdgeId) {
        if self.ignored.len() <= edge.index() / 64 {
            self.ignored.resize(edge.index() / 64 + 1, 0);
        }
        self.ignored[edge.index() / 64] |= 1 << (edge.index() % 64);
    }

    /// Stores an edge in the arena without indexing it (the `new Edge(..)` passed to
    /// `replaceEdgeAt`).
    fn push_edge(&mut self, edge: Edge) -> EdgeId {
        let id = EdgeId::new(self.edges.len());
        self.edges.push(edge);
        id
    }

    fn add_edge(&mut self, edge: Edge) -> EdgeId {
        let edge_id = EdgeId::new(self.edges.len());
        self.edges.push(edge);
        self.index_edge(edge_id);
        edge_id
    }

    /// Puts an edge already in the edge array into the head and tail lists and the head's
    /// children index (the indexing part of `addEdge`).
    fn index_edge(&mut self, edge_id: EdgeId) {
        let edge = self.edges[edge_id.index()];
        let (head, tail) = (edge.head, edge.tail);

        let head_edges = self.edges_by_head_type_index.list_mut(head.index());
        let edge_index = head_edges.len();
        head_edges.push(edge_id);
        self.edges_by_tail_type_index.list_mut(tail.index()).push(edge_id);

        let head_node = &mut self.nodes[head.index()];

        match self.moves.get(edge.r#move) {
            Move::Field(field_move) => {
                if let Some(r#override) = field_move.r#override() {
                    if r#override.label.is_some_and(|label| !label.is_empty()) {
                        self.field_edges_with_progressive_override.push(edge_id);
                    } else {
                        self.field_edges_with_override.push(edge_id);
                    }
                }

                let fields = &mut self.building_field_edges[head.index()];
                let id = field_move.field_name.id();
                let i = match fields.binary_search_by_key(&id, |(f, _)| *f) {
                    Ok(i) => i,
                    Err(i) => {
                        fields.insert(i, (id, EdgeIndexes::new()));
                        i
                    }
                };
                push_edge_index(&mut fields[i].1, edge_index);
            }
            // `entity__X` of `childrenIndex`: nothing reads it.
            Move::Entity(_) => {}
            Move::Abstract(_) => push_edge_index(&mut head_node.abstract_edge_indexes, edge_index),
        }
    }

    fn get_indexes_of_type(&self, type_name: &str) -> Option<&SmallVec<[u32; 2]>> {
        self.type_name_to_node_indexes.get(type_name)
    }

    fn true_or_if_subgraph_then(&self, condition_fn: impl FnOnce() -> bool) -> bool {
        if self.is_subgraph {
            return condition_fn();
        }
        true
    }

    fn is_supergraph(&self) -> bool {
        !self.is_subgraph
    }

    fn is_merged_graph(&self) -> bool {
        self.id == GraphId::MergedGraph
    }
}

/// What a `create*` call of [`Graph::create_nodes_and_edges_for_type`] gives before its loop: its
/// node when it returns without looping, or the frame that runs its loop.
enum CreateStarted<'s> {
    Done(NodeId),
    Frame(CreateFrame<'s>),
}

/// What [`Graph::create_step`] needs next: the node of a type (the recursive call the TS makes),
/// or nothing more (the call returns `head`).
enum CreateStep<'s> {
    Create(&'s str),
    Done(NodeId),
}

/// A `create*` call of the explicit stack of [`Graph::create_nodes_and_edges_for_type`] that is
/// running its loop: the node it created (`head`), where its loop is, and the edge it adds once the
/// node it asked for exists.
struct CreateFrame<'s> {
    head: NodeId,
    kind: CreateFrameKind<'s>,
    pending: Option<PendingEdge<'s>>,
}

impl<'s> CreateFrame<'s> {
    fn new(head: NodeId, kind: CreateFrameKind<'s>) -> Self {
        CreateFrame {
            head,
            kind,
            pending: None,
        }
    }
}

enum CreateFrameKind<'s> {
    /// `createNodesAndEdgesForObjectType`: the loop over the fields.
    Object {
        type_state: &'s ObjectTypeState,
        next_field: usize,
    },
    /// `createNodeForUnionType`: the loop over the members.
    Union {
        members: Option<&'s IndexSet<Atom>>,
        next_member: usize,
    },
    /// `createNodeForInterfaceType`: the loop over the implementations, then the one over the
    /// fields.
    Interface {
        type_state: &'s InterfaceTypeState,
        implemented_by: Option<&'s IndexSet<Atom>>,
        next_member: usize,
        next_field: usize,
    },
}

/// The edge a [`CreateFrame`] adds to the node it asked for.
enum PendingEdge<'s> {
    /// A union member or interface implementation.
    Abstract,
    /// `createEdgeForObjectTypeField`, with the field's output type name.
    ObjectField(&'s ObjectTypeFieldState, &'s str),
    /// `createEdgeForInterfaceTypeField`, with the field's output type name.
    InterfaceField(&'s InterfaceTypeFieldState, &'s str),
}
