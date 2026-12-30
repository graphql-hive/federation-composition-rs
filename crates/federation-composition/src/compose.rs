//! Port of `src/compose.ts`.

use std::cell::OnceCell;
use std::collections::BTreeSet;
use std::fmt;
use std::ops::ControlFlow;

use crate::graphql_core::{
    parse, parse_each_definition, ConstDirective, Definition, Document, FieldDefinition, GraphQLError,
    InputValueDefinition, StringValue, Value,
};

use crate::graphql::printer::print;
use crate::graphql::transform_supergraph_to_public_schema::{
    transform_supergraph_definitions_to_public_schema, transform_supergraph_to_public_schema_in_place,
};
use crate::specifications::cost::CostNames;
use crate::specifications::federation::FederationVersion;
use crate::specifications::link::print_link;
use crate::specifications::{authenticated, context, cost, inaccessible, join, link, policy, requires_scopes, tag};
use crate::subgraph::validation::validate_subgraph::InternalOptions;
use crate::supergraph::state::SupergraphStateBuilder;
use crate::types::{ParsedService, SubgraphSource};
use crate::utils::js::{JsError, JsResult};
use crate::validate::{validate_to_state, ValidatedSupergraph};
use crate::Error;

/// `composeServices(services, __internal?)`.
/// `Err` is a throw escaping the TS (`validate` and the parse of the core schema).
pub fn compose_services(
    services: Vec<ParsedService>,
    internal: Option<&InternalOptions>,
) -> JsResult<CompositionResult> {
    compose_sources(services.into_iter().map(SubgraphSource::from).collect(), internal)
}

/// [`compose_services`] of SDL subgraphs, each parsed when read and dropped right after (see
/// `validate_subgraphs`), with the `__internal` options.
pub fn compose_services_sdl(
    services: &[crate::types::ServiceDefinition],
    internal: Option<&InternalOptions>,
) -> JsResult<CompositionResult> {
    compose_sources(crate::types::sources(services), internal)
}

/// [`compose_services_sdl`] taking the services, so each subgraph's SDL is dropped once its
/// state is built.
pub fn compose_owned_services_sdl(
    services: Vec<crate::types::ServiceDefinition>,
    internal: Option<&InternalOptions>,
) -> JsResult<CompositionResult> {
    compose_sources(services.into_iter().map(SubgraphSource::from).collect(), internal)
}

/// [`compose_services`] of SDL or parsed subgraphs.
pub(crate) fn compose_sources(
    services: Vec<SubgraphSource<'_>>,
    internal: Option<&InternalOptions>,
) -> JsResult<CompositionResult> {
    // Equal names share one allocation across the subgraphs, the states and the supergraph.
    let _scope = crate::graphql_core::InternScope::enter();
    let ValidatedSupergraph {
        mut state,
        federation_version,
    } = match validate_to_state(services, internal)? {
        Err(errors) => {
            return Ok(CompositionResult::Failure(CompositionFailure { errors }));
        }
        Ok(validated) => validated,
    };
    Ok(CompositionResult::Success(create_supergraph(
        &mut state,
        federation_version,
    )?))
}

