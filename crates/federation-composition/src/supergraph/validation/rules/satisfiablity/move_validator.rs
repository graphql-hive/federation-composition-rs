//! Port of `src/supergraph/validation/rules/satisfiablity/move-validator.ts`.

use std::collections::VecDeque;
use std::rc::Rc;

use super::edge::{is_abstract_edge, is_entity_edge, EdgeId, EdgeResolvabilityResult};
use super::errors::{LazyError, LazyErrors};
use super::finder::{PathFinder, Visited};
use super::graph::Graph;
use super::helpers::OverrideLabels;
use super::moves::{Move, MoveId};
use super::node::{NodeId, NodeTypeState};
use super::operation_path::OperationPath;
use super::selection::{Field, SelectionNode};
use crate::specifications::federation::FederationVersion;
use crate::utils::js::{JsError, JsResult};
use crate::utils::logger::Logger;

/// `MoveRequirement<T = SelectionNode>`. Borrows the selection from the resolved `Selection`
/// (which outlives the check) and shares the paths between the requirements created together.
/// Neither is mutated.
#[derive(Clone, Debug)]
pub struct MoveRequirement<'s, 'a> {
    pub paths: Rc<Vec<OperationPath>>,
    pub selection: &'a SelectionNode<'s>,
}

/// `RequirementResult`.
#[derive(Clone, Debug)]
pub enum RequirementResult<'s, 'a> {
    Success {
        requirements: Vec<MoveRequirement<'s, 'a>>,
    },
    /// The TS carries the errors of the failed paths, which no caller reads.
    Failure,
}

/// `MoveValidator`. Holds the merged graph (named `supergraph` in TS). Cheap to clone; its
/// `PathFinder` is created on demand (`path_finder()`), since the TS one points back at it.
#[derive(Clone)]
pub struct MoveValidator<'s> {
    logger: Logger,
    supergraph: Rc<Graph<'s>>,
}

impl<'s> MoveValidator<'s> {
    pub fn new(logger: &Logger, supergraph: Rc<Graph<'s>>) -> Self {
        MoveValidator {
            logger: logger.create("MoveValidator"),
            supergraph,
        }
    }

