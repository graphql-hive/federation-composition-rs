//! Port of `src/supergraph/validation/rules/satisfiablity/moves.ts`.
//!
//! `Move` is an interface with three classes. Here an edge holds a [`MoveId`] into its graph's
//! [`Moves`], and [`Move`] is the view of one.

use std::fmt;
use std::rc::Rc;

use super::contexts::ContextMask;
use super::node::FieldName;
use super::selection::Selection;

/// A move as stored on an edge: the kind in the top two bits, and below them the position of the
/// move's data in its graph's [`Moves`]. Edges copied from one another share the id, as the TS
/// edges share the move object.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MoveId(u32);

const KIND_SHIFT: u32 = 30;
const PAYLOAD: u32 = (1 << KIND_SHIFT) - 1;
const FIELD: u32 = 0;
const ABSTRACT: u32 = 1;
const ENTITY: u32 = 2;

impl MoveId {
    fn new(kind: u32, payload: usize) -> Self {
        assert!(payload < PAYLOAD as usize, "too many moves in one graph");
        MoveId(kind << KIND_SHIFT | payload as u32)
    }

    fn kind(self) -> u32 {
        self.0 >> KIND_SHIFT
    }

    fn payload(self) -> u32 {
        self.0 & PAYLOAD
    }

    pub fn is_field(self) -> bool {
        self.kind() == FIELD
    }

    pub fn is_abstract(self) -> bool {
        self.kind() == ABSTRACT
    }

    pub fn is_entity(self) -> bool {
        self.kind() == ENTITY
    }

    /// The same move in a graph whose tables start `fields` and `keys` entries later (see
    /// [`Moves::append`]).
    fn shifted(self, fields: usize, keys: usize) -> Self {
        match self.kind() {
            FIELD => MoveId::new(FIELD, self.payload() as usize + fields),
            _ if self.payload() == PAYLOAD - 1 => self,
            kind => MoveId::new(kind, self.payload() as usize + keys),
        }
    }
}

/// The abstract move without key fields.
const NO_KEY: usize = (PAYLOAD - 1) as usize;

/// The data of a graph's moves: field moves, and the key fields of entity and abstract moves.
#[derive(Debug, Default)]
pub struct Moves<'s> {
    fields: Vec<FieldMove<'s>>,
    keys: Vec<Rc<Selection<'s>>>,
}

impl<'s> Moves<'s> {
    pub fn field(&mut self, m: FieldMove<'s>) -> MoveId {
        self.fields.push(m);
        MoveId::new(FIELD, self.fields.len() - 1)
    }

    /// `new AbstractMove(keyFields)`.
    pub fn abstract_move(&mut self, key_fields: Option<Rc<Selection<'s>>>) -> MoveId {
        match key_fields {
            Some(key_fields) => {
                self.keys.push(key_fields);
                MoveId::new(ABSTRACT, self.keys.len() - 1)
            }
            None => MoveId::new(ABSTRACT, NO_KEY),
        }
    }

    /// `new EntityMove(keyFields)`.
    pub fn entity(&mut self, key_fields: Rc<Selection<'s>>) -> MoveId {
        self.keys.push(key_fields);
        MoveId::new(ENTITY, self.keys.len() - 1)
    }

    pub fn get(&self, id: MoveId) -> Move<'_, 's> {
        match id.kind() {
            FIELD => Move::Field(&self.fields[id.payload() as usize]),
            ABSTRACT if id.payload() as usize == NO_KEY => Move::Abstract(None),
            ABSTRACT => Move::Abstract(Some(&self.keys[id.payload() as usize])),
            _ => Move::Entity(&self.keys[id.payload() as usize]),
        }
    }

    pub fn shrink_to_fit(&mut self) {
        self.fields.shrink_to_fit();
        self.keys.shrink_to_fit();
    }

    /// Moves `other`'s data after this graph's; `other`'s ids become `shift(id)`.
    pub fn append(&mut self, other: Moves<'s>) -> impl Fn(MoveId) -> MoveId {
        let (fields, keys) = (self.fields.len(), self.keys.len());
        self.fields.extend(other.fields);
        self.keys.extend(other.keys);
        move |id: MoveId| id.shifted(fields, keys)
    }
}

/// `Move`: a view of a move in its graph. `instanceof FieldMove` is `matches!(m, Move::Field(_))`.
#[derive(Clone, Copy, Debug)]
pub enum Move<'a, 's> {
    Field(&'a FieldMove<'s>),
    /// `AbstractMove` and its key fields.
    Abstract(Option<&'a Rc<Selection<'s>>>),
    /// `EntityMove` and its key fields.
    Entity(&'a Rc<Selection<'s>>),
}

impl<'a, 's> Move<'a, 's> {
    pub fn as_field(self) -> Option<&'a FieldMove<'s>> {
        match self {
            Move::Field(m) => Some(m),
            _ => None,
        }
    }

    /// The key fields of an entity or abstract move.
    pub fn key_fields(self) -> Option<&'a Rc<Selection<'s>>> {
        match self {
            Move::Entity(k) => Some(k),
            Move::Abstract(k) => k,
            Move::Field(_) => None,
        }
    }
}

impl fmt::Display for Move<'_, '_> {
    /// `toString()`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Move::Field(m) => m.fmt(f),
            Move::Abstract(Some(k)) => write!(f, "🔮 🔑 {k}"),
            Move::Abstract(None) => f.write_str("🔮"),
            Move::Entity(k) => write!(f, "🔑 {k}"),
        }
    }
}