/// `createCompositionSuccessReadCacheContainer(createSupergraphDocumentNode(validationResult))`:
/// the composed types and directives of `state`, wrapped with the schema definition and the
/// definitions of the specs (link, join, tag...) the supergraph uses.
/// PERF: the supergraph's definitions are printed as they are built, and each dropped right
/// after, so the supergraph document is never in memory with the state.
pub(crate) fn create_supergraph(
    state: &mut SupergraphStateBuilder,
    federation_version: FederationVersion,
) -> JsResult<CompositionSuccess> {
    state.prepare_build();

    // NOTE(port): the TS looks for definitions named `Query`, `Mutation` and `Subscription`
    // among the supergraph definitions (`def.name.value`; each is a named type or directive
    // definition): those of the state.
    let root_types_query = state.has_definition_named("Query");
    let root_types_mutation = state.has_definition_named("Mutation");
    let root_types_subscription = state.has_definition_named("Subscription");

    let validation_result = ValidationSummary {
        links: state.links(),
        specs: state.get_supergraph_state().specs.clone(),
        federation_version,
    };

    let used_tag_spec = validation_result.specs.tag;
    let used_context_spec = validation_result.specs.context;
    let used_cost_spec = &validation_result.specs.cost;
    let used_inaccessible_spec = validation_result.specs.inaccessible;
    let used_policy_spec = validation_result.specs.policy;
    let used_requires_scopes_spec = validation_result.specs.requires_scopes;
    let used_authenticated_spec = validation_result.specs.authenticated;
    // NOTE(port): not in upstream.
    let used_cache_tag_spec = validation_result.specs.cache_tag;
    let used_cache_control_spec = validation_result.specs.cache_control;

    let mut cost_link_imports = String::new();

    if used_cost_spec.used {
        let mut imports: Vec<String> = Vec::new();
        // `usedCostSpec.names.cost && usedCostSpec.names.cost !== "cost"` (truthy string)
        if let Some(cost_name) = used_cost_spec.names.cost.as_deref() {
            if !cost_name.is_empty() && cost_name != "cost" {
                imports.push(create_link_import_value("@cost", Some(&format!("@{cost_name}"))));
            }
        }

        if let Some(list_size_name) = used_cost_spec.names.list_size.as_deref() {
            if !list_size_name.is_empty() {
                let alias = if list_size_name != "listSize" {
                    Some(format!("@{list_size_name}"))
                } else {
                    None
                };
                imports.push(create_link_import_value("@listSize", alias.as_deref()));
            }
        }

        if !imports.is_empty() {
            cost_link_imports = format!(", import: [{}]", imports.join(", "));
        }
    }

    let federation_version_to_join_version = |version: FederationVersion| -> &'static str {
        match version {
            FederationVersion::V1_0
            | FederationVersion::V2_0
            | FederationVersion::V2_1
            | FederationVersion::V2_2
            | FederationVersion::V2_3
            | FederationVersion::V2_4
            | FederationVersion::V2_5
            | FederationVersion::V2_6 => "v0.3",
            FederationVersion::V2_7 => "v0.4",
            FederationVersion::V2_8
            | FederationVersion::V2_9
            | FederationVersion::V2_10
            | FederationVersion::V2_11
            | FederationVersion::V2_12
            | FederationVersion::V2_13
            | FederationVersion::V2_14 => "v0.5",
        }
    };

    let core_sdl = format!(
        r#"
    schema
    @link(url: "https://specs.apollo.dev/link/v1.0")
    @link(url: "https://specs.apollo.dev/join/{join_version}", for: EXECUTION)
    {connect_link}
    {context_link}
    {tag_link}
    {cost_link}
    {inaccessible_link}
    {policy_link}
    {requires_scopes_link}
    {authenticated_link}
    {cache_tag_link}
    {cache_control_link}
    {links}
  {{
    {query}
    {mutation}
    {subscription}
  }}

  {join_sdl}
  {join_directive_sdl}
  {context_sdl}
  {link_sdl}
  {tag_sdl}
  {cost_sdl}
  {inaccessible_sdl}
  {policy_sdl}
  {requires_scopes_sdl}
  {authenticated_sdl}
  "#,
        join_version = federation_version_to_join_version(validation_result.federation_version),
        connect_link = state
            .connect_version
            .as_ref()
            .map(|(_, version)| format!(r#"@link(url: "https://specs.apollo.dev/connect/{version}", for: EXECUTION)"#))
            .unwrap_or_default(),
        // connectors, @cacheTag and @cacheControl all compose into @join__directive
        join_directive_sdl = if state.connect_version.is_some() || used_cache_tag_spec || used_cache_control_spec {
            join::DIRECTIVE_SDL
        } else {
            ""
        },
        context_link = if used_context_spec {
            r#"@link(url: "https://specs.apollo.dev/context/v0.1", for: SECURITY)"#
        } else {
            ""
        },
        tag_link = if used_tag_spec {
            r#"@link(url: "https://specs.apollo.dev/tag/v0.3")"#
        } else {
            ""
        },
        cost_link = if used_cost_spec.used {
            format!(r#"@link(url: "https://specs.apollo.dev/cost/v0.1"{cost_link_imports})"#)
        } else {
            String::new()
        },
        inaccessible_link = if used_inaccessible_spec {
            r#"@link(url: "https://specs.apollo.dev/inaccessible/v0.2", for: SECURITY)"#
        } else {
            ""
        },
        policy_link = if used_policy_spec {
            r#"@link(url: "https://specs.apollo.dev/policy/v0.1", for: SECURITY)"#
        } else {
            ""
        },
        requires_scopes_link = if used_requires_scopes_spec {
            r#"@link(url: "https://specs.apollo.dev/requiresScopes/v0.1", for: SECURITY)"#
        } else {
            ""
        },
        authenticated_link = if used_authenticated_spec {
            r#"@link(url: "https://specs.apollo.dev/authenticated/v0.1", for: SECURITY)"#
        } else {
            ""
        },
        cache_tag_link = if used_cache_tag_spec {
            format!(r#"@link(url: "{}", for: EXECUTION)"#, crate::cache::CACHE_TAG_LINK)
        } else {
            String::new()
        },
        cache_control_link = if used_cache_control_spec {
            crate::specifications::cache_control::supergraph_link()
        } else {
            String::new()
        },
        links = validation_result
            .links
            .iter()
            .map(print_link)
            .collect::<Vec<_>>()
            .join("\n  "),
        query = if root_types_query { "query: Query" } else { "" },
        mutation = if root_types_mutation { "mutation: Mutation" } else { "" },
        subscription = if root_types_subscription {
            "subscription: Subscription"
        } else {
            ""
        },
        join_sdl = join::sdl(validation_result.federation_version),
        context_sdl = if used_context_spec { context::SDL } else { "" },
        link_sdl = link::SDL,
        tag_sdl = if used_tag_spec { tag::SDL } else { "" },
        cost_sdl = if used_cost_spec.used {
            cost::sdl(&CostNames {
                cost: used_cost_spec.names.cost.clone().unwrap_or_else(|| "cost".to_string()),
                list_size: used_cost_spec
                    .names
                    .list_size
                    .clone()
                    .unwrap_or_else(|| "listSize".to_string()),
            })
        } else {
            String::new()
        },
        inaccessible_sdl = if used_inaccessible_spec { inaccessible::SDL } else { "" },
        policy_sdl = if used_policy_spec { policy::SDL } else { "" },
        requires_scopes_sdl = if used_requires_scopes_spec {
            requires_scopes::SDL
        } else {
            ""
        },
        authenticated_sdl = if used_authenticated_spec {
            authenticated::SDL
        } else {
            ""
        },
    );
    let mut core = parse(&core_sdl)?;
    if let Some(Definition::SchemaDefinition(schema)) = core.definitions.first_mut() {
        schema.directives.extend_from_slice(&state.schema_directives);
    }

    // `print(supergraphDocument)`: the definitions joined with blank lines.
    let mut supergraph_sdl = String::new();
    let mut block_descriptions = BlockDescriptions::default();
    // Not in upstream: the `@tag` names, collected while each definition is at hand; without the
    // tag spec the supergraph has no `@tag`.
    let mut tags = TagNames::default();
    let mut push = |mut definition: Definition| {
        if !supergraph_sdl.is_empty() {
            supergraph_sdl.push_str("\n\n");
        }
        supergraph_sdl.push_str(&print(&definition));
        if used_tag_spec {
            tags.record(&definition);
        }
        block_descriptions.record(&mut definition);
    };
    for definition in core.definitions {
        push(definition);
    }
    state.emit_nodes(&mut |definition| {
        push(definition);
        Ok(())
    })?;
    supergraph_sdl.shrink_to_fit();

    Ok(CompositionSuccess::from_sdl(supergraph_sdl, block_descriptions, tags))
}

/// The distinct `name`s of the `@tag(name:)` directives of a supergraph, as a set kept while the
/// definitions are printed: the only memory it takes is one string per distinct tag.
///
/// The supergraph's tag directive is always `@tag` (`create_supergraph` links the tag spec
/// without an import), whatever the subgraphs name theirs.
#[derive(Debug, Default)]
struct TagNames(BTreeSet<String>);

impl TagNames {
    /// Adds the tags of `definition`: on the definition itself and on its fields, arguments,
    /// enum values and input fields.
    fn record(&mut self, definition: &Definition) {
        let mut directives = |directives: &[ConstDirective]| {
            for directive in directives {
                if directive.name.value != "tag" {
                    continue;
                }
                let name = directive.arguments.iter().find(|a| a.name.value == "name");
                if let Some(Value::String(name)) = name.map(|a| &a.value) {
                    if !self.0.contains(name.value.as_str()) {
                        self.0.insert(name.value.clone());
                    }
                }
            }
        };
        let arguments = |arguments: &[InputValueDefinition], directives: &mut dyn FnMut(&[ConstDirective])| {
            for argument in arguments {
                directives(&argument.directives);
            }
        };
        match definition {
            Definition::SchemaDefinition(d) => directives(&d.directives),
            Definition::ScalarTypeDefinition(d) => directives(&d.directives),
            Definition::ObjectTypeDefinition(d) => {
                directives(&d.directives);
                for field in &d.fields {
                    directives(&field.directives);
                    arguments(&field.arguments, &mut directives);
                }
            }
            Definition::InterfaceTypeDefinition(d) => {
                directives(&d.directives);
                for field in &d.fields {
                    directives(&field.directives);
                    arguments(&field.arguments, &mut directives);
                }
            }
            Definition::UnionTypeDefinition(d) => directives(&d.directives),
            Definition::EnumTypeDefinition(d) => {
                directives(&d.directives);
                for value in &d.values {
                    directives(&value.directives);
                }
            }
            Definition::InputObjectTypeDefinition(d) => {
                directives(&d.directives);
                arguments(&d.fields, &mut directives);
            }
            Definition::DirectiveDefinition(d) => arguments(&d.arguments, &mut directives),
            _ => {}
        }
    }

    fn into_vec(self) -> Vec<String> {
        self.0.into_iter().collect()
    }
}

/// The block-string descriptions of a printed supergraph, with their position among the
/// description slots of its definitions ([`for_each_description`]). Parsing a block string
/// dedents it, so a value with leading indentation does not survive printing and parsing; the
/// document parsed from the SDL gets these values back.
#[derive(Debug, Default)]
struct BlockDescriptions {
    /// The description slots seen so far.
    slots: u32,
    values: Vec<(u32, StringValue)>,
}

impl BlockDescriptions {
    fn record(&mut self, definition: &mut Definition) {
        for_each_description(definition, &mut |description| {
            if let Some(description) = description.take().filter(|d| d.block) {
                self.values.push((self.slots, description));
            }
            self.slots += 1;
        });
    }

    /// Puts the recorded values back into `document`, parsed from the SDL.
    fn restore(&self, document: &mut Document) {
        let mut restore = self.restorer();
        for definition in &mut document.definitions {
            restore(definition);
        }
    }

    /// [`Self::restore`] one definition at a time, given in document order.
    fn restorer(&self) -> impl FnMut(&mut Definition) + '_ {
        let mut slot = 0;
        let mut values = self.values.iter().peekable();
        move |definition| {
            for_each_description(definition, &mut |description| {
                if let Some((_, value)) = values.next_if(|(at, _)| *at == slot) {
                    *description = Some(value.clone());
                }
                slot += 1;
            });
        }
    }
}

/// Calls `f` with each description of `definition`, in document order.
fn for_each_description(definition: &mut Definition, f: &mut dyn FnMut(&mut Option<StringValue>)) {
    let fields = |fields: &mut [FieldDefinition], f: &mut dyn FnMut(&mut Option<StringValue>)| {
        for field in fields {
            f(&mut field.description);
            for argument in &mut field.arguments {
                f(&mut argument.description);
            }
        }
    };
    match definition {
        Definition::SchemaDefinition(d) => f(&mut d.description),
        Definition::ScalarTypeDefinition(d) => f(&mut d.description),
        Definition::ObjectTypeDefinition(d) => {
            f(&mut d.description);
            fields(&mut d.fields, f);
        }
        Definition::InterfaceTypeDefinition(d) => {
            f(&mut d.description);
            fields(&mut d.fields, f);
        }
        Definition::UnionTypeDefinition(d) => f(&mut d.description),
        Definition::EnumTypeDefinition(d) => {
            f(&mut d.description);
            for value in &mut d.values {
                f(&mut value.description);
            }
        }
        Definition::InputObjectTypeDefinition(d) => {
            f(&mut d.description);
            for field in &mut d.fields {
                f(&mut field.description);
            }
        }
        Definition::DirectiveDefinition(d) => {
            f(&mut d.description);
            for argument in &mut d.arguments {
                f(&mut argument.description);
            }
        }
        _ => {}
    }
}

/// What the composition reads of a successful `validate`.
struct ValidationSummary {
    links: Vec<crate::specifications::link::Link>,
    specs: crate::supergraph::state::SupergraphSpecs,
    federation_version: FederationVersion,
}

/// `createLinkImportValue(name, alias)`.
fn create_link_import_value(name: &str, alias: Option<&str>) -> String {
    match alias {
        Some(alias) if !alias.is_empty() => format!("{{ name: \"{name}\", as: \"{alias}\" }}"),
        _ => format!("\"{name}\""),
    }
}

/// The result of [`compose_services`](crate::compose_services) and
/// [`compose_schema_contract`](crate::compose_schema_contract): upstream's
/// `CompositionResult = CompositionFailure | CompositionSuccess`.
#[derive(Debug)]
pub enum CompositionResult {
    /// The subgraphs do not compose; the errors say why.
    Failure(CompositionFailure),
    /// The supergraph.
    Success(CompositionSuccess),
}

impl CompositionResult {
    /// `true` for [`CompositionResult::Success`].
    pub fn is_success(&self) -> bool {
        matches!(self, CompositionResult::Success(_))
    }

    /// The composition errors (upstream's `result.errors`), `None` on success.
    pub fn errors(&self) -> Option<&[GraphQLError]> {
        match self {
            CompositionResult::Failure(failure) => Some(failure.errors()),
            CompositionResult::Success(_) => None,
        }
    }

    /// The supergraph SDL (upstream's `result.supergraphSdl`), `None` on failure.
    pub fn supergraph_sdl(&self) -> Option<&str> {
        self.as_success().map(CompositionSuccess::supergraph_sdl)
    }

    /// The success, `None` on failure.
    pub fn as_success(&self) -> Option<&CompositionSuccess> {
        match self {
            CompositionResult::Success(success) => Some(success),
            CompositionResult::Failure(_) => None,
        }
    }

    /// The result as a `Result`, for `?` and the combinators of `Result`.
    pub fn into_result(self) -> Result<CompositionSuccess, CompositionFailure> {
        match self {
            CompositionResult::Success(success) => Ok(success),
            CompositionResult::Failure(failure) => Err(failure),
        }
    }
}

impl From<CompositionResult> for Result<CompositionSuccess, CompositionFailure> {
    fn from(result: CompositionResult) -> Self {
        result.into_result()
    }
}

/// A composition that failed: upstream's `CompositionFailure`.
///
/// Each error is a [`GraphQLError`] with upstream's message and an `extensions.code` such as
/// `FIELD_TYPE_MISMATCH` ([`GraphQLError::code`]), in upstream's order.
#[derive(Clone, Debug, PartialEq)]
pub struct CompositionFailure {
    pub(crate) errors: Vec<GraphQLError>,
}

impl CompositionFailure {
    /// The composition errors (`errors`).
    pub fn errors(&self) -> &[GraphQLError] {
        &self.errors
    }

    /// The composition errors, owned.
    pub fn into_errors(self) -> Vec<GraphQLError> {
        self.errors
    }
}

impl fmt::Display for CompositionFailure {
    /// The error messages, one per line.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, error) in self.errors.iter().enumerate() {
            if i > 0 {
                f.write_str("\n")?;
            }
            f.write_str(&error.message)?;
        }
        Ok(())
    }
}

