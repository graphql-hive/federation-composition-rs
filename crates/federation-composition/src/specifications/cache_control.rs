//! Hive's `@cacheControl` (`cache-control.spec.md` in Hive Router). NOTE(port): not in upstream.
//!
//! Subgraphs import `@cacheControl` from the cache link. Composition keeps each hint tied to the subgraph that wrote it:
//! `@join__directive(graphs: [...], name: "hive__cacheControl", args: {...})`.

use crate::graphql_core::{Atom, DirectiveDefinition, Type};

/// The identity of the link subgraphs import `@cacheControl` from, and the supergraph links.
pub const CACHE_LINK_IDENTITY: &str = "https://specs.graphql-hive.com/cache";
/// The `name` of the supergraph's `@join__directive`.
pub const JOIN_DIRECTIVE_NAME: &str = "hive__cacheControl";
/// The supergraph's link to the spec.
pub const SUPERGRAPH_LINK: &str = r#"@link(url: "https://specs.graphql-hive.com/cache/v0.1", for: EXECUTION)"#;

const LOCATIONS: [&str; 2] = ["FIELD_DEFINITION", "OBJECT"];

/// One `@cacheControl`, normalized ([`CacheControl::normalize`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CacheControl {
    pub max_age: Option<u32>,
    /// `scope: PRIVATE`. `PUBLIC` is the same as no scope: `PRIVATE` always wins.
    pub private: bool,
    pub inherit_max_age: bool,
}

impl CacheControl {
    /// `inheritMaxAge: true` drops `maxAge`. `None` when nothing is left.
    pub fn normalize(mut self) -> Option<Self> {
        if self.inherit_max_age {
            self.max_age = None;
        }
        (self != Self::default()).then_some(self)
    }
}

/// The names `@cacheControl` and its scope enum go by in a subgraph.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CacheControlNames {
    pub directive: Atom,
    pub scope: Atom,
}

/// The definitions composition supplies to a subgraph that imports from the cache link.
pub fn definitions_sdl(names: &CacheControlNames) -> String {
    format!(
        "enum {scope} {{ PUBLIC PRIVATE }}\n\
         directive @{directive}(maxAge: Int, scope: {scope}, inheritMaxAge: Boolean) on {locations}",
        scope = names.scope,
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
    }
    // Duplicate arguments are reported by the graphql rules.
    (definition.arguments.len() != 3).then(|| "it doesn't have all of maxAge, scope and inheritMaxAge".into())
}

/// Exactly `PUBLIC` and `PRIVATE`.
pub fn is_scope_enum<'v>(values: impl Iterator<Item = &'v str>) -> bool {
    let mut values: Vec<&str> = values.collect();
    values.sort_unstable();
    values == ["PRIVATE", "PUBLIC"]
}
