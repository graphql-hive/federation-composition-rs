use std::collections::BTreeSet;

use indexmap::IndexMap;

use super::{Coalesce, Expr, Head, Literal, Member, Method, Selection, Step};

/// The statically known part of the JSON result. `Unknown` never implies additional
/// object fields. An unknown input collection is typed against the schema during expansion.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum OutputShape {
    /// The result depends on an input of unknown shape.
    Unknown,
    /// The selection produces no value.
    Missing,
    /// The result is JSON null.
    Null,
    /// The result is a boolean.
    Boolean,
    /// The result is an integer.
    Integer,
    /// The result is a number that need not be integral.
    Number,
    /// The result is a string whose value is unknown.
    Text,
    /// The result is a known string.
    StringLiteral(String),
    /// An array with the given item shape.
    Array(Box<Self>),
    /// An object with the given field shapes.
    Object(IndexMap<String, Self>),
    /// The possible shapes of alternative results. An empty list of alternatives
    /// is the item shape of an empty array literal.
    OneOf(Vec<Self>),
}

/// A mapping whose output cannot be analyzed safely.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ShapeError {
    /// The expanded mapping exceeded the analysis budget.
    #[error("mapping is too large to validate")]
    TooLarge,
    /// All combinations of the selected objects assign conflicting concrete types.
    #[error("all spread combinations have conflicting literal __typename values")]
    ConflictingTypes,
    /// A method has an invalid receiver or the wrong number of arguments.
    #[error("invalid arguments for ->{0}")]
    InvalidMethod(&'static str),
}

type ShapeResult = Result<OutputShape, ShapeError>;

/// The properties read from a named Connector variable, without its `$` prefix.
/// An empty path reads the whole variable; dynamic reads stop at the known prefix.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct VariablePath {
    /// The variable name without the leading `$`.
    pub variable: String,
    /// The statically known property names, starting at the variable.
    pub path: Vec<String>,
}

impl Selection {
    /// Analyzes known output fields and possible results of list methods, spreads and `->match`.
    /// Returns an error if the mapping exceeds the analysis budget or all spread combinations
    /// have conflicting literal `__typename` values.
    pub fn output_shape(&self) -> Result<OutputShape, ShapeError> {
        self.infer(Vec::new(), false, false)
    }

    /// Returns the argument name when the expression reads `$args.name` directly.
    pub fn direct_argument(&self) -> Option<&str> {
        if let Expr::Path(Head::Variable(name), steps, None) = &self.0 {
            if let [Step::Key(key)] = steps.as_slice() {
                return (name == "args").then_some(key);
            }
        }
        None
    }

    /// Collects the paths that this selection may read from its external variables.
    pub fn variable_paths(&self) -> BTreeSet<VariablePath> {
        self.reads(ReadMode::Dependencies).paths
    }

    /// Collects event inputs, including unrecognized variables. For channel templates,
    /// the empty variable name identifies reads of the unavailable event payload.
    pub fn event_variable_paths(&self, channel: bool) -> BTreeSet<VariablePath> {
        self.reads(ReadMode::Event { channel }).paths
    }

    pub(crate) fn selection_inputs(&self) -> BTreeSet<VariablePath> {
        self.reads(ReadMode::Selection).paths
    }

    pub(crate) fn expression_inputs(&self, early: bool) -> Result<BTreeSet<VariablePath>, String> {
        let reads = self.reads(ReadMode::Expression { early });
        if let Some(reason) = reads.invalid_method {
            return Err(reason);
        }
        Ok(reads.paths)
    }

    pub(crate) fn expression_shape(&self, variables: Vec<(String, OutputShape)>, early: bool) -> ShapeResult {
        // v0.1 and v0.2 do not infer method results
        if early && matches!(&self.0, Expr::Path(_, steps, None) if steps.iter().any(|s| matches!(s, Step::Method(..))))
        {
            return Ok(Unknown);
        }
        self.infer(variables, false, !early)
    }

