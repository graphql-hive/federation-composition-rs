use serde_json::{Number, Value};

/// The value of a `@source` or `@connect` argument, or the object of all arguments of a directive.
/// Build it while walking the directive: lists and objects take ownership of their items.
#[derive(Clone, Debug)]
pub struct Argument(pub(crate) Value);

impl Argument {
    /// An explicit `null`, which is not the same as omitting the argument.
    pub fn null() -> Self {
        Self(Value::Null)
    }

    /// A boolean.
    pub fn bool(value: bool) -> Self {
        Self(Value::Bool(value))
    }

    /// An integer.
    pub fn int(value: i64) -> Self {
        Self(Value::Number(value.into()))
    }

    /// A float, or `None` if it is infinite or not a number.
    pub fn float(value: f64) -> Option<Self> {
        Number::from_f64(value).map(|number| Self(Value::Number(number)))
    }

    /// A string. Do not pass enum names, which are invalid where strings are expected.
    pub fn string(value: impl Into<String>) -> Self {
        Self(Value::String(value.into()))
    }

    /// A list.
    pub fn list(items: Vec<Self>) -> Self {
        Self(items.into_iter().map(|item| item.0).collect())
    }

    /// An object with its fields in declaration order. If a name is repeated, the last value
    /// replaces the first one in its position.
    pub fn object(fields: impl IntoIterator<Item = (String, Self)>) -> Self {
        Self(fields.into_iter().map(|(name, value)| (name, value.0)).collect())
    }
}
