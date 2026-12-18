//! Port of `src/supergraph/validation/rules/satisfiablity/node.ts`.
//!
//! Nodes live in their `Graph`'s arena; [`NodeId`] is the TS `node.index` (the position in
//! `nodesByTypeIndex`, reassigned when a subgraph graph is merged with `addSubgraph`).
//! Fields mutated while walking (after the graph is built) use interior mutability.

use std::cell::RefCell;
use std::fmt;
use std::rc::Rc;

use smallvec::SmallVec;

use crate::subgraph::state::GraphIndex;
use crate::utils::collections::IndexMap;

use super::contexts::ContextMask;
use super::helpers::OverrideLabels;
use crate::supergraph::composition::enum_type::EnumTypeState;
use crate::supergraph::composition::interface_type::InterfaceTypeState;
use crate::supergraph::composition::object_type::ObjectTypeState;
use crate::supergraph::composition::scalar_type::ScalarTypeState;
use crate::supergraph::composition::union_type::UnionTypeState;

/// Index of a node in its graph (`node.index`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(u32);

impl NodeId {
    pub fn new(index: usize) -> Self {
        NodeId(index as u32)
    }

    pub fn index(self) -> usize {
        self.0 as usize
    }
}

/// An interned graph name. The TS compares graph names as strings (`visitedGraphs`,
/// `resolvedGraphs`, the resolvability records); comparing interned ids is equivalent because
/// [`GraphNames`] gives equal names the same id and different names different ids.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GraphNameId(u32);

impl GraphNameId {
    pub fn index(self) -> usize {
        self.0 as usize
    }

    pub fn from_index(index: u32) -> Self {
        GraphNameId(index)
    }
}

/// A set of graph names (`visitedGraphs`, `resolvedGraphs`), as a bit set over the interned
/// ids. The first 128 subgraphs fit inline, so copying a set does not allocate.
/// NOTE(port): the TS keeps arrays; only `includes` and `push`-if-missing are used on them, and
/// their order only shows in log messages, which list the graphs in id order here.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GraphNameSet {
    bits: SmallVec<[u64; 2]>,
}

impl GraphNameSet {
    /// The bits of the graphs `64 * i..64 * (i + 1)`.
    pub fn word(&self, i: usize) -> u64 {
        self.bits.get(i).copied().unwrap_or(0)
    }

    pub fn contains(&self, id: GraphNameId) -> bool {
        let i = id.0 as usize;
        self.bits.get(i / 64).is_some_and(|word| word & (1 << (i % 64)) != 0)
    }

    pub fn insert(&mut self, id: GraphNameId) {
        let i = id.0 as usize;
        if self.bits.len() <= i / 64 {
            self.bits.resize(i / 64 + 1, 0);
        }
        self.bits[i / 64] |= 1 << (i % 64);
    }

    pub fn remove(&mut self, id: GraphNameId) {
        let i = id.0 as usize;
        if let Some(word) = self.bits.get_mut(i / 64) {
            *word &= !(1 << (i % 64));
        }
    }

    /// The graphs, in id order.
    pub fn iter(&self) -> impl Iterator<Item = GraphNameId> + '_ {
        self.bits.iter().enumerate().flat_map(|(i, &word)| {
            let mut bits = word;
            std::iter::from_fn(move || {
                if bits == 0 {
                    return None;
                }
                let bit = bits.trailing_zeros() as usize;
                bits &= bits - 1;
                Some(GraphNameId((i * 64 + bit) as u32))
            })
        })
    }

    /// The number of graphs.
    pub fn len(&self) -> usize {
        self.bits.iter().map(|word| word.count_ones() as usize).sum()
    }
}

/// A field name with its interned id. Equal names have equal ids, so comparing and looking up
/// field names while walking never touches the string.
#[derive(Clone, Copy, Debug)]
pub struct FieldName<'s> {
    name: &'s str,
    id: u32,
}

impl<'s> FieldName<'s> {
    /// The interned id.
    pub fn id(self) -> u32 {
        self.id
    }

    pub fn as_str(self) -> &'s str {
        self.name
    }
}

impl PartialEq for FieldName<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for FieldName<'_> {}

impl std::hash::Hash for FieldName<'_> {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.id.hash(state);
    }
}

impl fmt::Display for FieldName<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name)
    }
}