    pub(crate) fn infer(
        &self,
        bindings: Vec<(String, OutputShape)>,
        check_comparisons: bool,
        check_first: bool,
    ) -> ShapeResult {
        let mut state = Shapes {
            check_comparisons,
            check_first,
            bindings,
            remaining: 10_000,
            selection_depth: 0,
        };
        shape(&self.0, &Unknown, &Unknown, &mut state)
    }

    pub(crate) fn maps_from_variable(&self, path: &[String]) -> bool {
        fn external(expr: &Expr, path: &[String], inherited: bool) -> bool {
            let (fields, source) = match expr {
                Expr::Fields(fields) | Expr::Object(fields) | Expr::LegacyObject(fields) => (fields, inherited),
                Expr::Path(head, steps, children) => {
                    let mut source = match head {
                        Head::Variable(name) => EXTERNAL_VARIABLES.contains(&name.as_str()) || inherited,
                        Head::Expression(inner) | Head::Literal(inner) => external(inner, &[], inherited),
                        _ => inherited,
                    };
                    for step in steps {
                        match step {
                            Step::Key(_) | Step::Optional | Step::Method(Method::First | Method::As, _) => {}
                            Step::Method(Method::Echo, Some(args)) => {
                                source = args.first().is_some_and(|arg| external(arg, &[], source));
                            }
                            _ => source = false,
                        }
                    }
                    let Some(fields) = children else {
                        return source;
                    };
                    (fields, source)
                }
                _ => return false,
            };
            let Some((name, rest)) = path.split_first() else {
                return false;
            };
            fields.iter().any(|member| match &member.name {
                Some(key) => key == name && external(&member.value, rest, source),
                None => external(&member.value, path, source),
            })
        }
        external(&self.0, path, false)
    }

    pub(crate) fn legacy_shape(&self) -> ShapeResult {
        // legacy selection groups come from syntax, not the result of a method or literal
        fn group(expr: &Expr) -> ShapeResult {
            let (Expr::Fields(members) | Expr::Path(_, _, Some(members))) = expr else {
                return Ok(Unknown);
            };
            let mut result = Object(IndexMap::new());
            let mut remaining = 10_000;
            for member in members {
                let child = group(&member.value)?;
                let fragment = match &member.name {
                    Some(name) => Object(IndexMap::from([(name.clone(), child)])),
                    None => child,
                };
                result = merge_shape(result, fragment, &mut remaining)?;
            }
            Ok(result)
        }
        group(&self.0)
    }

    pub(crate) fn has_group(&self) -> bool {
        matches!(self.0, Expr::Fields(_) | Expr::Object(_) | Expr::Path(_, _, Some(_)))
    }

    pub(crate) fn is_empty(&self) -> bool {
        matches!(&self.0, Expr::Fields(fields) if fields.is_empty())
    }

    fn reads(&self, mode: ReadMode) -> Reads {
        let mut reads = Reads {
            mode,
            ..Reads::default()
        };
        // the implicit response body has no variable name
        let root =
            (!matches!(mode, ReadMode::Dependencies | ReadMode::Event { channel: false })).then(|| VariablePath {
                variable: String::new(),
                path: Vec::new(),
            });
        let result = reads.expr(&self.0, &root, &root);
        reads.record(result);
        while let Some(observed) = reads.observed.pop_last() {
            let read_more = reads
                .paths
                .range(observed.clone()..)
                .next()
                .is_some_and(|path| path.variable == observed.variable && path.path.starts_with(&observed.path));
            if !read_more {
                reads.paths.insert(observed);
            }
        }
        reads
    }
}

use OutputShape::*;

const EXTERNAL_VARIABLES: &[&str] = &[
    "args", "batch", "config", "context", "env", "request", "response", "status", "this",
];

struct Shapes {
    check_comparisons: bool,
    check_first: bool,
    bindings: Vec<(String, OutputShape)>,
    remaining: usize,
    selection_depth: usize,
}