impl std::error::Error for CompositionFailure {}

/// A composed supergraph: upstream's `CompositionSuccess`, as built by
/// `createCompositionSuccessReadCacheContainer`. The SDL and the public schema are computed on
/// first access and cached.
///
/// PERF: a composition gives the SDL, and the document is parsed from it when first read (the
/// document of a large supergraph is several times its SDL); one made from a document prints
/// the SDL when first read. At least one of the two is always set.
#[derive(Debug)]
pub struct CompositionSuccess {
    supergraph_document_node: OnceCell<Document>,
    supergraph_sdl: OnceCell<String>,
    /// What parsing the SDL loses, for a success made from the SDL.
    block_descriptions: BlockDescriptions,
    public_document_node: OnceCell<Document>,
    public_sdl: OnceCell<String>,
    /// The `@tag` names, see [`Self::tags`]. Set by a composition, which collects them as it
    /// prints the supergraph.
    tags: OnceCell<Vec<String>>,
}

impl CompositionSuccess {
    /// The supergraph document (`supergraphDocumentNode`).
    pub fn supergraph_document_node(&self) -> &Document {
        self.supergraph_document_node.get_or_init(|| self.parse_sdl())
    }

    /// The supergraph document, owned.
    pub fn into_supergraph_document_node(self) -> Document {
        match self.supergraph_document_node.get() {
            Some(_) => self.supergraph_document_node.into_inner().expect("set"),
            None => self.parse_sdl(),
        }
    }

