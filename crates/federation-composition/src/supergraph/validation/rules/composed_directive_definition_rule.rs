//! Port of `src/supergraph/validation/rules/composed-directive-definition-rule.ts`.

use crate::graphql_core::{Atom, GraphQLError};
use crate::specifications::federation::{compare_federation_versions, parse_federation_version};
use crate::specifications::link::LinkImportKind;
use crate::supergraph::composition::visitor::SupergraphVisitor;
use crate::supergraph::state::{is_composed_directive, SupergraphState};
use crate::supergraph::validation::validation_context::{SupergraphRule, SupergraphValidationContext};
use crate::utils::collections::{IndexMap, IndexSet};
use crate::utils::format::and_list;
use crate::utils::js::JsResult;

struct SubgraphUsingFeature<'s> {
    name: &'s str,
    version: &'s str,
    /// Names of the directives the subgraph defines.
    defined_directives: &'s IndexMap<Atom, crate::subgraph::state::Directive>,
}

#[derive(Default)]
struct Feature<'s> {
    composed_directives: IndexSet<&'s str>,
    subgraphs: Vec<SubgraphUsingFeature<'s>>,
}

/// `ComposedDirectiveDefinitionRule(context, supergraph)`: directives of a core feature that are
/// composed with @composeDirective must be defined in at least one of the subgraphs that compose
/// directives of the latest version of that feature. The supergraph takes directive definitions
/// from those subgraphs. Its body runs in `new` (the TS returns `{}`).
/// Visitor callbacks: none.
pub struct ComposedDirectiveDefinitionRule;

impl<'s> SupergraphRule<'s> for ComposedDirectiveDefinitionRule {
    const NAME: &'static str = "ComposedDirectiveDefinitionRule";

    fn new(context: &mut SupergraphValidationContext, supergraph: &'s SupergraphState) -> JsResult<Self> {
        // Map<linkIdentity, Feature>
        let mut features: IndexMap<&'s str, Feature<'s>> = IndexMap::default();
        // Map<linkIdentity, Set<majorVersion>> over every subgraph linking the feature.
        let mut major_versions: IndexMap<&'s str, IndexSet<u64>> = IndexMap::default();

        for subgraph in supergraph.subgraphs.values() {
            for link in &subgraph.links {
                let Some(version) = link.version.as_deref().filter(|v| !v.is_empty()) else {
                    continue;
                };

                major_versions
                    .entry(link.identity.as_str())
                    .or_default()
                    .insert(parse_federation_version(version).0.to_bits());

                let composed_directives: Vec<&'s str> = link
                    .imports
                    .iter()
                    .filter(|im| im.kind == LinkImportKind::Directive && is_composed_directive(subgraph, im))
                    .map(|im| {
                        let name = im.alias.as_deref().unwrap_or(&im.name);
                        name.strip_prefix('@').unwrap_or(name)
                    })
                    .collect();

                // Only subgraphs that compose directives of the feature take part.
                if composed_directives.is_empty() {
                    continue;
                }

                let feature = features.entry(link.identity.as_str()).or_default();

                feature.composed_directives.extend(composed_directives);

                feature.subgraphs.push(SubgraphUsingFeature {
                    name: &subgraph.graph.name,
                    version,
                    defined_directives: &subgraph.directives,
                });
            }
        }

        for (identity, feature) in &features {
            // A feature linked with different major versions has no latest version to take
            // definitions from: DirectiveCompositionRule reports the mismatch.
            if major_versions.get(identity).is_some_and(|majors| majors.len() > 1) {
                continue;
            }

            let latest_version = feature
                .subgraphs
                .iter()
                .map(|subgraph| subgraph.version)
                .reduce(|latest, version| {
                    if compare_federation_versions(version, latest) > 0.0 {
                        version
                    } else {
                        latest
                    }
                })
                .expect("a feature has at least one subgraph");

            let subgraphs_on_latest_version: Vec<&SubgraphUsingFeature<'_>> = feature
                .subgraphs
                .iter()
                .filter(|subgraph| compare_federation_versions(subgraph.version, latest_version) == 0.0)
                .collect();

            for directive_name in &feature.composed_directives {
                let is_defined = subgraphs_on_latest_version
                    .iter()
                    .any(|subgraph| subgraph.defined_directives.contains_key(*directive_name));

                if is_defined {
                    continue;
                }

                // Apollo composition lists the subgraphs in reverse alphabetical order.
                let mut subgraph_names: Vec<String> = subgraphs_on_latest_version
                    .iter()
                    .map(|subgraph| subgraph.name.to_string())
                    .collect();
                subgraph_names.sort();
                subgraph_names.reverse();
                let plural = subgraph_names.len() > 1;

                context.report_error(GraphQLError::with_code(
                    format!(
                        "Core feature \"{identity}/{latest_version}\" in {} {} {} not have a directive definition for \"@{directive_name}\"",
                        if plural { "subgraphs" } else { "subgraph" },
                        and_list(&subgraph_names, false, Some("\"")),
                        if plural { "do" } else { "does" }
                    ),
                    "DIRECTIVE_COMPOSITION_ERROR",
                ));
            }
        }

        Ok(ComposedDirectiveDefinitionRule)
    }
}

impl<'s> SupergraphVisitor<'s> for ComposedDirectiveDefinitionRule {}