impl OutputShape {
    // count the expanded tree, not just the syntax that produced it
    pub(crate) fn charge(&self, remaining: &mut usize, depth: usize) -> Result<(), ShapeError> {
        if depth > super::MAX_DEPTH {
            return Err(ShapeError::TooLarge);
        }
        // copied strings and keys can be much larger than the nodes themselves
        let bytes = match self {
            StringLiteral(value) => value.len(),
            Object(fields) => fields.keys().map(String::len).sum(),
            _ => 0,
        };
        *remaining = remaining.checked_sub(1 + bytes / 1024).ok_or(ShapeError::TooLarge)?;
        match self {
            Object(fields) => fields.values().try_for_each(|item| item.charge(remaining, depth + 1)),
            Array(item) => item.charge(remaining, depth + 1),
            OneOf(items) => items.iter().try_for_each(|item| item.charge(remaining, depth + 1)),
            _ => Ok(()),
        }
    }

    fn alternatives(shapes: impl IntoIterator<Item = Self>) -> Self {
        Self::try_alternatives(shapes.into_iter().map(Ok)).expect("infallible shapes")
    }

    fn try_alternatives(shapes: impl IntoIterator<Item = ShapeResult>) -> ShapeResult {
        let mut alternatives = Vec::new();
        for shape in shapes {
            match shape? {
                OneOf(items) => {
                    for shape in items {
                        if !alternatives.contains(&shape) {
                            alternatives.push(shape);
                        }
                    }
                }
                shape if !alternatives.contains(&shape) => alternatives.push(shape),
                _ => {}
            }
        }
        Ok(match alternatives.len() {
            0 => Missing,
            1 => alternatives.pop().unwrap(),
            _ => OneOf(alternatives),
        })
    }

    fn key(&self, key: &str) -> Self {
        match self {
            Object(fields) => fields.get(key).cloned().unwrap_or(Missing),
            Array(item) => Array(Box::new(item.key(key))),
            OneOf(shapes) => Self::alternatives(shapes.iter().map(|shape| shape.key(key))),
            Unknown => Unknown,
            _ => Missing,
        }
    }

    fn item(&self) -> &Self {
        if let Array(item) = self {
            item
        } else {
            self
        }
    }
}

