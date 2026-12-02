//! Port of `src/subgraph/validation/rules/known-type-names-rule.ts`.

use crate::graphql_core::Ancestor;
use crate::graphql_core::Atom;
use crate::graphql_core::{GraphQLError, NodeRef, VisitAction, VisitInfo, Visitor};
use crate::subgraph::validation::validation_context::{SubgraphRule, SubgraphValidationContext};
use crate::utils::collections::IndexSet;
use std::sync::LazyLock;

/// `KnownTypeNamesRule(context)`.
/// Visitor callbacks: `NamedType(node, _1, parent, _2, ancestors)`.
/// Fields: the locals of the TS factory.
pub struct KnownTypeNamesRule<'a> {
    type_names: IndexSet<&'a str>,
}

impl<'a> SubgraphRule<'a> for KnownTypeNamesRule<'a> {
    const NAME: &'static str = "KnownTypeNamesRule";

    fn new(context: &mut SubgraphValidationContext<'a>) -> Self {
        let definitions = &context.get_document().definitions;

        let type_names: IndexSet<&'a str> = definitions
            .iter()
            .filter(|def| is_type_definition_or_extension_node(def.as_node_ref()))
            .filter_map(|def| def.name().map(|name| name.value.as_str()))
            .collect();

        KnownTypeNamesRule { type_names }
    }
}

impl<'a> Visitor<'a, SubgraphValidationContext<'a>> for KnownTypeNamesRule<'a> {
    /// PERF: the kinds the callbacks below act on, so `visit_in_parallel` skips the others.
    fn kinds(&self) -> crate::graphql_core::VisitKinds {
        use crate::graphql_core::{Kind, VisitKinds};
        VisitKinds::enter(&[Kind::NamedType])
    }

    fn enter(
        &mut self,
        node: NodeRef<'a>,
        cx: &mut SubgraphValidationContext<'a>,
        info: &VisitInfo<'a, '_>,
    ) -> VisitAction {
        let NodeRef::NamedType(node) = node else {
            return VisitAction::Continue;
        };

        let type_name = &node.name.value;
        if !self.type_names.contains(type_name.as_str()) {
            let definition_node = info.ancestors.get(2).copied().or(info.parent);
            let is_sdl = definition_node.is_some_and(is_sdl_node);
            if is_sdl && STANDARD_TYPE_NAMES.contains(type_name.as_str()) {
                return VisitAction::Continue;
            }

            cx.report_error(GraphQLError::with_code(
                format!("Unknown type {type_name}"),
                "INVALID_GRAPHQL",
            ));
        }

        VisitAction::Continue
    }
}

fn is_type_definition_or_extension_node(node: NodeRef<'_>) -> bool {
    crate::graphql_core::is_type_definition_node(node) || crate::graphql_core::is_type_extension_node(node)
}

/// `standardTypeNames`: the specified scalar names.
static STANDARD_TYPE_NAMES: LazyLock<IndexSet<Atom>> = LazyLock::new(|| {
    crate::graphql_core::specified_scalar_types()
        .iter()
        .map(|t| t.name.to_string().into())
        .collect()
});

/// `isSDLNode(value)`: a type system definition or extension node (never a list).
fn is_sdl_node(value: Ancestor<'_>) -> bool {
    match value {
        Ancestor::Node(n) => {
            crate::graphql_core::is_type_system_definition_node(n)
                || crate::graphql_core::is_type_system_extension_node(n)
        }
        Ancestor::List(_) => false,
    }
}
