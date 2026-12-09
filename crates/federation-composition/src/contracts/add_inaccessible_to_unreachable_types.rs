//! Port of `src/contracts/add-inaccessible-to-unreachable-types.ts`.

use crate::graphql::printer::print;
use crate::graphql::transform_supergraph_to_public_schema::get_inaccessible_directive_name;
use crate::graphql_core::{Atom, Definition};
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
    let public_document_node = composition_result.public_document_node()?;
    let mut reachable_type_names = get_reachable_types(public_document_node)?;

    // apollo router does not like @inaccessible on federation types...
    for federation_type in federation_types {
        reachable_type_names.insert(federation_type);
    }

    // then we apply the filter to the supergraph SDL (which is the source for the public api sdl)
    // PERF: `addDirectiveOnTypes` on each definition as it is printed, without a document of the
    // supergraph (several times its SDL), which a contract's result would keep.
    let success = composition_result.with_edited_definitions(|definition| {
        add_directive_on_type(definition, &reachable_type_names, &inaccessible_directive_name)
    });

    // PERF: the new public schema is this one without the unreachable types, so it is printed
    // from it instead of built again from the new SDL. An `@inaccessible` type only removes its
    // own definition (and itself from the interfaces of the types that implement it, which are
    // unreachable too), as long as the public schema reads the directive by the name added here.
    if get_inaccessible_directive_name(&composition_result.schema_definitions()) != inaccessible_directive_name {
        return Ok(success);
    }
    let mut public_sdl = String::new();
    for definition in &public_document_node.definitions {
        if type_name(definition).is_some_and(|name| !reachable_type_names.contains(name)) {
            continue;
        }
        if !public_sdl.is_empty() {
            public_sdl.push_str("\n\n");
        }
        public_sdl.push_str(&print(definition));
    }
    Ok(success.with_public_sdl(public_sdl))
}

/// The name of a type definition, which `addDirectiveOnTypes` edits.
fn type_name(definition: &Definition) -> Option<&str> {
    match definition {
        Definition::ObjectTypeDefinition(n) => Some(&n.name.value),
        Definition::InterfaceTypeDefinition(n) => Some(&n.name.value),
        Definition::UnionTypeDefinition(n) => Some(&n.name.value),
        Definition::EnumTypeDefinition(n) => Some(&n.name.value),
        Definition::InputObjectTypeDefinition(n) => Some(&n.name.value),
        Definition::ScalarTypeDefinition(n) => Some(&n.name.value),
        _ => None,
    }
}