    /// The document of the SDL a composition printed (which parses within the parser's
    /// limits), with the descriptions parsing changes put back.
    fn parse_sdl(&self) -> Document {
        let sdl = self.supergraph_sdl.get().expect("the SDL or the document is set");
        let mut document = parse(sdl).expect("a printed supergraph parses");
        self.block_descriptions.restore(&mut document);
        document
    }

    /// A success for the supergraph SDL a composition printed.
    fn from_sdl(supergraph_sdl: String, block_descriptions: BlockDescriptions, tags: TagNames) -> Self {
        CompositionSuccess {
            supergraph_document_node: OnceCell::new(),
            supergraph_sdl: OnceCell::from(supergraph_sdl),
            block_descriptions,
            public_document_node: OnceCell::new(),
            public_sdl: OnceCell::new(),
            tags: OnceCell::from(tags.into_vec()),
        }
    }

    /// Not in upstream: the distinct names of the supergraph's `@tag(name:)` directives, sorted
    /// (by code point). These are the tags a [`SchemaContractFilter`](crate::SchemaContractFilter)
    /// can include or exclude, and what the supergraph SDL would otherwise have to be parsed for.
    ///
    /// A composition collects them while it prints the supergraph, so this neither parses nor
    /// walks the supergraph. For a success made from a document
    /// ([`create_composition_success_read_cache_container`]) they are collected from the document
    /// on first access; `@tag` is the only name looked for there.
    ///
    /// A contract's supergraph has none: its tag filter replaces the `@tag`s.
    pub fn tags(&self) -> &[String] {
        self.tags.get_or_init(|| {
            let mut tags = TagNames::default();
            match self.supergraph_document_node.get() {
                Some(document) => document.definitions.iter().for_each(|d| tags.record(d)),
                None => {
                    let sdl = self.supergraph_sdl.get().expect("the SDL or the document is set");
                    parse_each_definition(sdl, |definition| {
                        tags.record(&definition);
                        ControlFlow::Continue(())
                    })
                    .expect("a printed supergraph parses");
                }
            }
            tags.into_vec()
        })
    }