/// For tests: `name` interned in one interner per thread.
#[cfg(test)]
pub fn test_field_name(name: &'static str) -> FieldName<'static> {
    thread_local!(static NAMES: &'static FieldNames<'static> = Box::leak(Box::default()));
    NAMES.with(|names| names.intern(name))
}

/// The field names of one `Supergraph`'s graphs and selections, interned when the graphs are
/// built.
#[derive(Debug, Default)]
pub struct FieldNames<'s> {
    ids: RefCell<IndexMap<&'s str, u32>>,
}

impl<'s> FieldNames<'s> {
    pub fn intern(&self, name: &'s str) -> FieldName<'s> {
        let mut ids = self.ids.borrow_mut();
        let next = ids.len() as u32;
        let id = *ids.entry(name).or_insert(next);
        FieldName { name, id }
    }
}

/// The graph name interner shared by the graphs of one `Supergraph`. The names live in the
/// supergraph state, so the table holds borrowed names and an id is an index into it.
#[derive(Debug, Default)]
pub struct GraphNames<'s> {
    names: RefCell<Vec<&'s str>>,
}

impl<'s> GraphNames<'s> {
    pub fn intern(&self, name: &'s str) -> GraphNameId {
        let mut names = self.names.borrow_mut();
        let index = match names.iter().position(|n| *n == name) {
            Some(index) => index,
            None => {
                names.push(name);
                names.len() - 1
            }
        };
        GraphNameId(index as u32)
    }

    pub fn len(&self) -> usize {
        self.names.borrow().len()
    }

    pub fn name(&self, id: GraphNameId) -> &'s str {
        self.names.borrow()[id.0 as usize]
    }

    /// `graphNames.join(separator)` (logging only).
    pub fn join(&self, ids: &GraphNameSet, separator: &str) -> String {
        ids.iter().map(|id| self.name(id)).collect::<Vec<_>>().join(separator)
    }
}

/// The key `nextStep` builds for each path (`${graphName}#provides${contextsKey}` or
/// `${graphName}${contextsKey}`), as the parts it is made of.
/// NOTE(port): the TS compares the strings; comparing the parts is the same unless a subgraph
/// name itself ends with `#provides` or `#contexts:N`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GraphCombo {
    pub graph: GraphNameId,
    pub has_provides: bool,
    /// Separate landings on the same type can expose different connector selections.
    pub landing: Option<NodeId>,
    /// `None` for no contexts (most paths).
    pub contexts: Option<Box<ContextMask>>,
}

/// `typeState` of a node (non-null): a reference into the supergraph state.
#[derive(Clone, Copy, Debug)]
// TS: the type state each node holds; nothing reads it beyond its kind.
#[allow(dead_code)]
pub enum NodeTypeState<'s> {
    Object(&'s ObjectTypeState),
    Interface(&'s InterfaceTypeState),
    Enum(&'s EnumTypeState),
    Scalar(&'s ScalarTypeState),
    Union(&'s UnionTypeState),
}

impl NodeTypeState<'_> {
    /// `typeState.kind`.
    pub fn kind(&self) -> &'static str {
        match self {
            NodeTypeState::Object(_) => "object",
            NodeTypeState::Interface(_) => "interface",
            NodeTypeState::Enum(_) => "enum",
            NodeTypeState::Scalar(_) => "scalar",
            NodeTypeState::Union(_) => "union",
        }
    }
}

/// The graph a node was created in: shared by all of its nodes, which keep it when they are
/// moved into the merged graph.
#[derive(Debug)]
pub struct GraphOrigin<'s> {
    pub id: &'s str,
    /// The subgraph's index; `None` for the supergraph and merged graphs.
    pub index: Option<GraphIndex>,
    pub name: &'s str,
    /// `name` interned, for the comparisons made while walking.
    pub name_id: GraphNameId,
    pub is_connector: bool,
}

/// `Node`. Its names borrow from the supergraph state.
#[derive(Debug)]
pub struct Node<'s> {
    pub index: NodeId,
    pub type_name: &'s str,
    /// `null` for specified scalars.
    pub type_state: Option<NodeTypeState<'s>>,
    graph: Rc<GraphOrigin<'s>>,
    /// Contexts (`@context(name:)`) set by this type, including the ones inherited from
    /// implemented interfaces and from unions this type is a member of; `None` for none (most
    /// types).
    contexts: Option<Box<ContextMask>>,
    pub is_leaf: bool,
    pub path_local: bool,
    /// `childrenIndex` of `abstract__X` and `cross-graph__X`: positions in the head's edge list.
    /// NOTE(port): the TS keys them by type name, but always the node's own one, so each is a
    /// plain list. `entity__X` is never read.
    pub abstract_edge_indexes: EdgeIndexes,
    /// When a Node is visited, the names of the graphs that lead to it with @provides; `None`
    /// until then (most nodes are never visited this way).
    // One pointer per node instead of a `Vec`'s three words: few nodes get any combos.
    #[allow(clippy::box_collection)]
    visited_graph_combos: RefCell<Option<Box<Vec<Vec<GraphCombo>>>>>,
}