fn shape(expr: &Expr, at: &OutputShape, dollar: &OutputShape, locals: &mut Shapes) -> ShapeResult {
    let output = match expr {
        Expr::Literal(value) => match value {
            Literal::Null => Null,
            Literal::Bool(_) => Boolean,
            Literal::Float(_) => Number,
            Literal::Unsigned(_) | Literal::Negative(_) => Integer,
            Literal::String(text) => StringLiteral(text.clone()),
        },
        Expr::Array(items) if items.is_empty() => Array(Box::new(OneOf(Vec::new()))),
        Expr::Array(items) => Array(Box::new(OutputShape::try_alternatives(
            items.iter().map(|item| shape(item, at, dollar, locals)),
        )?)),
        Expr::Fields(fields) => selection_shape(fields, at, locals)?,
        Expr::Object(fields) | Expr::LegacyObject(fields) => object_shape(fields, at, dollar, locals)?,
        Expr::Coalesce(op, items) => {
            let mut result = Vec::new();
            for (index, item) in items.iter().enumerate() {
                let found = shape(item, at, dollar, locals)?;
                if index + 1 == items.len() {
                    result.push(found);
                    break;
                }
                let mut fallback = false;
                let mut keep = |shape| match shape {
                    Missing => fallback = true,
                    Null if *op == Coalesce::Null => fallback = true,
                    other => {
                        fallback |= other == Unknown;
                        result.push(other);
                    }
                };
                match found {
                    OneOf(items) => items.into_iter().for_each(keep),
                    other => keep(other),
                }
                if !fallback {
                    break;
                }
            }
            OutputShape::alternatives(result)
        }
        Expr::Path(head, steps, fields) => {
            let start = locals.bindings.len();
            let mut result = match head {
                Head::At => at.clone(),
                Head::Dollar => dollar.clone(),
                Head::Key(key) => dollar.key(key),
                Head::Variable(name) => locals
                    .bindings
                    .iter()
                    .rev()
                    .find(|(var, _)| var == name)
                    .map(|(_, value)| value.clone())
                    .unwrap_or(Unknown),
                Head::Literal(expr) | Head::Expression(expr) => shape(expr, at, dollar, locals)?,
            };
            for step in steps {
                result = match step {
                    Step::Key(key) => result.key(key),
                    Step::Optional if result == Null => Missing,
                    Step::Optional => result,
                    Step::Method(Method::As, args) => {
                        if let Some(Expr::Path(Head::Variable(name), steps, None)) =
                            args.as_deref().and_then(|args| args.first())
                        {
                            if steps.is_empty() {
                                let assigned = args
                                    .as_deref()
                                    .and_then(|args| args.get(1))
                                    .map_or_else(|| Ok(result.clone()), |expr| shape(expr, &result, dollar, locals))?;
                                locals.bindings.push((name.clone(), assigned));
                            }
                        }
                        result
                    }
                    Step::Method(method, args) => {
                        method_shape(*method, args.as_deref().unwrap_or_default(), result, dollar, locals)?
                    }
                    Step::UnknownMethod(_, _) => Unknown,
                };
                result.charge(&mut locals.remaining, 0)?;
            }
            if let Some(fields) = fields {
                result = selection_shape(fields, &result, locals)?;
            }
            locals.bindings.truncate(start);
            result
        }
    };
    output.charge(&mut locals.remaining, 0)?;
    Ok(output)
}

fn selection_shape(fields: &[Member], at: &OutputShape, locals: &mut Shapes) -> ShapeResult {
    if locals.remaining == 0 || locals.selection_depth >= super::MAX_DEPTH {
        return Err(ShapeError::TooLarge);
    }
    locals.selection_depth += 1;
    let output = match at {
        Array(item) => Array(Box::new(selection_shape(fields, item, locals)?)),
        OneOf(shapes) => OutputShape::try_alternatives(shapes.iter().map(|at| selection_shape(fields, at, locals)))?,
        Missing => Missing,
        _ => object_shape(fields, at, at, locals)?,
    };
    locals.selection_depth -= 1;
    Ok(output)
}

fn object_shape(fields: &[Member], at: &OutputShape, dollar: &OutputShape, locals: &mut Shapes) -> ShapeResult {
    let mut result = Object(IndexMap::new());
    for member in fields {
        let value = shape(&member.value, at, dollar, locals)?;
        let fragment = match &member.name {
            Some(key) if value != Missing => Object(IndexMap::from([(key.clone(), value)])),
            Some(_) => continue,
            None => value,
        };
        result = merge_shape(result, fragment, &mut locals.remaining)?;
    }
    Ok(result)
}

// before combining two spreads, keep one object per concrete type instead of a product of arms
fn fold_objects(items: Vec<OutputShape>) -> Vec<OutputShape> {
    if items.len() <= 1 {
        return items;
    }
    let mut groups = IndexMap::new();
    let mut other = Vec::new();
    for item in items {
        let Object(fields) = item else {
            other.push(item);
            continue;
        };
        let name = match fields.get("__typename") {
            Some(StringLiteral(name)) => Some(name.clone()),
            None => None,
            _ => {
                other.push(Object(fields));
                continue;
            }
        };
        let (count, group) = groups.entry(name).or_insert_with(|| (0, IndexMap::new()));
        *count += 1;
        for (key, value) in fields {
            group.entry(key).or_insert_with(Vec::new).push(value);
        }
    }
    for (count, group) in groups.into_values() {
        let mut fields = IndexMap::new();
        for (key, mut shapes) in group {
            if shapes.len() < count {
                shapes.push(Missing);
            }
            fields.insert(key, OutputShape::alternatives(shapes));
        }
        other.push(Object(fields));
    }
    other
}