    /// The supergraph SDL (the `supergraphSdl` getter): the supergraph document printed with
    /// the library's printer.
    ///
    /// Printing recurses once per nesting level: a supergraph from a composition is within the
    /// parser's limit, but one given to [`create_composition_success_read_cache_container`]
    /// should be checked with [`crate::graphql_core::check_nesting_depth`] first.
    pub fn supergraph_sdl(&self) -> &str {
        self.supergraph_sdl
            .get_or_init(|| print(self.supergraph_document_node()))
    }

    /// The public schema (the `publicDocumentNode` getter): the supergraph without the
    /// federation machinery and the `@inaccessible` elements.
    ///
    /// `Err` where upstream's `transformSupergraphToPublicSchema` throws. An error leaves the
    /// cache empty, so the next call tries again, as in upstream.
    pub fn public_document_node(&self) -> Result<&Document, Error> {
        if let Some(public_document_node) = self.public_document_node.get() {
            return Ok(public_document_node);
        }
        let public_document_node = self.build_public_document_node()?;
        Ok(self.public_document_node.get_or_init(|| public_document_node))
    }

    /// The public schema. Made from the SDL one definition at a time when the supergraph
    /// document was never asked for (see [`transform_supergraph_definitions_to_public_schema`]),
    /// otherwise from a copy of the document, edited in place.
    fn build_public_document_node(&self) -> Result<Document, Error> {
        if let Some(document) = self.supergraph_document_node.get() {
            // Not in upstream: a supergraph built in code may nest too deeply (see SECURITY.md).
            crate::check_nesting_depth(document)?;
            return Ok(transform_supergraph_to_public_schema_in_place(document.clone())?);
        }
        // A printed supergraph, which parses within the parser's limits (the nesting limit
        // included), as in `parse_sdl`.
        let sdl = self.supergraph_sdl.get().expect("the SDL or the document is set");
        Ok(transform_supergraph_definitions_to_public_schema(|f| {
            let mut restore = self.block_descriptions.restorer();
            parse_each_definition(sdl, |mut definition| {
                restore(&mut definition);
                f(definition);
                ControlFlow::Continue(())
            })
            .expect("a printed supergraph parses");
        })?)
    }

