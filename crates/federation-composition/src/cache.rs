//! Response caching directives, as composition writes them into the supergraph and
//! [Hive Router](https://github.com/graphql-hive/router) reads them back. NOTE(port): not in
//! upstream.
//!
//! - Hive's `@cacheControl`, imported from [`CACHE_LINK_IDENTITY`] (see
//!   `docs/cache-control.spec.md`). Composition carries each hint into the supergraph as
//!   `@join__directive(name: "hive__cacheControl")`, and the router works out lifetimes from them.
//! - Apollo's `@cacheTag`, composed into `@join__directive(name: "federation__cacheTag")`. A
//!   [`TagFormat`] is what the router can build a cache tag from. Composition rejects any format
//!   that doesn't parse as one, so a supergraph that composes has no format the router can't use.
//!
//! Both sides use this module, so they agree on which spec versions exist, how a hint reads and
//! which tag formats can be built. The module needs no GraphQL parser and no JSON library: the
//! router reads directive arguments with its own and passes plain values in.

/// The `@link` url of Hive's cache spec, without the version.
pub const CACHE_LINK_IDENTITY: &str = "https://specs.graphql-hive.com/cache";

/// The `name` of the supergraph's `@join__directive` that carries a `@cacheControl`.
pub const CACHE_CONTROL_JOIN_DIRECTIVE: &str = "hive__cacheControl";

/// The `@link` url of Apollo's `@cacheTag` spec, which a supergraph with `@cacheTag` links for
/// `EXECUTION`.
pub const CACHE_TAG_LINK: &str = "https://specs.apollo.dev/cacheTag/v0.1";

/// The `name` of the supergraph's `@join__directive` that carries a `@cacheTag`.
pub const CACHE_TAG_JOIN_DIRECTIVE: &str = "federation__cacheTag";

/// A version of Hive's cache spec. Parse the version part of the link, such as `v0.1`, with
/// [`str::parse`]. A version that doesn't parse is one this release doesn't know: composition
/// rejects a subgraph that links it, and the router a supergraph that does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum CacheVersion {
    /// `v0.1`.
    V0_1,
}

impl CacheVersion {
    /// Every version, oldest first.
    pub const ALL: &'static [CacheVersion] = &[CacheVersion::V0_1];

    /// The newest version.
    pub const LATEST: CacheVersion = CacheVersion::V0_1;

    /// The version as it appears in the link, such as `v0.1`.
    fn as_str(self) -> &'static str {
        match self {
            CacheVersion::V0_1 => "v0.1",
        }
    }

    /// The version of a link `url`: `None` when the url isn't one of the spec's,
    /// `Some(Err(version))` when it is but names a version this release doesn't know.
    pub fn of_url(url: &str) -> Option<Result<CacheVersion, &str>> {
        let version = url.strip_prefix(CACHE_LINK_IDENTITY)?.strip_prefix('/')?;
        Some(version.parse().map_err(|_| version))
    }

    /// The link url, such as `https://specs.graphql-hive.com/cache/v0.1`.
    pub fn url(self) -> String {
        format!("{CACHE_LINK_IDENTITY}/{}", self.as_str())
    }
}

impl std::str::FromStr for CacheVersion {
    type Err = &'static str;

    fn from_str(version: &str) -> Result<Self, Self::Err> {
        CacheVersion::ALL
            .iter()
            .copied()
            .find(|known| known.as_str() == version)
            .ok_or("unknown cache spec version")
    }
}

/// `@cacheControl(scope:)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CacheControlScope {
    /// `PUBLIC`: the data can be shared, even between requests with credentials.
    Public,
    /// `PRIVATE`: the data is for one user only.
    Private,
}

impl CacheControlScope {
    /// `PUBLIC` or `PRIVATE`, the enum value's name.
    pub fn as_str(self) -> &'static str {
        match self {
            CacheControlScope::Public => "PUBLIC",
            CacheControlScope::Private => "PRIVATE",
        }
    }

    /// The scope named `name`, or `None` for any other enum value.
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "PUBLIC" => Some(CacheControlScope::Public),
            "PRIVATE" => Some(CacheControlScope::Private),
            _ => None,
        }
    }
}

