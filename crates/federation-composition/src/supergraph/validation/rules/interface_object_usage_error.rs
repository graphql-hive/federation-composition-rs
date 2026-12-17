//! Port of `src/supergraph/validation/rules/interface-object-usage-error.ts`.

use crate::graphql_core::GraphQLError;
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

        for interface_state_in_graph in interface_state.by_graph.values() {
            if !interface_state_in_graph.is_interface_object {
                return Ok(());
            }
        }

        let mut subgraph_names = cx.graph_ids_to_names(interface_state.by_graph.keys())?;
        subgraph_names.sort();

        cx.report_error(GraphQLError::with_code(
            format!(
                "Type \"{}\" is declared with @interfaceObject in all the subgraphs in which it is defined (it is defined in {} {} but should be defined as an interface in at least one subgraph)",
                interface_state.name,
                if subgraph_names.len() == 1 { "subgraph" } else { "subgraphs" },
                and_list(&subgraph_names, false, Some("\""))
            ),
            "INTERFACE_OBJECT_USAGE_ERROR",
        ));

        Ok(())
    }
}