    /// A success for this supergraph with `edit` applied to each definition: the SDL is parsed,
    /// edited and printed one definition at a time, so no document of the supergraph is made. A
    /// success made from a document is edited as a copy of it.
    pub(crate) fn with_edited_definitions(&self, mut edit: impl FnMut(&mut Definition)) -> CompositionSuccess {
        if let Some(document) = self.supergraph_document_node.get() {
            let mut document = document.clone();
            document.definitions.iter_mut().for_each(edit);
            return create_composition_success_read_cache_container(document);
        }
        let sdl = self.supergraph_sdl.get().expect("the SDL or the document is set");
        // `print(document)`: the definitions joined with blank lines, as in `create_supergraph`.
        let mut edited = String::with_capacity(sdl.len());
        let mut block_descriptions = BlockDescriptions::default();
        let mut tags = TagNames::default();
        let mut restore = self.block_descriptions.restorer();
        parse_each_definition(sdl, |mut definition| {
            restore(&mut definition);
            edit(&mut definition);
            if !edited.is_empty() {
                edited.push_str("\n\n");
            }
            edited.push_str(&print(&definition));
            tags.record(&definition);
            block_descriptions.record(&mut definition);
            ControlFlow::Continue(())
        })
        .expect("a printed supergraph parses");
        edited.shrink_to_fit();
        CompositionSuccess::from_sdl(edited, block_descriptions, tags)
    }