/// One `@cacheControl` hint: its three arguments.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CacheControl {
    /// `maxAge`, in seconds.
    pub max_age: Option<u32>,
    /// `scope`, as written.
    pub scope: Option<CacheControlScope>,
    /// `inheritMaxAge`.
    pub inherit_max_age: bool,
}

impl CacheControl {
    /// A hint from directive argument values as written. A `maxAge` that isn't a whole number
    /// of seconds that fits a `u32` is left out, and so is a `scope` other than `PUBLIC` or
    /// `PRIVATE`. The result is [read](Self::read) already.
    pub fn from_arguments(max_age: Option<i64>, scope: Option<&str>, inherit_max_age: Option<bool>) -> Self {
        CacheControl {
            max_age: max_age.and_then(|seconds| u32::try_from(seconds).ok()),
            scope: scope.and_then(CacheControlScope::from_name),
            inherit_max_age: inherit_max_age.unwrap_or(false),
        }
        .read()
    }

    /// How Apollo Server's cache control plugin reads a hint: `inheritMaxAge: true` drops
    /// `maxAge`.
    pub fn read(mut self) -> Self {
        if self.inherit_max_age {
            self.max_age = None;
        }
        self
    }

    /// [`Self::read`], or `None` when the hint says nothing.
    pub fn normalize(self) -> Option<Self> {
        let read = self.read();
        (read != Self::default()).then_some(read)
    }
}

/// The start of the cache tags Hive Router labels CDN responses with on its own.
const RESERVED_TAG_PREFIXES: [&str; 2] = ["subgraph-", "type-"];

/// The router's CDN cache tag for everything fetched from `subgraph`.
pub fn subgraph_tag(subgraph: &str) -> String {
    format!("subgraph-{subgraph}")
}

/// The router's CDN cache tag for entities of `type_name` fetched from `subgraph`.
pub fn type_tag(subgraph: &str, type_name: &str) -> String {
    format!("type-{subgraph}-{type_name}")
}

/// The reserved prefix the fixed text at the start of `format` begins with, if any: `subgraph-`
/// or `type-`, the start of the router's own tags ([`subgraph_tag`], [`type_tag`]). A
/// `@cacheTag` format can't start with one, or a CDN purge by one tag would remove the other.
pub fn reserved_prefix(format: &str) -> Option<&'static str> {
    let fixed_start = &format[..format.find('{').unwrap_or(format.len())];
    RESERVED_TAG_PREFIXES
        .into_iter()
        .find(|prefix| fixed_start.starts_with(prefix))
}

/// The [`TagFormat::parse`] error of a `}` outside a value.
const UNMATCHED_CLOSE: &str = "\"}\" without a matching \"{\"";

/// A `@cacheTag(format:)` the router can build tags from: fixed text, and `{$namespace.path}`
/// values such as `{$key.id}` or `{$args.input.id}`.
///
/// It's stricter than the format Apollo accepts. Each value is one path of field names, with
/// spaces only around it: `{ $key.id }` parses, `{$key . id}` and `{$key { id }}` don't. A `}`
/// outside a value doesn't parse either. Whether a CDN header can carry its tags is a separate
/// check, [`TagFormat::cdn_problem`]. Which namespace a value can use, and whether its path
/// exists, depends on where the format is, so [`TagFormat::parse`] doesn't check it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TagFormat {
    parts: Vec<TagFormatPart>,
}

/// A part of a [`TagFormat`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TagFormatPart {
    /// Fixed text.
    Text(Box<str>),
    /// `{$namespace.a.b}`.
    Value {
        /// `$key` or `$args`, with the `$`.
        namespace: Box<str>,
        /// The field names after the namespace, at least one.
        path: Vec<Box<str>>,
    },
}