fn merge_shape(left: OutputShape, right: OutputShape, remaining: &mut usize) -> ShapeResult {
    Ok(match (left, right) {
        (Null, _) | (_, Null) => Null,
        (left, Missing) | (Missing, left) | (left, Unknown) | (Unknown, left) => left,
        (left @ OneOf(_), right) | (left, right @ OneOf(_)) => {
            // keep small products exact: nested type conflicts can rule out a whole arm
            let folded = matches!(&left, OneOf(a) if a.len() == 1)
                || matches!(&right, OneOf(b) if b.len() == 1)
                || matches!((&left, &right), (OneOf(a), OneOf(b)) if a.len().saturating_mul(b.len()) > 64);
            let (items, shared, reverse) = match (left, right) {
                (OneOf(a), OneOf(b)) if folded => (fold_objects(a), OutputShape::alternatives(fold_objects(b)), false),
                (OneOf(items), right) => (items, right, false),
                (left, OneOf(items)) => (items, left, true),
                _ => unreachable!(),
            };
            let mut results = Vec::new();
            for item in items {
                shared.charge(remaining, 0)?;
                let result = if reverse {
                    merge_shape(shared.clone(), item, remaining)
                } else {
                    merge_shape(item, shared.clone(), remaining)
                };
                match result {
                    Err(ShapeError::ConflictingTypes) => continue,
                    result => results.push(result?),
                }
            }
            if results.is_empty() {
                return Err(ShapeError::ConflictingTypes);
            }
            // batch keys require a single object, even if folding left only one variant
            match OutputShape::alternatives(results) {
                object @ Object(_) if folded => OneOf(vec![object]),
                other => other,
            }
        }
        (Object(mut a), Object(b)) => {
            if let (Some(StringLiteral(left)), Some(StringLiteral(right))) = (a.get("__typename"), b.get("__typename"))
            {
                if left != right {
                    return Err(ShapeError::ConflictingTypes);
                }
            }
            for (key, value) in b {
                let slot = a.entry(key).or_insert(Missing);
                *slot = merge_shape(std::mem::replace(slot, Missing), value, remaining)?;
            }
            Object(a)
        }
        (Array(a), Array(b)) => Array(Box::new(merge_shape(*a, *b, remaining)?)),
        (_, right) => right,
    })
}