/// Positions in a head's edge list, in insertion order and without duplicates.
pub type EdgeIndexes = SmallVec<[u32; 2]>;

/// Appends `edge_at` unless it is listed already.
pub fn push_edge_index(indexes: &mut EdgeIndexes, edge_at: usize) {
    let edge_at = edge_at as u32;
    if !indexes.contains(&edge_at) {
        indexes.push(edge_at);
    }
}

impl<'s> Node<'s> {
    /// `new Node(index, typeName, typeState, graphId, graphName, contexts)`.
    pub fn new(
        index: NodeId,
        type_name: &'s str,
        type_state: Option<NodeTypeState<'s>>,
        graph: Rc<GraphOrigin<'s>>,
        contexts: ContextMask,
    ) -> Self {
        // NOTE(port): the TS throws when `typeState` is `undefined`; `Option` cannot express that
        // state (callers pass a state or `null`).
        let is_leaf = matches!(
            type_state,
            None | Some(NodeTypeState::Scalar(_)) | Some(NodeTypeState::Enum(_))
        );

        Node {
            index,
            type_name,
            type_state,
            path_local: graph.is_connector,
            graph,
            contexts: (!contexts.is_zero()).then(|| Box::new(contexts)),
            is_leaf,
            abstract_edge_indexes: EdgeIndexes::new(),
            visited_graph_combos: RefCell::new(None),
        }
    }

    pub fn graph(&self) -> &Rc<GraphOrigin<'s>> {
        &self.graph
    }

    pub fn graph_id(&self) -> &'s str {
        self.graph.id
    }

    /// The index of the subgraph the node was created in; `None` for the supergraph and merged graphs.
    pub fn graph_index(&self) -> Option<GraphIndex> {
        self.graph.index
    }

    /// Whether both nodes were created in the same graph (one origin per graph).
    pub fn same_graph(&self, other: &Node<'_>) -> bool {
        Rc::ptr_eq(&self.graph, &other.graph)
    }

    pub fn graph_name(&self) -> &'s str {
        self.graph.name
    }

    pub fn graph_name_id(&self) -> GraphNameId {
        self.graph.name_id
    }

    /// `withoutState()`: clears the children index and visited combos (used by `addSubgraph`).
    pub fn without_state(mut self) -> Self {
        self.abstract_edge_indexes.clear();
        self.visited_graph_combos = RefCell::new(None);
        self
    }

    /// The contexts this type sets, see `contexts`.
    pub fn contexts(&self) -> Option<&ContextMask> {
        self.contexts.as_deref()
    }

    /// Whether a combination of graph names and @provides that lead to the Node was already
    /// checked. (`labelValues` is unused, as in the TS.)
    pub fn is_graph_combo_visited(
        &self,
        graph_name_provides_combos: &[GraphCombo],
        _label_values: &OverrideLabels<'s>,
    ) -> bool {
        self.visited_graph_combos
            .borrow()
            .iter()
            .flat_map(|combos| combos.iter())
            .any(|visited_graphs| visited_graphs.iter().all(|g| graph_name_provides_combos.contains(g)))
    }

    pub fn set_graph_combo_as_visited(&self, graph_names: Vec<GraphCombo>) {
        self.visited_graph_combos
            .borrow_mut()
            .get_or_insert_with(Box::default)
            .push(graph_names);
    }
}

impl fmt::Display for Node<'_> {
    /// `toString()`: `${typeName}/${graphName}`. NOTE(port): the TS appends a `debugPostFix` to
    /// duplicated nodes; it only shows in debug logs, so it is dropped.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.type_name, self.graph.name)
    }
}
