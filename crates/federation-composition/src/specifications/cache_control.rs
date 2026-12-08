//! Hive's `@cacheControl` (`cache-control.spec.md` in Hive Router). NOTE(port): not in upstream.
//!
//! Subgraphs import `@cacheControl` from the cache link, or pass their own matching definition
//! through `@composeDirective`. Composition keeps each hint tied to the subgraph that wrote it:
//! `@join__directive(graphs: [...], name: "hive__cacheControl", args: {...})`.

use crate::graphql_core::{Atom, Definition, DirectiveDefinition, Document, Type};

/// The identity of the link subgraphs import `@cacheControl` from, and the supergraph links.
pub const CACHE_LINK_IDENTITY: &str = "https://specs.graphql-hive.com/cache";
/// The `name` of the supergraph's `@join__directive`.
pub const JOIN_DIRECTIVE_NAME: &str = "hive__cacheControl";
/// The supergraph's link to the spec.
pub const SUPERGRAPH_LINK: &str = r#"@link(url: "https://specs.graphql-hive.com/cache/v0.1", for: EXECUTION)"#;

const LOCATIONS: [&str; 4] = ["FIELD_DEFINITION", "OBJECT", "INTERFACE", "UNION"];

/// One `@cacheControl`, normalized ([`CacheControl::normalize`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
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

    /// The stricter of two hints: the lower `maxAge`, private if either is.
    pub fn stricter(self, other: Self) -> Self {
        let max_age = match (self.max_age, other.max_age) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        CacheControl {
            max_age,
            private: self.private || other.private,
            inherit_max_age: max_age.is_none() && (self.inherit_max_age || other.inherit_max_age),
        }
    }
}

/// The names `@cacheControl` and its scope enum go by in a subgraph.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CacheControlNames {
    pub directive: Atom,
    pub scope: Atom,
    /// Imported from the cache link (composition supplies the definitions), rather than passed
    /// through `@composeDirective`.
    pub linked: bool,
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

/// The scope enum's name, when `definition` is this spec's directive: same arguments and types,
/// a scope enum with exactly `PUBLIC` and `PRIVATE`, locations within the spec's. A scope enum
/// the document doesn't define counts only when it's `supplied_scope`, the one composition adds.
pub fn matching_scope(
    definition: &DirectiveDefinition,
    document: &Document,
    supplied_scope: Option<&str>,
) -> Option<Atom> {
    if definition.repeatable
        || definition.arguments.len() != 3
        || !definition
            .locations
            .iter()
            .all(|l| LOCATIONS.contains(&l.value.as_str()))
    {
        return None;
    }
    let named = |ty: &Type| match ty {
        Type::Named(n) => Some(n.name.value.clone()),
        _ => None,
    };
    let mut scope = None;
    for argument in &definition.arguments {
        match argument.name.value.as_str() {
            "maxAge" if named(&argument.ty).as_deref() == Some("Int") => {}
            "inheritMaxAge" if named(&argument.ty).as_deref() == Some("Boolean") => {}
            "scope" => {
                scope = match &argument.ty {
                    Type::NonNull(n) => named(&n.ty),
                    ty => named(ty),
                };
            }
            _ => return None,
        }
    }
    let scope = scope?;
    let defined = document.definitions.iter().find_map(|d| match d {
        Definition::EnumTypeDefinition(e) if e.name.value == scope => Some(e),
        _ => None,
    });
    match defined {
        Some(e) => is_scope_enum(e.values.iter().map(|v| v.name.value.as_str())).then_some(scope),
        None => (supplied_scope == Some(scope.as_str())).then_some(scope),
    }
}

/// Exactly `PUBLIC` and `PRIVATE`.
pub fn is_scope_enum<'v>(values: impl Iterator<Item = &'v str>) -> bool {
    let mut values: Vec<&str> = values.collect();
    values.sort_unstable();
    values == ["PRIVATE", "PUBLIC"]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_and_stricter() {
        let hint = |max_age, private, inherit_max_age| CacheControl {
            max_age,
            private,
            inherit_max_age,
        };
        assert_eq!(hint(Some(5), false, true).normalize(), Some(hint(None, false, true)));
        assert_eq!(hint(None, false, false).normalize(), None);
        assert_eq!(
            hint(Some(60), false, false).stricter(hint(Some(10), true, false)),
            hint(Some(10), true, false)
        );
        assert_eq!(
            hint(None, false, true).stricter(hint(Some(30), false, false)),
            hint(Some(30), false, false)
        );
    }
}