impl TagFormat {
    /// Parses `format`, such as `product-{$key.id}`. `Err` says why it isn't one.
    pub fn parse(format: &str) -> Result<Self, String> {
        let mut parts = Vec::new();
        let mut rest = format;
        while let Some(start) = rest.find('{') {
            let text = &rest[..start];
            if text.contains('}') {
                return Err(UNMATCHED_CLOSE.into());
            }
            if !text.is_empty() {
                parts.push(TagFormatPart::Text(text.into()));
            }
            let Some(length) = rest[start + 1..].find('}') else {
                return Err("\"{\" without a matching \"}\"".into());
            };
            let value = &rest[start + 1..start + 1 + length];
            if value.contains('{') {
                return Err("\"{\" inside a value: write a path such as \"{$key.id}\", not a selection set".into());
            }
            parts.push(parse_value(value).ok_or_else(|| {
                format!(
                    "\"{{{value}}}\" is not a path such as \"{{$key.id}}\": write \"$\", a namespace and one or more field names, joined by \".\" without spaces"
                )
            })?);
            rest = &rest[start + 1 + length + 1..];
        }
        if rest.contains('}') {
            return Err("a \"}\" closes no \"{\"".into());
        }
        if !rest.is_empty() {
            parts.push(TagFormatPart::Text(rest.into()));
        }
        Ok(TagFormat { parts })
    }

    /// The parts, in order.
    pub fn parts(&self) -> &[TagFormatPart] {
        &self.parts
    }

    /// The values, as `(namespace, path)`.
    pub fn values(&self) -> impl Iterator<Item = (&str, &[Box<str>])> {
        self.parts.iter().filter_map(|part| match part {
            TagFormatPart::Value { namespace, path } => Some((&**namespace, path.as_slice())),
            TagFormatPart::Text(_) => None,
        })
    }
}

impl TagFormat {
    /// Why Hive Router could never send this format's tags in a CDN cache tag header, if it
    /// couldn't: an empty format, or fixed text with a character outside printable ASCII
    /// without space. Composition rejects such formats; the router still uses them for its own
    /// cache, since only the CDN header can't carry them. Values are runtime data the router
    /// checks per tag.
    pub fn cdn_problem(&self) -> Option<String> {
        if self.parts.is_empty() {
            return Some("it is empty, and Hive Router can't send an empty cache tag".into());
        }
        self.parts.iter().find_map(|part| match part {
            TagFormatPart::Text(text) => check_text(text).err(),
            TagFormatPart::Value { .. } => None,
        })
    }
}

/// Whether Hive Router could send `byte` in a cache tag to some CDN: printable ASCII other than
/// space. Each CDN header allows less (no delimiter, Akamai only letters, digits and `-_./+~`),
/// but nothing outside this.
fn sendable_tag_byte(byte: u8) -> bool {
    (0x21..=0x7e).contains(&byte)
}

/// Fixed text the router can send in a CDN cache tag header. A character it can't, such as a
/// space, a control character or a non-ASCII one, makes every tag built from the format
/// unsendable, and every response carrying one uncacheable by the CDN.
fn check_text(text: &str) -> Result<(), String> {
    let Some(c) = text.chars().find(|c| !u8::try_from(*c).is_ok_and(sendable_tag_byte)) else {
        return Ok(());
    };
    let character = match c {
        ' ' => "a space".to_string(),
        _ => format!("\"{}\" (U+{:04X})", c.escape_debug(), u32::from(c)),
    };
    Err(format!(
        "fixed text has {character}: Hive Router sends cache tags in a CDN header, which takes only printable ASCII characters other than space"
    ))
}

/// `$namespace.a.b`, with spaces only around it.
fn parse_value(value: &str) -> Option<TagFormatPart> {
    let mut segments = value.trim().strip_prefix('$')?.split('.');
    let namespace = segments.next().filter(|name| is_name(name))?;
    let path: Vec<Box<str>> = segments.map(Into::into).collect();
    if path.is_empty() || !path.iter().all(|segment| is_name(segment)) {
        return None;
    }
    Some(TagFormatPart::Value {
        namespace: format!("${namespace}").into(),
        path,
    })
}