fn method_shape(
    method: Method,
    args: &[Expr],
    at: OutputShape,
    dollar: &OutputShape,
    locals: &mut Shapes,
) -> ShapeResult {
    use Method::*;
    Ok(match method {
        Echo => args
            .first()
            .map_or(Ok(Missing), |expr| shape(expr, &at, dollar, locals))?,
        Match => {
            let arms = args.iter().filter_map(|arg| {
                let Expr::Array(pair) = arg else { return None };
                let [pattern, value] = pair.as_slice() else { return None };
                Some((pattern, value))
            });
            let catch_all = arms
                .clone()
                .any(|(pattern, _)| matches!(pattern, Expr::Path(Head::At, steps, None) if steps.is_empty()));
            OutputShape::try_alternatives(
                arms.map(|(_, value)| shape(value, &at, dollar, locals))
                    .chain((!catch_all).then_some(Ok(Missing))),
            )?
        }
        Map => match args.first() {
            Some(expr) => Array(Box::new(shape(expr, at.item(), dollar, locals)?)),
            None => Missing,
        },
        Filter => Array(Box::new(at.item().clone())),
        Find | First | Last | Get => match at {
            OneOf(items) => OutputShape::try_alternatives(
                items
                    .into_iter()
                    .map(|item| method_shape(method, args, item, dollar, locals)),
            )?,
            Array(inner) if matches!(&*inner, OneOf(items) if items.is_empty()) => Missing,
            Array(inner) => *inner,
            value if method == Get => match (value, args.first()) {
                (Object(mut fields), Some(Expr::Literal(Literal::String(key)))) => {
                    fields.swap_remove(key).unwrap_or(Missing)
                }
                (Text | StringLiteral(_), _) => Text,
                _ => Unknown,
            },
            StringLiteral(value) if method != Find => {
                let ch = if method == First {
                    value.chars().next()
                } else {
                    value.chars().next_back()
                };
                ch.map_or(Missing, |ch| StringLiteral(ch.to_string()))
            }
            Boolean | Integer | Number | Object(_) if method == First && locals.check_first => {
                return Err(ShapeError::InvalidMethod("first"));
            }
            other => other,
        },
        Slice if matches!(at, StringLiteral(_)) => Text,
        Slice | WithError | WithWarning => at,
        As => unreachable!("handled by the path evaluator"),
        Size | ParseInt => Integer,
        Entries => Array(Box::new(Object(IndexMap::from([
            ("key".into(), Text),
            ("value".into(), Unknown),
        ])))),
        Eq | Ne | Gt | Gte | Lt | Lte | In | Contains if !method.accepts(Some(args)) => {
            if locals.check_comparisons {
                return Err(ShapeError::InvalidMethod(method.into()));
            }
            Missing
        }
        Eq | Ne | Gt | Gte | Lt | Lte | Not | And | Or | In | Contains => Boolean,
        Add | Sub | Mul | Mod if at == Integer => {
            for arg in args {
                if shape(arg, &at, dollar, locals)? != Integer {
                    return Ok(Number);
                }
            }
            Integer
        }
        Add | Sub | Mul | Div | Mod => Number,
        JsonParse | JsonStringify | Encode | Decode if !method.accepts(Some(args)) => Missing,
        ToString | JsonStringify | Encode | Trim | TrimStart | TrimEnd | JoinNotNull => Text,
        Decode => match args {
            [Expr::Literal(Literal::String(name))] if name != "json" => Text,
            _ => Unknown,
        },
        Split => Array(Box::new(Text)),
        KeysToCamelCase | KeysToCamelCaseDeep => camel_shape(at, method == KeysToCamelCaseDeep),
        JsonParse => Unknown,
    })
}

fn camel_shape(shape: OutputShape, deep: bool) -> OutputShape {
    use heck::ToLowerCamelCase;
    match shape {
        Object(fields) => {
            let mut normalized = IndexMap::new();
            for (key, value) in fields {
                normalized
                    .entry(key.to_lower_camel_case())
                    .and_modify(|shape| *shape = Unknown)
                    .or_insert_with(|| if deep { camel_shape(value, deep) } else { value });
            }
            Object(normalized)
        }
        Array(item) if deep => Array(Box::new(camel_shape(*item, deep))),
        OneOf(shapes) => OutputShape::alternatives(shapes.into_iter().map(|shape| camel_shape(shape, deep))),
        other => other,
    }
}

impl Method {
    fn accepts_expression(self, args: Option<&[Expr]>) -> bool {
        use Method::*;
        self.accepts(args)
            && args.unwrap_or_default().iter().enumerate().all(|(index, mut arg)| {
                while let Expr::Path(Head::Expression(inner), steps, None) = arg {
                    if !steps.is_empty() {
                        break;
                    }
                    arg = inner;
                }
                if matches!(arg, Expr::Path(..) | Expr::Coalesce(..)) {
                    return true;
                }
                match self {
                    Add | Sub | Mul | Div | Mod => matches!(
                        arg,
                        Expr::Literal(Literal::Unsigned(_) | Literal::Negative(_) | Literal::Float(_))
                    ),
                    Gt | Gte | Lt | Lte => matches!(
                        arg,
                        Expr::Literal(
                            Literal::Unsigned(_) | Literal::Negative(_) | Literal::Float(_) | Literal::String(_)
                        )
                    ),
                    Get => matches!(
                        arg,
                        Expr::Literal(Literal::Unsigned(_) | Literal::Negative(_) | Literal::String(_))
                    ),
                    Filter | Find | And | Or => matches!(arg, Expr::Literal(Literal::Bool(_))),
                    In => matches!(arg, Expr::Array(_)),
                    Split if index == 0 => matches!(arg, Expr::Literal(Literal::String(_))),
                    JoinNotNull => matches!(arg, Expr::Literal(Literal::String(_))),
                    ParseInt | Split => matches!(arg, Expr::Literal(Literal::Unsigned(_) | Literal::Negative(_))),
                    _ => true,
                }
            })
    }