    /// The schema definitions and extensions of the supergraph, where its `@link`s are, without
    /// parsing the rest of the SDL: a printed supergraph has one, its first definition (the core
    /// SDL of `create_supergraph`).
    pub(crate) fn schema_definitions(&self) -> Document {
        let is_schema = |d: &Definition| matches!(d, Definition::SchemaDefinition(_) | Definition::SchemaExtension(_));
        let mut definitions = Vec::new();
        match self.supergraph_document_node.get() {
            Some(document) => definitions.extend(document.definitions.iter().filter(|d| is_schema(d)).cloned()),
            None => {
                let sdl = self.supergraph_sdl.get().expect("the SDL or the document is set");
                parse_each_definition(sdl, |definition| {
                    definitions.extend(Some(definition).filter(is_schema));
                    ControlFlow::Break(())
                })
                .expect("a printed supergraph parses");
            }
        }
        Document { definitions }
    }

    /// This success with its public SDL already known, so reading it does not build the public
    /// schema. Debug builds check it against the one built.
    pub(crate) fn with_public_sdl(self, public_sdl: String) -> Self {
        #[cfg(debug_assertions)]
        assert_eq!(
            self.public_sdl().ok(),
            Some(public_sdl.as_str()),
            "the public SDL given is the one built"
        );
        let _ = self.public_sdl.set(public_sdl);
        self
    }

    /// The public schema's SDL (the `publicSdl` getter).
    pub fn public_sdl(&self) -> Result<&str, Error> {
        if let Some(public_sdl) = self.public_sdl.get() {
            return Ok(public_sdl);
        }
        // PERF: the public document is printed and dropped, unless it was asked for already;
        // keeping it (and the supergraph document it was made from) held 200 MB on a
        // 745-subgraph supergraph until the result was dropped.
        let public_sdl = match self.public_document_node.get() {
            Some(document) => print(document),
            None => print(&self.build_public_document_node()?),
        };
        Ok(self.public_sdl.get_or_init(|| public_sdl))
    }
}

/// `message || "Unexpected test failure"`.
fn unexpected_test_failure(message: Option<&str>) -> JsError {
    match message {
        Some(message) if !message.is_empty() => JsError::error(message),
        _ => JsError::error("Unexpected test failure"),
    }
}

/// `assertCompositionSuccess(compositionResult, message?)`: throws
/// `message || "Unexpected test failure"` on failure.
pub fn assert_composition_success(composition_result: &CompositionResult, message: Option<&str>) -> JsResult<()> {
    if composition_has_errors(composition_result) {
        return Err(unexpected_test_failure(message));
    }
    Ok(())
}

/// `assertCompositionFailure(compositionResult, message?)`.
pub fn assert_composition_failure(composition_result: &CompositionResult, message: Option<&str>) -> JsResult<()> {
    if !composition_has_errors(composition_result) {
        return Err(unexpected_test_failure(message));
    }
    Ok(())
}

/// Upstream's `compositionHasErrors(compositionResult)`: `true` for a failure.
pub fn composition_has_errors(composition_result: &CompositionResult) -> bool {
    matches!(composition_result, CompositionResult::Failure(_))
}

