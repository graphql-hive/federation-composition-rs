//! Port of `src/supergraph/validation/rules/interface-object-usage-error.ts`.

use crate::graphql_core::GraphQLError;
use crate::specifications::federation::FederationVersion;
use crate::supergraph::composition::interface_type::InterfaceTypeState;
use crate::supergraph::composition::visitor::SupergraphVisitor;
use crate::supergraph::state::SupergraphState;
use crate::supergraph::validation::validation_context::{SupergraphRule, SupergraphValidationContext};
use crate::utils::format::and_list;
use crate::utils::js::JsResult;

/// `InterfaceObjectUsageErrorRule(context, supergraph)`.
/// Visitor callbacks: `InterfaceType`.
pub struct InterfaceObjectUsageErrorRule;

impl<'s> SupergraphRule<'s> for InterfaceObjectUsageErrorRule {
    const NAME: &'static str = "InterfaceObjectUsageErrorRule";

    fn new(_context: &mut SupergraphValidationContext, _supergraph: &'s SupergraphState) -> JsResult<Self> {
        Ok(InterfaceObjectUsageErrorRule)
    }
}

impl<'s> SupergraphVisitor<'s> for InterfaceObjectUsageErrorRule {
    fn interface_type(
        &mut self,
        cx: &mut SupergraphValidationContext,
        interface_state: &'s InterfaceTypeState,
    ) -> JsResult<()> {
        if !interface_state.has_interface_object {
            return Ok(());
        }

        let mut interface_object_subgraphs: Vec<String> = Vec::new();
        let mut fed1_subgraphs_with_interface_key: Vec<String> = Vec::new();
        let mut defined_as_interface_somewhere = false;

        for (graph_id, interface_state_in_graph) in &interface_state.by_graph {
            let graph_name = cx.graph_id_to_name(graph_id)?;

            if interface_state_in_graph.is_interface_object {
                interface_object_subgraphs.push(graph_name);
                continue;
            }

            defined_as_interface_somewhere = true;

            // A Federation 1 subgraph with @key on the interface cannot be relied on
            // to resolve __typename of the implementation types, which @interfaceObject requires.
            if interface_state_in_graph.version == FederationVersion::V1_0 && !interface_state_in_graph.keys.is_empty()
            {
                fed1_subgraphs_with_interface_key.push(graph_name);
            }
        }

        interface_object_subgraphs.sort();
        fed1_subgraphs_with_interface_key.sort();

        if !defined_as_interface_somewhere {
            cx.report_error(GraphQLError::with_code(
                format!(
                    "Type \"{}\" is declared with @interfaceObject in all the subgraphs in which it is defined (it is defined in {} but should be defined as an interface in at least one subgraph)",
                    interface_state.name,
                    print_subgraph_names(&interface_object_subgraphs)
                ),
                "INTERFACE_OBJECT_USAGE_ERROR",
            ));
            return Ok(());
        }

        if !fed1_subgraphs_with_interface_key.is_empty() {
            cx.report_error(GraphQLError::with_code(
                format!(
                    "The @interfaceObject directive is used on type \"{}\" in {}, which requires other subgraphs to resolve its type name via an interface @key. However, @key on an interface in a federation 1 subgraph does not mean it can fulfill the __typename-resolution requirement that @interfaceObject depends on. For {}, either upgrade them to federation 2 subgraphs or remove @key from the type.",
                    interface_state.name,
                    print_subgraph_names(&interface_object_subgraphs),
                    print_subgraph_names(&fed1_subgraphs_with_interface_key)
                ),
                "INTERFACE_OBJECT_USAGE_ERROR",
            ));
        }

        Ok(())
    }
}

fn print_subgraph_names(names: &[String]) -> String {
    format!(
        "{} {}",
        if names.len() == 1 { "subgraph" } else { "subgraphs" },
        and_list(names, false, Some("\""))
    )
}