    /// Returns whether the method accepts these arguments. `None` means no parentheses.
    pub fn accepts(self, args: Option<&[Expr]>) -> bool {
        use Method::*;
        let n = args.map_or(0, <[Expr]>::len);
        match self {
            First | Last | Size | Entries | Not | KeysToCamelCase | KeysToCamelCaseDeep | Trim | TrimStart
            | TrimEnd => args.is_none(),
            As => {
                matches!(args.and_then(|a| a.first()), Some(Expr::Path(Head::Variable(_), steps, None)) if steps.is_empty())
                    && n <= 2
            }
            ParseInt => n <= 1,
            ToString | JsonParse | JsonStringify => n == 0,
            Encode | Decode => match args {
                Some([Expr::Literal(Literal::String(codec))]) => {
                    matches!(codec.as_str(), "base64" | "base64url" | "json")
                }
                Some([Expr::Path(..) | Expr::Coalesce(..)]) => true,
                _ => false,
            },
            Echo | Map => n > 0,
            Slice => true,
            Split => {
                (1..=2).contains(&n)
                    && !matches!(args.and_then(|a| a.first()), Some(Expr::Literal(value)) if !matches!(value, Literal::String(_)))
            }
            Match | Add | Sub | Mul | Div | Mod | And | Or => args.is_some(),
            _ => n == 1,
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum ReadMode {
    #[default]
    Dependencies,
    Event {
        channel: bool,
    },
    Selection,
    Expression {
        early: bool,
    },
}

#[derive(Default)]
struct Reads {
    mode: ReadMode,
    invalid_method: Option<String>,
    paths: BTreeSet<VariablePath>,
    observed: BTreeSet<VariablePath>,
    locals: Vec<(String, Option<VariablePath>)>,
}

impl Reads {
    fn record(&mut self, path: Option<VariablePath>) {
        self.paths.extend(path);
    }

    fn expr(&mut self, expr: &Expr, at: &Option<VariablePath>, dollar: &Option<VariablePath>) -> Option<VariablePath> {
        match expr {
            Expr::Literal(_) => None,
            Expr::Coalesce(_, items) | Expr::Array(items) => {
                for item in items {
                    let path = self.expr(item, at, dollar);
                    self.record(path);
                }
                None
            }
            Expr::Fields(fields) | Expr::Object(fields) | Expr::LegacyObject(fields) => {
                let anchor = if matches!(expr, Expr::Fields(_)) { at } else { dollar };
                for field in fields {
                    let path = self.expr(&field.value, at, anchor);
                    self.record(path);
                }
                None
            }
            Expr::Path(head, steps, fields) => {
                let mut path = match head {
                    Head::At => at.clone(),
                    Head::Dollar => dollar.clone(),
                    Head::Variable(name) => {
                        self.locals
                            .iter()
                            .rev()
                            .find(|(var, _)| var == name)
                            .map(|(_, path)| path.clone())
                            .unwrap_or_else(|| {
                                (self.mode != ReadMode::Dependencies || EXTERNAL_VARIABLES.contains(&name.as_str()))
                                    .then(|| VariablePath {
                                        variable: name.clone(),
                                        path: Vec::new(),
                                    })
                            })
                    }
                    Head::Key(key) => dollar.clone().map(|mut path| {
                        path.path.push(key.clone());
                        path
                    }),
                    Head::Expression(expr) | Head::Literal(expr) => self.expr(expr, at, dollar),
                };
                let start = self.locals.len();
                for step in steps {
                    match step {
                        Step::Key(key) => {
                            if let Some(path) = &mut path {
                                path.path.push(key.clone());
                            }
                        }
                        Step::Optional => {}
                        Step::Method(method, args) => {
                            if matches!(self.mode, ReadMode::Expression { early: false })
                                && self.invalid_method.is_none()
                                && !method.accepts_expression(args.as_deref())
                            {
                                let name: &'static str = (*method).into();
                                self.invalid_method = Some(format!("invalid arguments for ->{name}"));
                            }
                            path = self.method(Some(*method), args.as_deref().unwrap_or_default(), path, dollar);
                        }
                        Step::UnknownMethod(name, args) => {
                            if matches!(self.mode, ReadMode::Expression { .. }) && self.invalid_method.is_none() {
                                self.invalid_method = Some(format!("unknown method ->{name}"));
                            }
                            path = self.method(None, args.as_deref().unwrap_or_default(), path, dollar);
                        }
                    }
                }
                if let Some(fields) = fields {
                    self.observed.extend(path.clone());
                    for field in fields {
                        let dependency = self.expr(&field.value, &path, &path);
                        self.record(dependency);
                    }
                    path = None;
                }
                self.locals.truncate(start);
                path
            }
        }
    }

    fn method(
        &mut self,
        method: Option<Method>,
        args: &[Expr],
        path: Option<VariablePath>,
        dollar: &Option<VariablePath>,
    ) -> Option<VariablePath> {
        use Method::*;
        if let ReadMode::Expression { early } = self.mode {
            if !early && method == Some(First) {
                self.observed.extend(path.clone());
            }
            // fixed method results retain namespace restrictions but not the receiver shape
            if (early && method != Some(As))
                || !matches!(
                    method,
                    Some(As | Get | First | Last | Slice | Filter | Find | Map | WithError | WithWarning)
                )
            {
                if let Some(receiver) = &path {
                    if !receiver.variable.is_empty() {
                        self.paths.insert(VariablePath {
                            variable: receiver.variable.clone(),
                            path: Vec::new(),
                        });
                    }
                }
                if !early && method == Some(Echo) {
                    return args.first().and_then(|arg| self.expr(arg, &path, dollar));
                }
                for arg in args {
                    let dependency = self.expr(arg, &path, dollar);
                    self.record(dependency);
                }
                return None;
            }
        }
        match (method, args) {
            (Some(As), [Expr::Path(Head::Variable(name), steps, None), tail @ ..]) if steps.is_empty() => {
                let assignment = tail
                    .first()
                    .map_or_else(|| path.clone(), |expr| self.expr(expr, &path, dollar));
                self.observed.extend(assignment.clone());
                self.locals.push((name.clone(), assignment));
                path
            }
            (Some(First), _) if self.mode == ReadMode::Selection => path.map(|mut path| {
                // the selection validator treats the first item as a field named 0
                path.path.push("0".into());
                path
            }),
            (Some(Get), [Expr::Literal(Literal::String(key)), ..]) if self.mode != ReadMode::Selection => {
                path.map(|mut path| {
                    path.path.push(key.clone());
                    path
                })
            }
            (Some(Echo | Map), [arg, ..]) => {
                self.observed.extend(path.clone());
                self.expr(arg, &path, dollar)
            }
            (Some(Filter | Find), [arg, ..]) => {
                let predicate = self.expr(arg, &path, dollar);
                self.record(predicate);
                path
            }
            (Some(First | Last | As | WithError | WithWarning | Slice), _) => {
                for arg in args {
                    let dependence = self.expr(arg, &path, dollar);
                    self.record(dependence);
                }
                path
            }
            _ => {
                for arg in args {
                    let dependence = self.expr(arg, &path, dollar);
                    self.record(dependence);
                }
                self.record(path);
                None
            }
        }
    }
}