/// `FieldMoveOverride` (non-null). The names borrow from the supergraph state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FieldMoveOverride<'s> {
    pub label: Option<&'s str>,
    pub from_graph_id: Option<&'s str>,
    pub value: bool,
}

/// `FieldMove`. The names borrow from the supergraph state.
#[derive(Clone, Debug, PartialEq)]
pub struct FieldMove<'s> {
    pub type_name: &'s str,
    pub field_name: FieldName<'s>,
    pub provided: bool,
    /// `requires`, `provides`, `override` and the required contexts, which few fields have:
    /// `None` when the field has none of them.
    rare: Option<Box<FieldMoveRare<'s>>>,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct FieldMoveRare<'s> {
    requires: Option<Rc<Selection<'s>>>,
    provides: Option<Rc<Selection<'s>>>,
    /// `_override` (the `override` getter/setter).
    r#override: Option<FieldMoveOverride<'s>>,
    /// Mask of contexts that have to be set by an ancestor for the field's `@fromContext`
    /// arguments to be resolvable.
    required_contexts: ContextMask,
}

impl<'s> FieldMove<'s> {
    pub fn new(
        type_name: &'s str,
        field_name: FieldName<'s>,
        requires: Option<Rc<Selection<'s>>>,
        provides: Option<Rc<Selection<'s>>>,
        r#override: Option<FieldMoveOverride<'s>>,
        provided: bool,
        required_contexts: ContextMask,
    ) -> Self {
        let rare = FieldMoveRare {
            requires,
            provides,
            r#override,
            required_contexts,
        };
        FieldMove {
            type_name,
            field_name,
            provided,
            rare: (rare != FieldMoveRare::default()).then(|| Box::new(rare)),
        }
    }

    pub fn requires(&self) -> Option<&Rc<Selection<'s>>> {
        self.rare.as_ref()?.requires.as_ref()
    }

    pub fn provides(&self) -> Option<&Rc<Selection<'s>>> {
        self.rare.as_ref()?.provides.as_ref()
    }

    pub fn r#override(&self) -> Option<&FieldMoveOverride<'s>> {
        self.rare.as_ref()?.r#override.as_ref()
    }

    pub fn set_override(&mut self, r#override: FieldMoveOverride<'s>) {
        self.rare.get_or_insert_with(Box::default).r#override = Some(r#override);
    }

    /// The mask of contexts the field's `@fromContext` arguments need.
    pub fn required_contexts(&self) -> &ContextMask {
        static ZERO: std::sync::LazyLock<ContextMask> = std::sync::LazyLock::new(ContextMask::zero);
        self.rare.as_ref().map_or(&ZERO, |rare| &rare.required_contexts)
    }
}

impl fmt::Display for FieldMove<'_> {
    /// `toString()` (lazy in TS). Used for logging.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.field_name.as_str())?;

        if let Some(requires) = self.requires() {
            write!(f, " @require({requires})")?;
        }

        if let Some(provides) = self.provides() {
            write!(f, " @provides({provides})")?;
        }

        if self.provided {
            f.write_str(" @provided")?;
        }

        if let Some(r#override) = self.r#override() {
            // `${null}` is "null".
            write!(f, " @override(label: {}", r#override.label.unwrap_or("null"))?;
            write!(f, ", on: {})", r#override.value)?;
        }

        if !self.required_contexts().is_zero() {
            write!(f, " @fromContext(mask: {})", self.required_contexts())?;
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::supergraph::validation::rules::satisfiablity::node::test_field_name;

    fn selection(source: &'static str) -> Rc<Selection<'static>> {
        Rc::new(
            crate::supergraph::validation::rules::satisfiablity::selection::test_selection("User", source, Vec::new()),
        )
    }

    #[test]
    fn field_move_to_string() {
        let plain = FieldMove::new(
            "User",
            test_field_name("name"),
            None,
            None,
            None,
            false,
            ContextMask::zero(),
        );
        assert_eq!(plain.to_string(), "name");

        let full = FieldMove::new(
            "User",
            test_field_name("name"),
            Some(selection("id\n  email")),
            Some(selection("a { b }")),
            Some(FieldMoveOverride {
                label: None,
                from_graph_id: None,
                value: false,
            }),
            true,
            ContextMask::bit(0).or(&ContextMask::bit(2)),
        );
        assert_eq!(
            full.to_string(),
            "name @require(id email) @provides(a { b }) @provided @override(label: null, on: false) @fromContext(mask: 5)"
        );

        let labelled = FieldMove::new(
            "User",
            test_field_name("name"),
            None,
            None,
            Some(FieldMoveOverride {
                label: Some("percent(5)"),
                from_graph_id: Some("a"),
                value: true,
            }),
            false,
            ContextMask::zero(),
        );
        assert_eq!(labelled.to_string(), "name @override(label: percent(5), on: true)");
    }

    #[test]
    fn abstract_and_entity_move_to_string() {
        let mut moves = Moves::default();
        let none = moves.abstract_move(None);
        let key = moves.abstract_move(Some(selection("id")));
        let entity = moves.entity(selection("id  name"));
        assert_eq!(moves.get(none).to_string(), "🔮");
        assert_eq!(moves.get(key).to_string(), "🔮 🔑 id");
        assert_eq!(moves.get(entity).to_string(), "🔑 id name");
    }
}
