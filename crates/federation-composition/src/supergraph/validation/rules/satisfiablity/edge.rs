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
/// The bit of [`Record::labels`] set for a successful check.
const SUCCESS: u32 = 1 << 31;

/// A check of an edge (`setResolvable`): the graphs and labels it was made for, and whether it
/// succeeded. The only failure recorded is a key failure, whose error is built from the edge.
#[derive(Clone, Copy, Debug)]
struct Record {
    /// The edge's next record, [`NONE`] for its last.
    next: u32,
    /// `graphs[graphs_at..graphs_at + graphs_len]` of [`Resolvability`], in id order.
    graphs_at: u32,
    graphs_len: u32,
    /// The position of the labels in [`Resolvability::labels`], with [`SUCCESS`].
    labels: u32,
}

/// `edge.resolvable` of every edge of a graph: each edge's records are a list through
/// [`Record::next`], in the order they were made.
#[derive(Debug, Default)]
pub struct Resolvability<'s> {
    /// Per edge, its first record.
    first: Vec<u32>,
    records: Vec<Record>,
    graphs: Vec<GraphNameId>,
    /// The distinct label values the records were made for.
    labels: Vec<OverrideLabels<'s>>,
}

impl<'s> Resolvability<'s> {
    /// Room for the first record of `edges` edges, made once the graph is built.
    pub fn reserve_edges(&mut self, edges: usize) {
        self.first = vec![NONE; edges];
    }

    fn records_of(&self, edge: EdgeId) -> impl Iterator<Item = &Record> {
        let mut at = self.first.get(edge.index()).copied().unwrap_or(NONE);
        std::iter::from_fn(move || {
            let record = self.records.get(at as usize)?;
            at = record.next;
            Some(record)
        })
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
                self.graphs[r.graphs_at as usize..(r.graphs_at + r.graphs_len) as usize]
                    .iter()
                    .all(|&g| g == graph_name || visited_graphs.contains(g))
                    && self.labels[(r.labels & !SUCCESS) as usize].matches(label_values)
            })
            .map(|r| result(edge, r.labels & SUCCESS != 0))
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
        let graphs_at = self.graphs.len() as u32;
        self.graphs.extend(graph_names.iter());
        let at = self.records.len() as u32;
        self.records.push(Record {
            next: NONE,
            graphs_at,
            graphs_len: self.graphs.len() as u32 - graphs_at,
            labels: labels as u32 | if success { SUCCESS } else { 0 },
        });

        if self.first.len() <= edge.index() {
            self.first.resize(edge.index() + 1, NONE);
        }
        let mut last = self.first[edge.index()];
        if last == NONE {
            self.first[edge.index()] = at;
        } else {
            while self.records[last as usize].next != NONE {
                last = self.records[last as usize].next;
            }
            self.records[last as usize].next = at;
        }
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
