//! Port of `src/supergraph/validation/rules/satisfiablity/finder.ts`.

use std::rc::Rc;

use super::edge::{is_abstract_edge, EdgeId, EdgeResolvabilityResult};
use super::errors::{LazyError, LazyErrors};
use super::graph::Graph;
use super::helpers::OverrideLabels;
use super::move_validator::MoveValidator;
use super::moves::Move;
use super::node::{FieldName, GraphNameId, GraphNameSet, NodeTypeState};
use super::operation_path::OperationPath;
use super::selection::Selection;
use crate::utils::js::JsResult;
use crate::utils::logger::Logger;

/// What a search used on its way to a path: `visitedEdges`, `visitedGraphs` and
/// `visitedFields` (the key and `@requires` selections, by [`Selection::id`], which is how the
/// TS compares them). The TS copies the three lists at every step (`concat`,
/// `concatIfNotExists*`); here one context is grown as a search descends and rolled back to a
/// [`VisitedMark`] when it returns.
#[derive(Debug, Default)]
pub struct Visited {
    edges: Vec<EdgeId>,
    graphs: GraphNameSet,
    /// The graphs inserted into `graphs`, in order, so a rollback can take them out again.
    added_graphs: Vec<GraphNameId>,
    fields: Vec<u32>,
}

/// The size of a [`Visited`] to roll it back to.
#[derive(Clone, Copy, Debug)]
pub struct VisitedMark {
    edges: usize,
    graphs: usize,
    fields: usize,
}

impl Visited {
    pub fn mark(&self) -> VisitedMark {
        VisitedMark {
            edges: self.edges.len(),
            graphs: self.added_graphs.len(),
            fields: self.fields.len(),
        }
    }

    /// Takes out what was added since `mark`.
    pub fn rollback(&mut self, mark: VisitedMark) {
        self.edges.truncate(mark.edges);
        for graph in self.added_graphs.drain(mark.graphs..) {
            self.graphs.remove(graph);
        }
        self.fields.truncate(mark.fields);
    }

    /// `visitedEdges.concat(edge)`.
    pub fn push_edge(&mut self, edge: EdgeId) {
        self.edges.push(edge);
    }

    /// `concatIfNotExistsString(visitedGraphs, graph)`.
    pub fn add_graph(&mut self, graph: GraphNameId) {
        if !self.graphs.contains(graph) {
            self.graphs.insert(graph);
            self.added_graphs.push(graph);
        }
    }

    /// `concatIfNotExistsFields(visitedFields, selection)`.
    pub fn add_field(&mut self, selection: &Selection<'_>) {
        if !self.fields.contains(&selection.id()) {
            self.fields.push(selection.id());
        }
    }

    pub fn edges(&self) -> &[EdgeId] {
        &self.edges
    }

    pub fn graphs(&self) -> &GraphNameSet {
        &self.graphs
    }

    /// The ids of the visited selections.
    pub fn fields(&self) -> &[u32] {
        &self.fields
    }
}

/// The buffers of a `findIndirectPaths` search, kept by the graph between searches (see
/// [`Graph::take_indirect_search`]) so a search allocates nothing once they have grown.
#[derive(Debug, Default)]
pub struct IndirectSearch {
    /// The queue's steps. A step's visited graphs and fields are its parent's plus at most one
    /// graph and one selection, so a step stores only those instead of copies of the lists.
    steps: Vec<QueueStep>,
    /// `queue`: a step and its path (`None` for the searched path itself).
    queue: Vec<(u32, Option<OperationPath>)>,
    open_edges: Vec<u32>,
}

#[derive(Clone, Copy, Debug)]
struct QueueStep {
    /// `NO_STEP` for the first step.
    parent: u32,
    graph: Option<GraphNameId>,
    field: Option<u32>,
}

const NO_STEP: u32 = u32::MAX;

impl IndirectSearch {
    pub fn clear(&mut self) {
        self.steps.clear();
        self.queue.clear();
        self.open_edges.clear();
    }

    /// Queues `path` with the visited lists of `parent` plus `graph` and `field`.
    fn push(&mut self, parent: u32, graph: Option<GraphNameId>, field: Option<u32>, path: OperationPath) {
        let step = if graph.is_none() && field.is_none() {
            parent
        } else {
            self.steps.push(QueueStep { parent, graph, field });
            (self.steps.len() - 1) as u32
        };
        self.queue.push((step, Some(path)));
    }