    /// `this.pathFinder`.
    fn path_finder(&self) -> PathFinder<'s> {
        PathFinder::new(self.logger.clone(), self.supergraph.clone(), self.clone())
    }

    /// `canResolveSelectionSet(..).success`. The TS also returns the failing requirement's
    /// errors, which no caller reads.
    fn can_resolve_selection_set(
        &self,
        selection_set: &[SelectionNode<'s>],
        path: &OperationPath,
        visited: &mut Visited,
        label_values: &OverrideLabels<'s>,
    ) -> JsResult<bool> {
        // `requirements.unshift(..)` is `push_front`, `requirements.pop()` is `pop_back`.
        let mut requirements: VecDeque<MoveRequirement<'s, '_>> = VecDeque::new();

        let paths = Rc::new(vec![path.clone_path()]);
        for selection in selection_set {
            requirements.push_front(MoveRequirement {
                selection,
                paths: paths.clone(),
            });
        }

        // it's important to pop from the end as we want to process the last added requirement first
        while let Some(requirement) = requirements.pop_back() {
            let result = self.validate_requirement(&requirement, visited, label_values)?;

            match result {
                RequirementResult::Failure => return Ok(false),
                RequirementResult::Success { requirements: inner } => {
                    for inner_requirement in inner {
                        requirements.push_front(inner_requirement);
                    }
                }
            }
        }

        Ok(true)
    }

    /// `requirement.selection` is a `Fragment`.
    fn validate_fragment_requirement<'a>(
        &self,
        requirement: &MoveRequirement<'s, 'a>,
        visited: &mut Visited,
        label_values: &OverrideLabels<'s>,
    ) -> JsResult<RequirementResult<'s, 'a>> {
        let SelectionNode::Fragment(selection) = requirement.selection else {
            return Err(JsError::error("Expected a fragment requirement"));
        };
        let graph = &*self.supergraph;
        self.logger
            .log(|| format!("Validating: ... on {}", selection.type_name));

        let mut next_paths: Vec<OperationPath> = Vec::new();

        // Looks like we hit a fragment spread that matches the current type.
        // It means that it's a fragment spread on an object type, not a union or interface.
        // We can ignore the fragment and continue with the selection set.
        let Some(first_path) = requirement.paths.first() else {
            return Err(JsError::type_error(
                "Cannot read properties of undefined (reading 'tail')",
            ));
        };
        if first_path.tail(graph).map(|t| graph.node(t).type_name) == Some(selection.type_name) {
            return Ok(RequirementResult::Success {
                requirements: selection
                    .selection_set
                    .iter()
                    .map(|s| MoveRequirement {
                        selection: s,
                        paths: requirement.paths.clone(),
                    })
                    .collect(),
            });
        }

        let path_finder = self.path_finder();

        for path in requirement.paths.iter() {
            let start = next_paths.len();
            let found = path_finder.find_direct_paths(
                path,
                selection.type_name,
                None,
                visited.edges(),
                label_values,
                &mut next_paths,
                &mut LazyErrors::discarding(),
            )?;
            if found && self.logger.is_enabled {
                self.logger.log("Possible direct paths:");
                for path in &next_paths[start..] {
                    self.logger.log(|| format!(" {}", path.to_string(graph)));
                }
            }
        }

        // // we could add these as lazy
        // try indirect paths
        for path in requirement.paths.iter() {
            let start = next_paths.len();
            let found = path_finder.find_indirect_paths(
                path,
                selection.type_name,
                None,
                visited,
                label_values,
                &mut next_paths,
                &mut LazyErrors::discarding(),
            )?;
            if found && self.logger.is_enabled {
                self.logger.log("Possible indirect paths:");
                for path in &next_paths[start..] {
                    self.logger.log(|| format!(" {}", path.to_string(graph)));
                }
            }
        }

        if next_paths.is_empty() {
            if self.logger.is_enabled {
                self.logger.log("Could not resolve from:");
                for path in requirement.paths.iter() {
                    self.logger.log(|| format!(" {}", path.to_string(graph)));
                }
            }

            // cannot advance
            return Ok(RequirementResult::Failure);
        }

        if selection.selection_set.is_empty() {
            // we reached the end of the path
            return Ok(RequirementResult::Success {
                requirements: Vec::new(),
            });
        }

        let next_paths = Rc::new(next_paths);
        Ok(RequirementResult::Success {
            requirements: selection
                .selection_set
                .iter()
                .map(|s| MoveRequirement {
                    selection: s,
                    paths: next_paths.clone(),
                })
                .collect(),
        })
    }

    /// `requirement.selection` is a `Field`.
    fn validate_field_requirement<'a>(
        &self,
        requirement: &MoveRequirement<'s, 'a>,
        visited: &mut Visited,
        label_values: &OverrideLabels<'s>,
    ) -> JsResult<RequirementResult<'s, 'a>> {
        let SelectionNode::Field(selection) = requirement.selection else {
            return Err(JsError::error("Expected a field requirement"));
        };
        let graph = &*self.supergraph;
        let &Field {
            field_name, type_name, ..
        } = selection;
        self.logger.log(|| format!("Validating: {type_name}.{field_name}"));

        let mut next_paths: Vec<OperationPath> = Vec::new();
        let path_finder = self.path_finder();

        for path in requirement.paths.iter() {
            let start = next_paths.len();
            let found = path_finder.find_direct_paths(
                path,
                type_name,
                Some(field_name),
                visited.edges(),
                label_values,
                &mut next_paths,
                &mut LazyErrors::discarding(),
            )?;
            if found && self.logger.is_enabled {
                self.logger.log("Possible direct paths:");
                for path in &next_paths[start..] {
                    self.logger.log(|| format!(" {}", path.to_string(graph)));
                }
            }
        }

        // we could add make it lazy
        for path in requirement.paths.iter() {
            let start = next_paths.len();
            let found = path_finder.find_indirect_paths(
                path,
                type_name,
                Some(field_name),
                visited,
                label_values,
                &mut next_paths,
                &mut LazyErrors::discarding(),
            )?;
            if found && self.logger.is_enabled {
                self.logger.log("Possible indirect paths:");
                for path in &next_paths[start..] {
                    self.logger.log(|| format!(" {}", path.to_string(graph)));
                }
            }
        }

        if next_paths.is_empty() {
            self.logger
                .log(|| format!("Failed to resolve field {type_name}.{field_name} from:"));
            if self.logger.is_enabled {
                for path in requirement.paths.iter() {
                    self.logger.log(|| format!(" {}", path.to_string(graph)));
                }
            }

            // cannot advance
            return Ok(RequirementResult::Failure);
        }

        match &selection.selection_set {
            Some(selection_set) if !selection_set.is_empty() => {
                let next_paths = Rc::new(next_paths);
                Ok(RequirementResult::Success {
                    requirements: selection_set
                        .iter()
                        .map(|s| MoveRequirement {
                            selection: s,
                            paths: next_paths.clone(),
                        })
                        .collect(),
                })
            }
            // we reached the end of the path
            _ => Ok(RequirementResult::Success {
                requirements: Vec::new(),
            }),
        }
    }

    fn validate_requirement<'a>(
        &self,
        requirement: &MoveRequirement<'s, 'a>,
        visited: &mut Visited,
        label_values: &OverrideLabels<'s>,
    ) -> JsResult<RequirementResult<'s, 'a>> {
        match requirement.selection {
            SelectionNode::Fragment(_) => self.validate_fragment_requirement(requirement, visited, label_values),
            SelectionNode::Field(_) => self.validate_field_requirement(requirement, visited, label_values),
        }
    }

    /// `edge` is a field edge.
    fn can_access_field_with_override(&self, edge: EdgeId, override_labels: &OverrideLabels<'s>) -> bool {
        let Some(field_move) = self.supergraph.move_of(edge).as_field() else {
            return true;
        };
        let Some(r#override) = field_move.r#override() else {
            return true;
        };

        // the edge is overridden if the expected value is different from the actual value
        // If we have label: "percent(10)":
        //   true will be for the edge field with @override(label: "percent(10)", from: "a") in Subgraph B
        //   false will be for the edge field in Subgraph A
        // If we do not have a label:
        //  true will be for the edge field with @override(from: "a") in Subgraph B
        //  false will be for the edge field in Subgraph A

        let Some(label) = r#override.label.filter(|l| !l.is_empty()) else {
            return r#override.value;
        };

        let Some(value) = override_labels.get(label) else {
            return false;
        };

        r#override.value == value
    }

    #[allow(clippy::too_many_arguments)]
    pub fn is_edge_resolvable(
        &self,
        edge: EdgeId,
        path: &OperationPath,
        visited: &mut Visited,
        label_values: &OverrideLabels<'s>,
    ) -> JsResult<EdgeResolvabilityResult<'s>> {
        let graph = &*self.supergraph;
        let e = graph.edge(edge);
        let tail = graph.node(e.tail);
        self.logger
            .group(|| format!("Checking resolvability of {}", graph.edge_to_string(edge)));
        self.logger
            .log(|| format!("Visited graphs: {}", graph.graph_names.join(visited.graphs(), ",")));

        // Access guards always run and are never cached.
        // Keep this order so override/external errors are reported before context errors.
        if let Move::Field(field_move) = graph.move_of(edge) {
            if !self.can_access_field_with_override(edge, label_values) {
                self.logger.group_end(|| {
                    format!(
                        "Cannot move to {} because it requirement of the override is not met",
                        graph.edge_to_string(edge)
                    )
                });
                return Ok(EdgeResolvabilityResult::Failure {
                    error: LazyError::OverriddenField(edge),
                });
            }

            if is_external(graph, edge) {
                self.logger.group_end(|| {
                    format!(
                        "Cannot move to {} because it is external and cross-graph",
                        graph.edge_to_string(edge)
                    )
                });
                return Ok(EdgeResolvabilityResult::Failure {
                    error: LazyError::External(edge),
                });
            }

            if !path.has_contexts(field_move.required_contexts()) {
                self.logger.group_end(|| {
                    format!(
                        "Cannot move to {} because an ancestor context is missing",
                        graph.edge_to_string(edge)
                    )
                });
                return Ok(EdgeResolvabilityResult::Failure {
                    error: LazyError::RequiredContext(edge),
                });
            }
        }

        let resolvability = graph.get_resolvability(edge, visited.graphs(), tail.graph_name_id(), label_values);

        if let Some(resolvability) = resolvability {
            self.logger.group_end(|| {
                if resolvability.success() {
                    format!("Can move to {}", graph.edge_to_string(edge))
                } else {
                    format!("Cannot move to {} (already visited)", graph.edge_to_string(edge))
                }
            });

            return Ok(resolvability);
        }

        if let Move::Field(field_move) = graph.move_of(edge) {
            if let Some(requires) = field_move.requires() {
                self.logger.log("Detected @requires");

                let mark = visited.mark();
                if graph.is_cross_graph_edge(edge) {
                    visited.add_graph(tail.graph_name_id());
                }
                visited.add_field(requires);
                self.logger
                    .log(|| format!("Visited graphs: {}", graph.graph_names.join(visited.graphs(), ",")));
                visited.push_edge(edge);
                let resolvable = self
                    .can_resolve_selection_set(
                        &requires.selection_set,
                        // A `@requires` selection starts with no ancestor contexts in scope.
                        &path.without_contexts(),
                        visited,
                        label_values,
                    )
                    .map(|resolvable| {
                        resolvable.then(|| graph.set_resolvable(edge, true, visited.graphs(), label_values))
                    });
                visited.rollback(mark);
                if let Some(result) = resolvable? {
                    self.logger
                        .group_end(|| format!("Can move to {}", graph.edge_to_string(edge)));
                    return Ok(result);
                }

                // a connector can supply the representation's required fields without a key to fetch it again.
                // this depends on the incoming path, so it must not populate the edge cache.
                if let Some(source) = path.edge().and_then(|edge| graph.connector_source(edge)) {
                    let mark = visited.mark();
                    visited.add_graph(tail.graph_name_id());
                    let supplied = self.can_resolve_selection_set(
                        &requires.selection_set,
                        &OperationPath::new(source),
                        visited,
                        label_values,
                    );
                    visited.rollback(mark);
                    if supplied? {
                        return Ok(EdgeResolvabilityResult::Success);
                    }
                }

                self.logger.group_end(|| {
                    format!(
                        "Cannot move to {} because @require is not resolvable",
                        graph.edge_to_string(edge)
                    )
                });

                return Ok(EdgeResolvabilityResult::Failure {
                    error: LazyError::Require(edge),
                });
            }

            self.logger
                .group_end(|| format!("Can move to {}", graph.edge_to_string(edge)));
            return Ok(graph.set_resolvable(edge, true, visited.graphs(), label_values));
        }

        if !is_entity_edge(e) && !is_abstract_edge(e) {
            return Err(JsError::error("Expected edge to be entity or abstract"));
        }

        let key_fields = graph.move_of(edge).key_fields();

        let Some(key_fields) = key_fields else {
            self.logger
                .group_end(|| format!("Can move to {}", graph.edge_to_string(edge)));
            return Ok(graph.set_resolvable(edge, true, visited.graphs(), label_values));
        };

        let mark = visited.mark();
        visited.add_graph(tail.graph_name_id());
        visited.add_field(key_fields);

        self.logger.log("Detected @key");
        self.logger
            .log(|| format!("Visited graphs: {}", graph.graph_names.join(visited.graphs(), ",")));
        visited.push_edge(edge);
        let result = self
            .can_resolve_selection_set(&key_fields.selection_set, path, visited, label_values)
            .map(|resolvable| {
                if resolvable {
                    self.logger
                        .group_end(|| format!("Can move to {}", graph.edge_to_string(edge)));
                } else {
                    self.logger.group_end(|| {
                        format!(
                            "Cannot move to {} because key fields are not resolvable",
                            graph.edge_to_string(edge)
                        )
                    });
                }
                graph.set_resolvable(edge, resolvable, visited.graphs(), label_values)
            });
        visited.rollback(mark);
        result
    }
}

