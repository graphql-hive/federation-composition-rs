//! `@cacheTag` (federation v2.12) is part of the spec a subgraph can import,
//! but this library cannot compose it (Apollo composes it into `@join__directive`), so any use of
//! it fails the composition instead of being dropped from the supergraph.

use crate::graphql_core::{Directive, GraphQLError, NodeRef, VisitAction, VisitInfo, Visitor};
use crate::subgraph::validation::validation_context::{SubgraphRule, SubgraphValidationContext};

/// Reports every `@cacheTag` (or its alias) as `UNSUPPORTED_FEATURE`.
pub struct CacheTagRules {}

impl<'a> SubgraphRule<'a> for CacheTagRules {
    const NAME: &'static str = "CacheTagRules";

    fn new(_context: &mut SubgraphValidationContext<'a>) -> Self {
        CacheTagRules {}
    }
}

impl<'a> Visitor<'a, SubgraphValidationContext<'a>> for CacheTagRules {
    /// PERF: the kinds the callbacks below act on, so `visit_in_parallel` skips the others.
    fn kinds(&self) -> crate::graphql_core::VisitKinds {
        use crate::graphql_core::{Kind, VisitKinds};
        VisitKinds::enter(&[Kind::Directive])
    }

    fn enter(
        &mut self,
        node: NodeRef<'a>,
        cx: &mut SubgraphValidationContext<'a>,
        _info: &VisitInfo<'a, '_>,
    ) -> VisitAction {
        if let NodeRef::Directive(node) = node {
            directive(node, cx);
        }
        VisitAction::Continue
    }
}

fn directive<'a>(node: &'a Directive, context: &mut SubgraphValidationContext<'a>) {
    if !context.is_available_federation_directive("cacheTag", &node.name.value) {
        return;
    }

    context.report_error(GraphQLError::with_code(
        "@cacheTag is not yet supported.",
        "UNSUPPORTED_FEATURE",
    ));
}
