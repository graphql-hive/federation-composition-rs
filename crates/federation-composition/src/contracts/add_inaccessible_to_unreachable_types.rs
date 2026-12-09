//! Port of `src/contracts/add-inaccessible-to-unreachable-types.ts`.

use crate::graphql_core::Atom;
use crate::utils::collections::IndexSet;

use super::reachable_type_filter::{add_directive_on_type, get_reachable_types};
use crate::compose::CompositionSuccess;
use crate::utils::js::JsResult;

/// `addInaccessibleToUnreachableTypes(resolveName, compositionResult)`: adds `@inaccessible`
/// to types unreachable from the public schema (except federation types) and returns a new
/// success container. `composition_result` stands for the TS
/// `Pick<CompositionSuccess, "supergraphDocumentNode" | "publicDocumentNode">`; reading its
/// public document can throw.
pub fn add_inaccessible_to_unreachable_types(
    resolve_name: &dyn Fn(&str, &str) -> String,
    composition_result: &CompositionSuccess,
) -> JsResult<CompositionSuccess> {
    let inaccessible_directive_name = resolve_name("https://specs.apollo.dev/inaccessible", "@inaccessible");
    let federation_types: IndexSet<Atom> = [
        resolve_name("https://specs.apollo.dev/join", "FieldSet"),
        resolve_name("https://specs.apollo.dev/join", "Graph"),
        resolve_name("https://specs.apollo.dev/link", "Import"),
        resolve_name("https://specs.apollo.dev/link", "Purpose"),
        resolve_name("https://specs.apollo.dev/federation", "Policy"),
        resolve_name("https://specs.apollo.dev/federation", "Scope"),
        resolve_name("https://specs.apollo.dev/join", "DirectiveArguments"),
        resolve_name("https://specs.apollo.dev/join", "ContextArgument"),
        resolve_name("https://specs.apollo.dev/join", "FieldValue"),
        resolve_name("https://specs.apollo.dev/context", "ContextFieldValue"),
    ]
    .into_iter()
    .map(Atom::from)
    .collect();

    // we retrieve the list of reachable types from the public api sdl
    let mut reachable_type_names = get_reachable_types(composition_result.public_document_node()?)?;

    // apollo router does not like @inaccessible on federation types...
    for federation_type in federation_types {
        reachable_type_names.insert(federation_type);
    }

    // then we apply the filter to the supergraph SDL (which is the source for the public api sdl)
    // PERF: `addDirectiveOnTypes` on each definition as it is printed, without a document of the
    // supergraph (several times its SDL), which a contract's result would keep.
    Ok(composition_result.with_edited_definitions(|definition| {
        add_directive_on_type(definition, &reachable_type_names, &inaccessible_directive_name)
    }))
}
