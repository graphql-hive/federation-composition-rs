//! Port of `src/supergraph/validation/rules/satisfiablity/edge.ts`.
//!
//! Edges live in their `Graph`'s arena and are referred to by [`EdgeId`]; identity checks
//! (`edge === other`, `previousEdges.includes(edge)`) compare ids. `head`/`tail` are node ids
//! of the same graph, and the move is a [`MoveId`] into the graph's moves. What is checked on an
//! edge while walking (`resolvable`) is kept apart, in the graph's [`Resolvability`]. Those
//! records are not a cache: a record made for some visited graphs answers later checks that
//! visited more, so dropping them would change which moves the walk accepts.
//!
//! NOTE(port): in TS several edges can share one `Move` object (`new Edge(head, edge.move, tail)`
//! in `duplicateNode`, `connectUnionOrInterface` and the `@provides` rewiring), and
//! `updateOverride` mutates the shared `FieldMove`. Here edges share a move id too, but
//! `updateOverride` gives the edge a new move, so each edge's update is its own. This is not
//! observable: the edges sharing a move always have the same head type, head graph, field
//! name and `provided` flag, so `addOverriddenFields` reaches and updates all of them with the same
//! value in the same iteration (no edge is ignored before that loop ends).

use super::errors::LazyError;
use super::graph::Graph;
use super::helpers::OverrideLabels;
use super::moves::MoveId;
use super::node::{GraphNameId, GraphNameSet, NodeId};
use crate::utils::js::{JsError, JsResult};

/// Index of an edge in its graph's edge arena.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EdgeId(u32);

impl EdgeId {
    pub fn new(index: usize) -> Self {
        EdgeId(index as u32)
    }

    pub fn index(self) -> usize {
        self.0 as usize
    }
}

/// `EdgeResolvabilityResult`.
#[derive(Clone, Debug)]
pub enum EdgeResolvabilityResult<'s> {
    Success,
    Failure { error: LazyError<'s> },
}

impl EdgeResolvabilityResult<'_> {
    pub fn success(&self) -> bool {
        matches!(self, EdgeResolvabilityResult::Success)
    }
}

/// `Edge<T = Move>`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Edge {
    pub head: NodeId,
    pub tail: NodeId,
    pub r#move: MoveId,
}

impl Edge {
    pub fn new(head: NodeId, r#move: MoveId, tail: NodeId) -> Self {
        Edge { head, tail, r#move }
    }
}

/// `isEntityEdge(edge)`.
pub fn is_entity_edge(edge: &Edge) -> bool {
    edge.r#move.is_entity()
}

/// `assertEntityEdge(edge)`. Takes the graph to print the edge (`${edge}`) in the error.
// TS: defined here and never called in `src/` either.
#[allow(dead_code)]
pub fn assert_entity_edge(graph: &Graph<'_>, edge: EdgeId) -> JsResult<()> {
    if !is_entity_edge(graph.edge(edge)) {
        return Err(JsError::error(format!(
            "Expected edge to be Edge<EntityMove>, but got {}",
            graph.edge_to_string(edge)
        )));
    }
    Ok(())
}

/// `isAbstractEdge(edge)`.
pub fn is_abstract_edge(edge: &Edge) -> bool {
    edge.r#move.is_abstract()
}

/// `assertAbstractEdge(edge)`. Takes the graph to print the edge in the error.
pub fn assert_abstract_edge(graph: &Graph<'_>, edge: EdgeId) -> JsResult<()> {
    if !is_abstract_edge(graph.edge(edge)) {
        return Err(JsError::error(format!(
            "Expected edge to be Edge<AbstractMove>, but got {}",
            graph.edge_to_string(edge)
        )));
    }
    Ok(())
}

/// `isFieldEdge(edge)`.
pub fn is_field_edge(edge: &Edge) -> bool {
    edge.r#move.is_field()
}

/// `assertFieldEdge(edge)`. Takes the graph to print the edge in the error.
pub fn assert_field_edge(graph: &Graph<'_>, edge: EdgeId) -> JsResult<()> {
    if !is_field_edge(graph.edge(edge)) {
        return Err(JsError::error(format!(
            "Expected edge to be Edge<FieldMove>, but got {}",
            graph.edge_to_string(edge)
        )));
    }
    Ok(())
}

/// No record.
const NONE: u32 = u32::MAX;
/// [`Record::meta`]: whether the check succeeded.
const SUCCESS: u32 = 1 << 31;
/// [`Record::meta`]: the position of the labels in [`Resolvability::labels`], above the length.
const LABELS_SHIFT: u32 = 16;
const LABELS_MASK: u32 = (1 << 15) - 1;
/// [`Record::meta`]: the number of graphs.
const LEN_MASK: u32 = (1 << LABELS_SHIFT) - 1;

/// A check of an edge (`setResolvable`): the graphs and labels it was made for, and whether it
/// succeeded. The only failure recorded is a key failure, whose error is built from the edge.
#[derive(Clone, Copy, Debug)]
struct Record {
    /// The edge's next record; its last record's is its first (the list is a ring).
    next: u32,
    /// The one graph of a one-graph check, or (its index) where its graphs start in
    /// [`Resolvability::graphs`] (in id order).
    graphs: GraphNameId,
    /// The number of graphs, the position of the labels and [`SUCCESS`].
    meta: u32,
}

impl Record {
    fn len(&self) -> usize {
        (self.meta & LEN_MASK) as usize
    }

