//! The crate's `IndexMap`/`IndexSet`: insertion-ordered, with a fast deterministic hasher.
//! See `crate::graphql_core::collections` (the same types, so maps cross the crate boundary as is).
//! Never use `indexmap::IndexMap` directly or a std `HashMap`/`HashSet`.

pub use crate::graphql_core::collections::{AHashBuilder, IndexMap, IndexSet, IndexSetIter};
