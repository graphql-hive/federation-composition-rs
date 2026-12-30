//! Hive's `@cacheControl` (`docs/cache-control.spec.md`). NOTE(port): not in upstream.
//!
//! Subgraphs import `@cacheControl` from the cache link. Composition doesn't interpret hints: it
//! carries each one, as Apollo Server's cache control plugin reads it, from the type or field it's
//! on to the same place in the supergraph, tied to the subgraph that wrote it:
//! `@join__directive(graphs: [...], name: "hive__cacheControl", args: {...})`. Working out a
//! lifetime from them is the router's job.

use crate::cache::{CacheControlScope, CacheVersion};
use crate::graphql_core::{Atom, DirectiveDefinition, Type};

/// The supergraph's link to the spec.
pub fn supergraph_link() -> String {
    format!(r#"@link(url: "{}", for: EXECUTION)"#, CacheVersion::LATEST.url())
}

/// Apollo Server's locations. `UNION` is in the definition so Apollo's compiles, but a hint on a
/// union is an error: `@join__directive` can't go on a union in the supergraph.
const LOCATIONS: [&str; 4] = ["FIELD_DEFINITION", "OBJECT", "INTERFACE", "UNION"];

/// The names `@cacheControl` and its scope enum go by in a subgraph.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CacheControlNames {
    pub directive: Atom,
    pub scope: Atom,
}

/// The definitions composition supplies to a subgraph that imports from the cache link.
pub fn definitions_sdl(names: &CacheControlNames) -> String {
    format!(
        "enum {scope} {{ {public} {private} }}\n\
         directive @{directive}(maxAge: Int, scope: {scope}, inheritMaxAge: Boolean) on {locations}",
        scope = names.scope,
        public = CacheControlScope::Public.as_str(),
        private = CacheControlScope::Private.as_str(),
        directive = names.directive,
        locations = LOCATIONS.join(" | "),
    )
}

/// What makes `definition` differ from this spec's directive, whose scope enum is `scope`. The
/// enum's own values are checked on the enum.
pub fn definition_problem(definition: &DirectiveDefinition, scope: &str) -> Option<String> {
    if definition.repeatable {
        return Some("it's repeatable".into());
    }
    let extra: Vec<&str> = definition
        .locations
        .iter()
        .map(|l| l.value.as_str())
        .filter(|l| !LOCATIONS.contains(l))
        .collect();
    if !extra.is_empty() {
        return Some(format!("it can also go on {}", extra.join(" | ")));
    }
    for argument in &definition.arguments {
        let name = argument.name.value.as_str();
        let expected = match name {
            "maxAge" => "Int",
            "scope" => scope,
            "inheritMaxAge" => "Boolean",
            _ => return Some(format!("it has an argument \"{name}\"")),
        };
        // `scope: CacheControlScope!` is fine too: some servers ask for it.
        let ty = match (&argument.ty, name) {
            (Type::NonNull(n), "scope") => &n.ty,
            (ty, _) => ty,
        };
        if !matches!(ty, Type::Named(n) if n.name.value == expected) {
            return Some(format!("its \"{name}\" argument isn't of type {expected}"));
        }
        // Hints carry only what's written, so a default would be lost.
        if argument.default_value.is_some() {
            return Some(format!("its \"{name}\" argument has a default value"));
        }
    }
    // Duplicate arguments are reported by the graphql rules.
    (definition.arguments.len() != 3).then(|| "it doesn't have all of maxAge, scope and inheritMaxAge".into())
}