    fn labels(&self) -> usize {
        ((self.meta >> LABELS_SHIFT) & LABELS_MASK) as usize
    }
}

/// `edge.resolvable` of every edge of a graph: each edge's records are a ring through
/// [`Record::next`], in the order they were made, entered at the last one so a record is
/// appended without walking the ring.
#[derive(Debug, Default)]
pub struct Resolvability<'s> {
    /// Per edge, its last record.
    last: Vec<u32>,
    records: Vec<Record>,
    /// The graph lists of the checks made for more than one graph; a list equal to the one
    /// before it is stored once.
    graphs: Vec<GraphNameId>,
    /// Where the last list stored in `graphs` starts.
    last_graphs: u32,
    /// The distinct label values the records were made for.
    labels: Vec<OverrideLabels<'s>>,
}

/// Grows `list` by a quarter when it is full: the record lists are the walk's largest
/// growing arrays, and doubling would leave up to half of them unused at the peak.
fn reserve_quarter<T>(list: &mut Vec<T>, additional: usize) {
    if list.capacity() - list.len() < additional {
        list.reserve_exact((list.len() / 4).max(additional).max(1024));
    }
}

impl<'s> Resolvability<'s> {
    /// Room for the records of `edges` edges, made once the graph is built.
    pub fn reserve_edges(&mut self, edges: usize) {
        self.last = vec![NONE; edges];
    }

    fn records_of(&self, edge: EdgeId) -> impl Iterator<Item = &Record> {
        let last = self.last.get(edge.index()).copied().unwrap_or(NONE);
        let mut at = match self.records.get(last as usize) {
            Some(record) => record.next,
            None => NONE,
        };
        std::iter::from_fn(move || {
            let record = self.records.get(at as usize)?;
            at = if at == last { NONE } else { record.next };
            Some(record)
        })
    }

    /// The graphs a record's check was made for.
    fn graphs_of<'r>(&'r self, record: &'r Record) -> &'r [GraphNameId] {
        if record.len() == 1 {
            std::slice::from_ref(&record.graphs)
        } else {
            let at = record.graphs.index();
            &self.graphs[at..at + record.len()]
        }
    }

    /// `getResolvability(graphNames, labelValues)`. The caller's `graphNames` is
    /// `concatIfNotExistsString(visitedGraphs, graphName)`, passed as its two parts.
    pub fn get(
        &self,
        edge: EdgeId,
        visited_graphs: &GraphNameSet,
        graph_name: GraphNameId,
        label_values: &OverrideLabels<'s>,
    ) -> Option<EdgeResolvabilityResult<'s>> {
        self.records_of(edge)
            .find(|r| {
                self.graphs_of(r)
                    .iter()
                    .all(|&g| g == graph_name || visited_graphs.contains(g))
                    && self.labels[r.labels()].matches(label_values)
            })
            .map(|r| result(edge, r.meta & SUCCESS != 0))
    }

    /// `setResolvable(success, graphNames, labelValues, error?)`. A failure is a key failure
    /// (`LazyError::Key(edge)`).
    pub fn set(
        &mut self,
        edge: EdgeId,
        success: bool,
        graph_names: &GraphNameSet,
        label_values: &OverrideLabels<'s>,
    ) -> EdgeResolvabilityResult<'s> {
        let labels = match self.labels.iter().position(|l| l == label_values) {
            Some(at) => at,
            None => {
                self.labels.push(label_values.clone());
                self.labels.len() - 1
            }
        };
        assert!(labels as u32 <= LABELS_MASK, "too many label sets");
        let len = graph_names.len();
        assert!(len as u32 <= LEN_MASK, "too many graphs");
        let graphs = if len == 1 {
            graph_names.iter().next().expect("one graph")
        } else {
            let last = &self.graphs[self.last_graphs as usize..];
            if last.len() != len || !last.iter().copied().eq(graph_names.iter()) {
                reserve_quarter(&mut self.graphs, len);
                self.last_graphs = self.graphs.len() as u32;
                self.graphs.extend(graph_names.iter());
            }
            GraphNameId::from_index(self.last_graphs)
        };
        reserve_quarter(&mut self.records, 1);
        let at = self.records.len() as u32;
        if self.last.len() <= edge.index() {
            self.last.resize(edge.index() + 1, NONE);
        }
        let last = std::mem::replace(&mut self.last[edge.index()], at);
        let next = if last == NONE {
            at
        } else {
            std::mem::replace(&mut self.records[last as usize].next, at)
        };
        self.records.push(Record {
            next,
            graphs,
            meta: len as u32 | (labels as u32) << LABELS_SHIFT | if success { SUCCESS } else { 0 },
        });
        result(edge, success)
    }
}

fn result<'s>(edge: EdgeId, success: bool) -> EdgeResolvabilityResult<'s> {
    if success {
        EdgeResolvabilityResult::Success
    } else {
        EdgeResolvabilityResult::Failure {
            error: LazyError::Key(edge),
        }
    }
}