    /// Sets `visited` (rolled back to the search's start) to the visited lists of `step`.
    fn enter(&self, step: u32, visited: &mut Visited) {
        let mut at = step;
        while at != NO_STEP {
            let step = self.steps[at as usize];
            if let Some(graph) = step.graph {
                visited.add_graph(graph);
            }
            if let Some(field) = step.field {
                if !visited.fields.contains(&field) {
                    visited.fields.push(field);
                }
            }
            at = step.parent;
        }
    }
}

/// `edge.move.keyFields` of an entity or abstract move (`None` for a field move).
fn key_fields_of<'v, 's>(r#move: Move<'v, 's>) -> Option<&'v Selection<'s>> {
    r#move.key_fields().map(|k| &**k)
}

/// `PathFinder`. Stateless apart from its references, so `MoveValidator` and `Walker` create
/// one when needed (the TS `MoveValidator` owns one that points back at it).
/// The lazy errors it creates may capture `Rc` clones of the graph and a clone of the move
/// validator (see `findDirectPaths`).
#[derive(Clone)]
pub struct PathFinder<'s> {
    logger: Logger,
    graph: Rc<Graph<'s>>,
    move_validator: MoveValidator<'s>,
}

impl<'s> PathFinder<'s> {
    pub fn new(logger: Logger, graph: Rc<Graph<'s>>, move_validator: MoveValidator<'s>) -> Self {
        PathFinder {
            logger,
            graph,
            move_validator,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn find_direct_paths(
        &self,
        path: &OperationPath,
        type_name: &'s str,
        field_name: Option<FieldName<'s>>,
        visited_edges: &[EdgeId],
        label_values: &OverrideLabels<'s>,
        paths: &mut Vec<OperationPath>,
        errors: &mut LazyErrors<'s>,
    ) -> JsResult<bool> {
        let graph = &*self.graph;
        let paths_start = paths.len();
        let errors_start = errors.len();
        let mut failed = false;
        let tail = path.tail_or_root(graph);
        let is_field_target = field_name.is_some();
        // PERF: `id` is only used in log messages, so it is built inside the (lazy) message.
        let id = || match field_name {
            Some(field_name) => format!("{type_name}.{field_name}"),
            None => format!("... on {type_name}"),
        };

        self.logger
            .group(|| format!("Direct paths to {} from: {}", id(), graph.node(tail)));

        let edges = match field_name {
            Some(field_name) => graph.field_edges_of_head(tail, field_name),
            None => graph.abstract_edges_of_head(tail),
        };

        self.logger.log(|| format!("Checking {} edges", edges.len()));

        for (i, &edge) in edges.iter().enumerate() {
            self.logger
                .group(|| format!("Checking #{i} {}", graph.edge_to_string(edge)));
            let e = graph.edge(edge);

            if paths[paths_start..].iter().any(|p| p.tail(graph) == Some(e.tail)) {
                self.logger
                    .group_end(|| format!("Already resolvable tail: {}", graph.edge_to_string(edge)));
                continue;
            }

            if graph.is_cross_graph_edge(edge) {
                self.logger
                    .group_end(|| format!("Cross graph edge: {}", graph.edge_to_string(edge)));
                continue;
            }

            if visited_edges.contains(&edge) {
                self.logger
                    .group_end(|| format!("Already visited: {}", graph.edge_to_string(edge)));
                continue;
            }

            if !is_field_target && is_abstract_edge(e) && graph.node(e.tail).type_name == type_name {
                self.logger
                    .group_end(|| format!("Resolvable: {}", graph.edge_to_string(edge)));
                paths.push(path.moved(graph, edge));
                continue;
            }

            if let (Some(field_name), Move::Field(field_move)) = (field_name, graph.move_of(edge)) {
                if field_move.field_name == field_name {
                    let resolvable = graph.with_visited(|visited| {
                        self.move_validator
                            .is_edge_resolvable(edge, path, visited, label_values)
                    })?;
                    match resolvable {
                        EdgeResolvabilityResult::Failure { error } => {
                            errors.add(error);
                            failed = true;
                            self.logger
                                .group_end(|| format!("Not resolvable: {}", graph.edge_to_string(edge)));
                            continue;
                        }
                        EdgeResolvabilityResult::Success => {
                            self.logger
                                .group_end(|| format!("Resolvable: {}", graph.edge_to_string(edge)));
                            paths.push(path.moved(graph, edge));
                            continue;
                        }
                    }
                }
            }

            self.logger.group_end("Not matching");
        }

        self.logger
            .group_end(|| format!("Found {} direct paths", paths.len() - paths_start));

        if paths.len() > paths_start {
            errors.truncate(errors_start);
            return Ok(true);
        }

        if failed {
            return Ok(false);
        }

        let tail_node = graph.node(tail);

        let Some(field_name) = field_name else {
            if let Some(NodeTypeState::Interface(type_state)) = tail_node.type_state {
                if type_state.has_interface_object {
                    let type_state_in_graph = type_state.by_graph.get_in(tail_node.graph_index());

                    if type_state_in_graph.is_some_and(|g| g.is_interface_object) {
                        // no subgraph can be reached to resolve the implementation type of @interfaceObject type
                        errors.add(LazyError::NoImplementation(tail));
                        return Ok(false);
                    }
                }
            }

            // This is a special case where we are looking for an abstract type, but there are no edges leading to it.
            // It's completely fine, as abstract types are not resolvable by themselves and Federation will handle it (return empty result).
            return Ok(true);
        };

        // The missing field, then the subgraphs that have it but no @key (one lazy error each in TS).
        errors.add(LazyError::MissingFieldOrNoKey {
            tail,
            type_name,
            field_name,
        });

        Ok(false)
    }

    #[allow(clippy::too_many_arguments)]
    fn find_field_indirectly(
        &self,
        path: &OperationPath,
        type_name: &'s str,
        field_name: FieldName<'s>,
        visited: &mut Visited,
        label_values: &OverrideLabels<'s>,
        errors: &mut LazyErrors<'s>,
        final_paths: &mut Vec<OperationPath>,
        search: &mut IndirectSearch,
        step: u32,
        resolved_graphs: &mut GraphNameSet,
        edge: EdgeId,
    ) -> JsResult<()> {
        let graph = &*self.graph;
        let e = graph.edge(edge);

        if e.r#move.is_field() {
            self.logger.group_end("Ignored");
            return Ok(());
        }

        let key_fields = key_fields_of(graph.move_of(edge));
        let tail = graph.node(e.tail);

        if resolved_graphs.contains(tail.graph_name_id()) {
            self.logger.group_end("Ignore: already resolved this graph");
            return Ok(());
        }

        // We can skip the edge in case the the graph interface implementation does not provide the field.
        if let Some(NodeTypeState::Interface(type_state)) = tail.type_state {
            let field_in_edge = type_state
                .fields
                .get(field_name.as_str())
                .and_then(|f| f.by_graph.get_in(tail.graph_index()));

            if field_in_edge.is_none() {
                self.logger.group_end("Ignore edge: tail type does not have this field");
                return Ok(());
            }
        }

        // A huge win for performance, is when you do less work :D
        // We can ignore an edge that has already been visited with the same key fields / requirements.
        // The way entity-move edges are created, where every graph points to every other graph:
        //  Graph A: User @key(id) @key(name)
        //  Graph B: User @key(id)
        //  Edges in a merged graph:
        //    - User/A @key(id) -> User/B
        //    - User/B @key(id) -> User/A
        //    - User/B @key(name) -> User/A
        // Allows us to ignore an edge with the same key fields.
        // That's because in some other path, we will or already have checked the other edge.
        if let Some(key_fields) = &key_fields {
            if visited.fields().contains(&key_fields.id()) {
                self.logger.group_end("Ignore: already visited fields");
                return Ok(());
            }
        }

        if is_abstract_edge(e) {
            // prevent a situation where we are doing a second abstract move
            if let Some(tail_edge) = path.edge() {
                if is_abstract_edge(graph.edge(tail_edge)) && key_fields.is_none() {
                    self.logger.group_end("Ignore: cannot do two abstract moves in a row");
                    return Ok(());
                }
            }

            if !graph.is_cross_graph_edge(edge) {
                let new_path = path.moved(graph, edge);
                self.logger.log("Abstract move");
                self.logger
                    .group_end(|| format!("Adding to queue: {}", new_path.to_string(graph)));
                search.push(step, None, None, new_path);
                return Ok(());
            }
        }

        let mark = visited.mark();
        visited.push_edge(edge);
        let resolvable = self
            .move_validator
            .is_edge_resolvable(edge, path, visited, label_values);
        visited.rollback(mark);
        let resolvable = resolvable?;

        if let EdgeResolvabilityResult::Failure { error } = resolvable {
            errors.add(error);
            self.logger.group_end("Not resolvable");
            return Ok(());
        }

        let new_path = path.moved(graph, edge);

        self.logger.log(|| {
            format!(
                "From indirect path, look for direct paths to {type_name}.{field_name} from: {}",
                graph.edge_to_string(edge)
            )
        });
        let found_before = final_paths.len();
        let direct = self.find_direct_paths(
            &new_path,
            type_name,
            Some(field_name),
            &[edge],
            label_values,
            final_paths,
            errors,
        )?;

        let new_path_tail_graph_name = graph.node(graph.edge(edge).tail).graph_name_id();

        if direct {
            self.logger.group_end(|| {
                format!(
                    "Resolvable: {} with {} paths",
                    graph.edge_to_string(edge),
                    final_paths.len() - found_before
                )
            });
            resolved_graphs.insert(new_path_tail_graph_name);
            return Ok(());
        }

        resolved_graphs.insert(new_path_tail_graph_name);

        self.logger.log("Did not find direct paths");
        self.logger
            .group_end(|| format!("Adding to queue: {}", new_path.to_string(graph)));
        search.push(step, Some(tail.graph_name_id()), key_fields.map(|k| k.id()), new_path);

        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn find_type_indirectly(
        &self,
        path: &OperationPath,
        type_name: &'s str,
        visited: &Visited,
        final_paths: &mut Vec<OperationPath>,
        search: &mut IndirectSearch,
        step: u32,
        resolved_graphs: &mut GraphNameSet,
        edge: EdgeId,
    ) {
        let graph = &*self.graph;
        let e = graph.edge(edge);

        if !is_abstract_edge(e) {
            self.logger.group_end("Ignored");
            return;
        }

        let tail = graph.node(e.tail);

        if resolved_graphs.contains(tail.graph_name_id()) {
            self.logger.group_end("Already resolved the graph");
            return;
        }

        let key_fields = key_fields_of(graph.move_of(edge));

        if let Some(key_fields) = &key_fields {
            if visited.fields().contains(&key_fields.id()) {
                self.logger.group_end("Ignore: already visited fields");
                return;
            }
        }

        let new_path = path.moved(graph, edge);

        // If the target is the tail of this edge, we have found a path
        if tail.type_name == type_name {
            resolved_graphs.insert(tail.graph_name_id());
            final_paths.push(new_path);
        } else {
            // Otherwise, we need to continue searching for the target
            search.push(step, None, key_fields.map(|k| k.id()), new_path);
        }
        self.logger.group_end("Resolvable");
    }

    /// `findIndirectPaths(path, typeName, fieldName, visitedEdges, visitedGraphs, visitedFields)`.
    /// `visited` is as it was when the search returns.
    #[allow(clippy::too_many_arguments)]
    pub fn find_indirect_paths(
        &self,
        path: &OperationPath,
        type_name: &'s str,
        field_name: Option<FieldName<'s>>,
        visited: &mut Visited,
        label_values: &OverrideLabels<'s>,
        paths: &mut Vec<OperationPath>,
        errors: &mut LazyErrors<'s>,
    ) -> JsResult<bool> {
        let mut search = self.graph.take_indirect_search();
        let start = visited.mark();
        let result = self.search_indirect_paths(
            path,
            type_name,
            field_name,
            visited,
            label_values,
            &mut search,
            paths,
            errors,
        );
        visited.rollback(start);
        self.graph.give_indirect_search(search);
        result
    }

    #[allow(clippy::too_many_arguments)]
    fn search_indirect_paths(
        &self,
        path: &OperationPath,
        type_name: &'s str,
        field_name: Option<FieldName<'s>>,
        visited: &mut Visited,
        label_values: &OverrideLabels<'s>,
        search: &mut IndirectSearch,
        final_paths: &mut Vec<OperationPath>,
        errors: &mut LazyErrors<'s>,
    ) -> JsResult<bool> {
        let graph = &*self.graph;
        let paths_start = final_paths.len();
        let errors_start = errors.len();
        let tail = path.tail_or_root(graph);
        let source_graph_name = graph.node(tail).graph_name_id();
        // PERF: `id` is only used in log messages, so it is built inside the (lazy) message.
        let id = || match field_name {
            Some(field_name) => format!("{type_name}.{field_name}"),
            None => format!("... on {type_name}"),
        };

        self.logger
            .group(|| format!("Indirect paths to {} from: {}", id(), graph.node(tail)));

        let start = visited.mark();
        search.queue.push((NO_STEP, None));
        let mut resolved_graphs = GraphNameSet::default();
        let mut open_edges = std::mem::take(&mut search.open_edges);

        while let Some((step, queued_path)) = search.queue.pop() {
            let path = queued_path.as_ref().unwrap_or(path);
            visited.rollback(start);
            search.enter(step, visited);
            let tail = path.tail_or_root(graph);
            self.logger.log(|| format!("At path: {}", path.to_string(graph)));
            self.logger
                .log(|| format!("Checking {} edges", graph.indirect_edges_of_head(tail).len()));
            // Edges into a graph visited or resolved when the search reaches this path are all
            // skipped below ("already visited graph", "already resolved"), and the edges taken
            // from here only resolve their own graph, so only the others are read.
            // Likewise the edges whose key fields were used on the way ("already visited fields").
            let edges = graph.indirect_edges_of_head(tail);
            graph.indirect_edges_outside(
                tail,
                visited.graphs(),
                &resolved_graphs,
                visited.fields(),
                &mut open_edges,
            );
            for &i in &open_edges {
                let indirect = &edges[i as usize];
                let edge = indirect.edge;
                self.logger
                    .group(|| format!("Checking #{i} {}", graph.edge_to_string(edge)));
                self.logger
                    .log(|| format!("Visited graphs: {}", graph.graph_names.join(visited.graphs(), ",")));

                let edge_tail_graph_name = indirect.tail_graph();

                if visited.graphs().contains(edge_tail_graph_name) {
                    self.logger.group_end("Ignore: already visited graph");
                    continue;
                }

                if visited.edges().contains(&edge) {
                    self.logger.group_end("Ignore: already visited edge");
                    continue;
                }

                if edge_tail_graph_name == source_graph_name && !indirect.is_abstract() {
                    // Prevent a situation where we are going back to the same graph
                    // The only exception is when we are moving to an abstract type
                    self.logger.group_end("Ignore: we are back to the same graph");
                    continue;
                }

                // What `find_type_indirectly` skips first, checked here so that the common case
                // reads no edge. (The field moves both searches skip are not in the index.)
                if field_name.is_none() && !indirect.is_abstract() {
                    self.logger.group_end("Ignored");
                    continue;
                }
                if resolved_graphs.contains(edge_tail_graph_name) {
                    self.logger.group_end(if field_name.is_some() {
                        "Ignore: already resolved this graph"
                    } else {
                        "Already resolved the graph"
                    });
                    continue;
                }

                if let Some(field_name) = field_name {
                    self.find_field_indirectly(
                        path,
                        type_name,
                        field_name,
                        visited,
                        label_values,
                        errors,
                        final_paths,
                        search,
                        step,
                        &mut resolved_graphs,
                        edge,
                    )?;
                } else {
                    self.find_type_indirectly(
                        path,
                        type_name,
                        visited,
                        final_paths,
                        search,
                        step,
                        &mut resolved_graphs,
                        edge,
                    );
                }
            }
        }
        search.open_edges = open_edges;

        self.logger
            .group_end(|| format!("Found {} indirect paths", final_paths.len() - paths_start));

        if final_paths.len() == paths_start {
            return Ok(false);
        }

        errors.truncate(errors_start);
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::supergraph::validation::rules::satisfiablity::selection::test_selection;

    #[test]
    fn visited_fields_use_equals() {
        let a = test_selection("User", "id", vec![]);
        let same_source = test_selection("User", "id", vec![]);
        let other_type = test_selection("Post", "id", vec![]);
        let mut visited = Visited::default();
        visited.add_field(&a);
        let mark = visited.mark();
        visited.add_field(&same_source);
        assert_eq!(visited.fields().len(), 1);
        visited.add_field(&other_type);
        assert_eq!(visited.fields().len(), 2);
        visited.rollback(mark);
        assert_eq!(visited.fields(), [a.id()]);
    }
}