/// `MoveValidator.isExternal(edge)`: it only reads the merged graph.
pub fn is_external(graph: &Graph<'_>, edge: EdgeId) -> bool {
    is_external_move(graph, graph.edge(edge).head, graph.edge(edge).r#move)
}

/// [`is_external`] of an edge from `head` with move `move`.
pub fn is_external_move(graph: &Graph<'_>, head: NodeId, r#move: MoveId) -> bool {
    let Move::Field(field_move) = graph.get_move(r#move) else {
        return false;
    };

    let head = graph.node(head);
    if field_move.provided {
        return false;
    }

    let field_name = field_move.field_name.as_str();
    let graph_index = head.graph_index();
    // @interfaceObject types are represented as interfaces,
    // their @external fields must not be treated as locally resolvable.
    let facts = match head.type_state {
        Some(NodeTypeState::Object(type_state)) => type_state.fields.get(field_name).and_then(|field_state| {
            let object_type_state_in_graph = type_state.by_graph.get_in(graph_index)?;
            let field_state_in_graph = field_state.by_graph.get_in(graph_index)?;
            Some(ExternalFacts {
                external: field_state_in_graph.external(),
                version: field_state_in_graph.version,
                used_as_key_in_graph: field_state_in_graph.used_as_key,
                used_as_key: field_state.used_as_key,
                extension: object_type_state_in_graph.extension,
            })
        }),
        Some(NodeTypeState::Interface(type_state)) => type_state.fields.get(field_name).and_then(|field_state| {
            let object_type_state_in_graph = type_state.by_graph.get_in(graph_index)?;
            let field_state_in_graph = field_state.by_graph.get_in(graph_index)?;
            Some(ExternalFacts {
                external: field_state_in_graph.external,
                version: field_state_in_graph.version,
                used_as_key_in_graph: field_state_in_graph.used_as_key,
                used_as_key: field_state.used_as_key,
                extension: object_type_state_in_graph.extension,
            })
        }),
        _ => return false,
    };
    let Some(ExternalFacts {
        external,
        version,
        used_as_key_in_graph,
        used_as_key,
        extension,
    }) = facts
    else {
        return false;
    };

    if !external {
        return false;
    }

    if version == FederationVersion::V1_0 && extension && used_as_key {
        return false;
    }

    if !used_as_key_in_graph {
        return true;
    }

    if extension {
        return false;
    }

    true
}

/// What [`is_external_move`] reads of a field and its type in the head's graph, for object types
/// and for interfaces (`@interfaceObject` types) alike.
struct ExternalFacts {
    external: bool,
    version: FederationVersion,
    used_as_key_in_graph: bool,
    used_as_key: bool,
    extension: bool,
}