/// `createCompositionSuccessReadCacheContainer(supergraphDocumentNode)`: a
/// [`CompositionSuccess`] for a supergraph document. It prints the SDL and builds the public
/// schema only when they are requested.
pub fn create_composition_success_read_cache_container(supergraph_document_node: Document) -> CompositionSuccess {
    CompositionSuccess {
        supergraph_document_node: OnceCell::from(supergraph_document_node),
        supergraph_sdl: OnceCell::new(),
        block_descriptions: BlockDescriptions::default(),
        public_document_node: OnceCell::new(),
        public_sdl: OnceCell::new(),
        tags: OnceCell::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_import_value() {
        assert_eq!(create_link_import_value("@listSize", None), "\"@listSize\"");
        assert_eq!(create_link_import_value("@listSize", Some("")), "\"@listSize\"");
        assert_eq!(
            create_link_import_value("@cost", Some("@myCost")),
            "{ name: \"@cost\", as: \"@myCost\" }"
        );
    }

    #[test]
    fn assertions() {
        let failure = CompositionResult::Failure(CompositionFailure { errors: vec![] });
        assert!(composition_has_errors(&failure));
        assert_eq!(
            assert_composition_success(&failure, None).unwrap_err().to_js_string(),
            "Error: Unexpected test failure"
        );
        assert_eq!(
            assert_composition_success(&failure, Some(""))
                .unwrap_err()
                .to_js_string(),
            "Error: Unexpected test failure"
        );
        assert_eq!(
            assert_composition_success(&failure, Some("boom"))
                .unwrap_err()
                .to_js_string(),
            "Error: boom"
        );
        assert!(assert_composition_failure(&failure, None).is_ok());

        let success = CompositionResult::Success(create_composition_success_read_cache_container(Document {
            definitions: vec![],
        }));
        assert!(!composition_has_errors(&success));
        assert!(assert_composition_success(&success, None).is_ok());
        assert_eq!(
            assert_composition_failure(&success, Some("x"))
                .unwrap_err()
                .to_js_string(),
            "Error: x"
        );
    }

    /// The tags of `success`, checked against those collected from its parsed SDL.
    fn tags_checked(success: &CompositionSuccess) -> Vec<&str> {
        let reparsed = create_composition_success_read_cache_container(parse(success.supergraph_sdl()).unwrap());
        assert_eq!(success.tags(), reparsed.tags());
        success.tags().iter().map(String::as_str).collect()
    }

    #[test]
    fn tags() {
        use crate::{compose_services_with_contracts, SchemaContract, SchemaContractFilter, ServiceDefinition};

        let products = ServiceDefinition::new(
            "products",
            r#"
            extend schema
              @link(url: "https://specs.apollo.dev/federation/v2.3", import: ["@key", "@tag"])
            type Query { products(first: Int @tag(name: "arg")): [Product] @tag(name: "public") }
            type Product @key(fields: "id") @tag(name: "public") {
              id: ID!
              kind: Kind @tag(name: "internal")
            }
            enum Kind { A @tag(name: "enum-value") B }
            input Filter @tag(name: "zeta") { name: String @tag(name: "input-field") }
            interface Node @tag(name: "iface") { id: ID! }
            union Thing @tag(name: "union") = Product
            scalar Date @tag(name: "scalar")
            "#,
        );
        // A subgraph's own name for `@tag` is `@tag` in the supergraph.
        let reviews = ServiceDefinition::new(
            "reviews",
            r#"
            extend schema
              @link(url: "https://specs.apollo.dev/federation/v2.3", import: ["@key", { name: "@tag", as: "@label" }])
            type Product @key(fields: "id") @label(name: "Reviews") { id: ID! rating: Int @label(name: "public") }
            "#,
        );
        let expected = [
            "Reviews",
            "arg",
            "enum-value",
            "iface",
            "input-field",
            "internal",
            "public",
            "scalar",
            "union",
            "zeta",
        ];

        let services = [products.clone(), reviews];
        let composed = crate::compose_services(&services).unwrap();
        assert_eq!(composed.errors(), None);
        assert_eq!(tags_checked(composed.as_success().unwrap()), expected);

        // A contract's supergraph has no `@tag`: the tag filter replaces them with `@inaccessible`.
        let contract = SchemaContract {
            filter: SchemaContractFilter::new(Vec::<String>::new(), ["internal"]),
            remove_unreachable_types: Some(true),
        };
        let with_contracts = compose_services_with_contracts(&services, &[contract]).unwrap();
        assert_eq!(tags_checked(with_contracts.supergraph.as_success().unwrap()), expected);
        assert_eq!(with_contracts.contracts[0].errors(), None);
        assert!(tags_checked(with_contracts.contracts[0].as_success().unwrap()).is_empty());

        let untagged = ServiceDefinition::new("a", "type Query { a: Int }");
        let composed = crate::compose_services(&[untagged]).unwrap();
        assert!(tags_checked(composed.as_success().unwrap()).is_empty());
    }

    #[test]
    fn result_accessors() {
        let errors = vec![
            GraphQLError::with_code("first", "A"),
            GraphQLError::with_code("second", "B"),
        ];
        let failure = CompositionResult::Failure(CompositionFailure { errors: errors.clone() });
        assert!(!failure.is_success());
        assert_eq!(failure.errors(), Some(errors.as_slice()));
        assert_eq!(failure.supergraph_sdl(), None);
        assert!(failure.as_success().is_none());
        let failure = failure.into_result().unwrap_err();
        assert_eq!(failure.to_string(), "first\nsecond");
        assert_eq!(failure.into_errors(), errors);

        let document = parse("type Query { a: Int }").unwrap();
        let success = CompositionResult::Success(create_composition_success_read_cache_container(document.clone()));
        assert!(success.is_success());
        assert_eq!(success.errors(), None);
        assert_eq!(success.supergraph_sdl(), Some(print(&document).as_str()));
        let success = Result::<CompositionSuccess, CompositionFailure>::from(success).unwrap();
        assert_eq!(success.supergraph_document_node(), &document);
        assert_eq!(success.into_supergraph_document_node(), document);
    }
}
