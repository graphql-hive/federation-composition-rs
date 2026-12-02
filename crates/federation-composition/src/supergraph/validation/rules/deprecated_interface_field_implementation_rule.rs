//! Port of `src/supergraph/validation/rules/deprecated-interface-field-implementation-rule.ts`.

use crate::graphql_core::GraphQLError;
use crate::supergraph::composition::common::AtomSet;
use crate::supergraph::composition::interface_type::{InterfaceTypeFieldState, InterfaceTypeState};
use crate::supergraph::composition::object_type::{ObjectTypeFieldState, ObjectTypeState};
use crate::supergraph::composition::visitor::SupergraphVisitor;
use crate::supergraph::state::SupergraphState;
use crate::supergraph::validation::validation_context::{SupergraphRule, SupergraphValidationContext};
use crate::utils::js::JsResult;

/// `DeprecatedInterfaceFieldImplementationRule(context, supergraph)`.
/// Visitor callbacks: `ObjectTypeField`, `InterfaceTypeField`.
pub struct DeprecatedInterfaceFieldImplementationRule<'s> {
    supergraph: &'s SupergraphState,
}

impl<'s> SupergraphRule<'s> for DeprecatedInterfaceFieldImplementationRule<'s> {
    const NAME: &'static str = "DeprecatedInterfaceFieldImplementationRule";

    fn new(_context: &mut SupergraphValidationContext, supergraph: &'s SupergraphState) -> JsResult<Self> {
        Ok(DeprecatedInterfaceFieldImplementationRule { supergraph })
    }
}

impl DeprecatedInterfaceFieldImplementationRule<'_> {
    /// `check(typeState, fieldState)`: the type's name and interfaces, and the field's name and
    /// whether it is deprecated.
    fn check(
        &self,
        cx: &mut SupergraphValidationContext,
        type_name: &str,
        interfaces: &AtomSet,
        field_name: &str,
        deprecated: bool,
    ) {
        if !deprecated {
            return;
        }

        for interface_name in interfaces {
            let interface_field = self
                .supergraph
                .interface_types
                .get(interface_name)
                .and_then(|interface| interface.fields.get(field_name));

            if interface_field.is_some_and(|field| field.deprecated.is_none()) {
                cx.report_error(GraphQLError::with_code(
                    format!(
                        "Interface field {interface_name}.{field_name} is not deprecated, so implementation field {type_name}.{field_name} must not be deprecated."
                    ),
                    "INVALID_GRAPHQL",
                ));
            }
        }
    }
}

impl<'s> SupergraphVisitor<'s> for DeprecatedInterfaceFieldImplementationRule<'s> {
    fn object_type_field(
        &mut self,
        cx: &mut SupergraphValidationContext,
        type_state: &'s ObjectTypeState,
        field_state: &'s ObjectTypeFieldState,
    ) -> JsResult<()> {
        let deprecated = field_state.details().deprecated.is_some();
        self.check(
            cx,
            &type_state.name,
            &type_state.interfaces,
            &field_state.name,
            deprecated,
        );
        Ok(())
    }

    fn interface_type_field(
        &mut self,
        cx: &mut SupergraphValidationContext,
        type_state: &'s InterfaceTypeState,
        field_state: &'s InterfaceTypeFieldState,
    ) -> JsResult<()> {
        let deprecated = field_state.deprecated.is_some();
        self.check(
            cx,
            &type_state.name,
            &type_state.interfaces,
            &field_state.name,
            deprecated,
        );
        Ok(())
    }
}