/// A GraphQL name's characters (the first may be a digit here: it's only ever compared).
fn is_name(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value(namespace: &str, path: &[&str]) -> TagFormatPart {
        TagFormatPart::Value {
            namespace: namespace.into(),
            path: path.iter().map(|segment| (*segment).into()).collect(),
        }
    }

    #[test]
    fn tag_formats() {
        let format = TagFormat::parse("product-{$key.id}-{ $key.country.name }").unwrap();
        assert_eq!(
            format.parts(),
            [
                TagFormatPart::Text("product-".into()),
                value("$key", &["id"]),
                TagFormatPart::Text("-".into()),
                value("$key", &["country", "name"]),
            ]
        );
        assert_eq!(
            TagFormat::parse("products").unwrap().parts(),
            [TagFormatPart::Text("products".into())]
        );
        assert_eq!(
            TagFormat::parse("a,b;c=d/e:f~!{$args.x}#").unwrap().parts(),
            [
                TagFormatPart::Text("a,b;c=d/e:f~!".into()),
                value("$args", &["x"]),
                TagFormatPart::Text("#".into()),
            ]
        );

        for bad in [
            "p-{$key.id",
            "p-$key.id}",
            "p-}{$key.id}",
            "p-{$key.}",
            "p-{$key}",
            "p-{key.id}",
            "p-{$.id}",
            "p-{$key . id}",
            "p-{$key.a b}",
            "p-{$key { id }}",
            "p-{$key.a-b}",
        ] {
            assert!(TagFormat::parse(bad).is_err(), "{bad} parsed");
        }

        assert_eq!(
            TagFormat::parse("p-{$key.id").unwrap_err(),
            r#""{" without a matching "}""#
        );
        assert_eq!(
            TagFormat::parse("p}-{$key.id}").unwrap_err(),
            r#""}" without a matching "{""#
        );
        assert_eq!(
            TagFormat::parse("p-{$key { id }}").unwrap_err(),
            r#""{" inside a value: write a path such as "{$key.id}", not a selection set"#
        );
        assert_eq!(
            TagFormat::parse("p-{$key . id}").unwrap_err(),
            r#""{$key . id}" is not a path such as "{$key.id}": write "$", a namespace and one or more field names, joined by "." without spaces"#
        );
    }

    #[test]
    fn cdn_problem() {
        let problem = |format: &str| TagFormat::parse(format).unwrap().cdn_problem();
        let unsendable = |character: &str| {
            Some(format!("fixed text has {character}: Hive Router sends cache tags in a CDN header, which takes only printable ASCII characters other than space"))
        };
        assert_eq!(
            problem(""),
            Some("it is empty, and Hive Router can't send an empty cache tag".into())
        );
        assert_eq!(problem("a b"), unsendable("a space"));
        assert_eq!(problem("{$key.id}\n"), unsendable(r#""\n" (U+000A)"#));
        assert_eq!(problem("pé"), unsendable(r#""é" (U+00E9)"#));
        for bad in ["p-{$key.id} ", "p\t{$key.id}", "p\u{7f}"] {
            assert!(problem(bad).is_some(), "{bad:?} has no problem");
        }
        // Values are runtime data: spaces around a path aren't fixed text.
        assert_eq!(problem("{ $args.x }"), None);
        assert_eq!(problem("a,b;c=d/e:f~!{$args.x}#"), None);
    }

    #[test]
    fn versions() {
        assert_eq!(
            CacheVersion::of_url("https://specs.graphql-hive.com/cache/v0.1"),
            Some(Ok(CacheVersion::V0_1))
        );
        assert_eq!(
            CacheVersion::of_url("https://specs.graphql-hive.com/cache/v9.9"),
            Some(Err("v9.9"))
        );
        assert_eq!(CacheVersion::of_url("https://specs.graphql-hive.com/cachex/v0.1"), None);
        assert_eq!(CacheVersion::of_url("https://specs.apollo.dev/cacheTag/v0.1"), None);
        assert_eq!(CacheVersion::LATEST.url(), "https://specs.graphql-hive.com/cache/v0.1");
    }

    #[test]
    fn hints() {
        let hint = CacheControl::from_arguments(Some(60), Some("PRIVATE"), Some(true));
        assert_eq!(
            hint,
            CacheControl {
                max_age: None,
                scope: Some(CacheControlScope::Private),
                inherit_max_age: true,
            }
        );
        assert_eq!(
            CacheControl::from_arguments(Some(-1), Some("OTHER"), None),
            CacheControl::default()
        );
        assert_eq!(
            CacheControl::from_arguments(Some(10), None, None)
                .normalize()
                .unwrap()
                .max_age,
            Some(10)
        );
        assert_eq!(CacheControl::default().normalize(), None);
    }

    #[test]
    fn router_tags() {
        assert_eq!(subgraph_tag("products"), "subgraph-products");
        assert_eq!(type_tag("products", "Product"), "type-products-Product");
    }
}
