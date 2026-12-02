//! Shared, immutable strings for names.
//!
//! Not in graphql-js. A name is read many times and copied into many places (a subgraph's state,
//! the supergraph's, the supergraph document), so it is an [`Atom`]: a clone shares the one
//! allocation. While an [`InternScope`] is active on the thread, equal strings become one atom,
//! so a name that appears in many subgraphs, or on many nodes of a document, is stored once.

use arcstr::ArcStr;
use std::borrow::Borrow;
use std::cell::RefCell;
use std::collections::HashSet;
use std::fmt;
use std::ops::Deref;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// An immutable string whose clones share one allocation: one pointer, to the reference count,
/// the length and the bytes.
#[derive(Clone, Default, PartialOrd, Ord)]
pub struct Atom(ArcStr);

impl std::hash::Hash for Atom {
    /// The string's hash, as `Borrow<str>` requires.
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.as_str().hash(state);
    }
}

impl PartialEq for Atom {
    /// Interned atoms of equal strings are one allocation, so most equal pairs are found
    /// without reading the strings.
    fn eq(&self, other: &Atom) -> bool {
        ArcStr::ptr_eq(&self.0, &other.0) || *self.0 == *other.0
    }
}

impl Eq for Atom {}

impl Atom {
    /// The string.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Deref for Atom {
    type Target = str;

    fn deref(&self) -> &str {
        &self.0
    }
}

impl AsRef<str> for Atom {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl Borrow<str> for Atom {
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Atom {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl fmt::Debug for Atom {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&*self.0, f)
    }
}

impl From<&str> for Atom {
    fn from(s: &str) -> Self {
        SCOPE.with(|scope| match scope.borrow_mut().as_mut() {
            Some(atoms) => match atoms.get(s) {
                Some(atom) => atom.clone(),
                None => {
                    let atom = Atom(ArcStr::from(s));
                    atoms.insert(atom.clone());
                    atom
                }
            },
            None => Atom(ArcStr::from(s)),
        })
    }
}

impl From<String> for Atom {
    fn from(s: String) -> Self {
        Atom::from(s.as_str())
    }
}

impl From<&String> for Atom {
    fn from(s: &String) -> Self {
        Atom::from(s.as_str())
    }
}

impl From<&Atom> for Atom {
    fn from(s: &Atom) -> Self {
        s.clone()
    }
}

impl From<Atom> for String {
    fn from(s: Atom) -> Self {
        s.0.to_string()
    }
}

impl PartialEq<str> for Atom {
    fn eq(&self, other: &str) -> bool {
        &*self.0 == other
    }
}

impl PartialEq<&str> for Atom {
    fn eq(&self, other: &&str) -> bool {
        &*self.0 == *other
    }
}

impl PartialEq<String> for Atom {
    fn eq(&self, other: &String) -> bool {
        *self.0 == **other
    }
}

impl PartialEq<Atom> for str {
    fn eq(&self, other: &Atom) -> bool {
        self == &*other.0
    }
}

impl PartialEq<Atom> for &str {
    fn eq(&self, other: &Atom) -> bool {
        *self == &*other.0
    }
}

impl PartialEq<Atom> for String {
    fn eq(&self, other: &Atom) -> bool {
        **self == *other.0
    }
}

impl Serialize for Atom {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for Atom {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        String::deserialize(d).map(Atom::from)
    }
}

thread_local! {
    /// The atoms of the active [`InternScope`].
    static SCOPE: RefCell<Option<HashSet<Atom, crate::graphql_core::collections::AHashBuilder>>> = const { RefCell::new(None) };
}

/// While alive, atoms made on this thread from equal strings are one atom. Entering a scope
/// while one is active joins it; the outermost scope frees the table when it ends (the atoms
/// live on where they are used).
#[must_use = "the scope ends when dropped"]
pub struct InternScope {
    outermost: bool,
}

impl InternScope {
    /// Starts a scope, or joins the active one.
    pub fn enter() -> Self {
        let outermost = SCOPE.with(|scope| {
            let mut scope = scope.borrow_mut();
            scope.is_none() && scope.replace(HashSet::default()).is_none()
        });
        InternScope { outermost }
    }
}

impl Drop for InternScope {
    fn drop(&mut self) {
        if self.outermost {
            SCOPE.with(|scope| scope.borrow_mut().take());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atoms_share_an_allocation_inside_a_scope() {
        assert!(!ArcStr::ptr_eq(&Atom::from("User").0, &Atom::from("User").0));
        let scope = InternScope::enter();
        let a = Atom::from("User");
        {
            let _inner = InternScope::enter();
            assert!(ArcStr::ptr_eq(&a.0, &Atom::from(String::from("User")).0));
        }
        assert!(ArcStr::ptr_eq(&a.0, &Atom::from("User").0));
        assert_eq!(a, "User");
        assert_ne!(Atom::from("Query"), a);
        drop(scope);
        assert!(!ArcStr::ptr_eq(&a.0, &Atom::from("User").0));
    }
}
