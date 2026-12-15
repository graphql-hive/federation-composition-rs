//! Projects connector subgraphs into the ordinary satisfiability graph builder.

use std::rc::Rc;

use hive_connectors::schema::{Argument, Field, Key, TypeDefinition, TypeKind};
use hive_connectors::{Connector, ConnectorPosition, Diagnostic, Expansion, Source, SubgraphSchema};
use serde_json::Value as Json;

use crate::graphql_core::{Directive, GraphQLError, Selection, Value};
use crate::specifications::connect::Connect;
use crate::subgraph::helpers::parse_fields;
use crate::subgraph::state::{self, GraphIndex, SubgraphState, SubgraphType};
use crate::subgraph::validation::validate_subgraph::enrich_error_with_subgraph_name;
use crate::supergraph::state::{create_supergraph_state_builder, SupergraphState, SupergraphStateBuilder};
use crate::utils::js::JsResult;

pub fn expand_subgraphs(
    original: &SupergraphState,
    inputs: Vec<Rc<SubgraphState>>,
) -> JsResult<SupergraphStateBuilder> {
    let mut expansion = Expansion::new(
        original.subgraphs.keys().map(ToString::to_string).collect(),
        original.subgraphs.values().map(|s| s.graph.name.to_string()).collect(),
    );
    let mut expanded = create_supergraph_state_builder();
    let mut next_index = inputs.iter().map(|s| s.graph.index.0).max().unwrap_or_default();
    for input in inputs {
        let Some(connect) = input.connect.as_ref().filter(|c| !c.applications.is_empty()) else {
            expanded.merge_subgraph(input)?;
            continue;
        };
        let schema = connector_schema(&input, connect)?;
        let mut graphs = expansion.expand(&schema).map_err(|error| {
            let reason = if error.reason.starts_with("synthetic subgraph name ") {
                "connector subgraph name collision"
            } else {
                &error.reason
            };
            GraphQLError::with_code(format!("[{}] {reason}", schema.name), "SATISFIABILITY_ERROR")
        })?;
        // rover merges synthetic graphs by service name, after assigning occurrence indices
        graphs.sort_by(|(_, a), (_, b)| a.name.cmp(&b.name));
        for (origin, graph) in graphs {
            next_index += 1;
            let position = &schema.connectors[origin.connector_index].position;
            let synthetic = synthetic_subgraph(&input, graph, GraphIndex(next_index), position)?;
            expanded
                .get_supergraph_state_mut()
                .connector_origins
                .insert(synthetic.graph.id.clone(), origin.origin_name.into());
            expanded.merge_subgraph(Rc::new(synthetic))?;
        }
    }
    expanded.compose_supergraph_state()?;
    Ok(expanded)
}

fn arguments(directive: &Directive) -> Result<Json, GraphQLError> {
    fn json(value: &Value) -> Result<Json, GraphQLError> {
        let invalid = || GraphQLError::with_code("Invalid connector argument.", "GRAPHQL_ERROR");
        Ok(match value {
            Value::String(s) => s.value.clone().into(),
            Value::Enum(e) => e.value.to_string().into(),
            Value::Boolean(b) => b.value.into(),
            Value::Int(i) => Json::Number(i.value.parse().map_err(|_| invalid())?),
            Value::Float(f) => Json::Number(f.value.parse().map_err(|_| invalid())?),
            Value::List(list) => Json::Array(list.values.iter().map(json).collect::<Result<_, _>>()?),
            Value::Object(obj) => Json::Object(
                obj.fields
                    .iter()
                    .map(|f| Ok((f.name.value.to_string(), json(&f.value)?)))
                    .collect::<Result<_, GraphQLError>>()?,
            ),
            Value::Null(_) => Json::Null,
            Value::Variable(_) => return Err(invalid()),
        })
    }
    directive
        .arguments
        .iter()
        .map(|a| Ok((a.name.value.to_string(), json(&a.value)?)))
        .collect::<Result<_, _>>()
        .map(Json::Object)
}

fn connector_schema(input: &SubgraphState, connect: &Connect) -> Result<SubgraphSchema, GraphQLError> {
    let version = connect.version;
    let mut schema = SubgraphSchema::new(input.graph.id.to_string(), input.graph.name.to_string(), version);
    schema.query = input.schema.query_type().map(str::to_owned);
    schema.mutation = input.schema.mutation_type().map(str::to_owned);
    schema.subscription = input.schema.subscription_type().map(str::to_owned);
    let diagnostic =
        |e: Diagnostic| enrich_error_with_subgraph_name(GraphQLError::with_code(e.message, e.code), &input.graph.name);
    for directive in connect.schema.iter().skip(1) {
        let source = Source::compile(version, arguments(directive)?).map_err(diagnostic)?;
        schema.sources.insert(source.name.clone(), source.into());
    }
    for (ty, field, directive) in &connect.applications {
        let position = ConnectorPosition {
            type_name: ty.to_string(),
            field_name: field.as_ref().map(ToString::to_string),
        };
        let connector = Connector::compile(version, position, arguments(directive)?).map_err(diagnostic)?;
        schema.connectors.push(connector.into());
    }
    for (name, ty) in &input.types {
        let (mut def, output) = match ty {
            SubgraphType::Object(t) => {
                let mut def = TypeDefinition::new(TypeKind::Object);
                def.shareable = t.shareable;
                def.extension = t.extension;
                (def, Some((&t.fields, &t.keys, &t.interfaces, t.external)))
            }
            SubgraphType::Interface(t) => {
                let mut def = TypeDefinition::new(if t.is_interface_object {
                    TypeKind::Object
                } else {
                    TypeKind::Interface
                });
                def.interface_object = t.is_interface_object;
                def.extension = t.extension;
                (def, Some((&t.fields, &t.keys, &t.interfaces, false)))
            }
            SubgraphType::Union(t) => {
                let mut def = TypeDefinition::new(TypeKind::Union);
                def.members = t.members.iter().map(ToString::to_string).collect();
                (def, None)
            }
            SubgraphType::Enum(t) => {
                let mut def = TypeDefinition::new(TypeKind::Enum);
                def.enum_values = t.values.keys().map(ToString::to_string).collect();
                (def, None)
            }
            SubgraphType::InputObject(t) => {
                let mut def = TypeDefinition::new(TypeKind::InputObject);
                def.extension = t.extension;
                for (name, field) in &t.fields {
                    def.fields.insert(
                        name.to_string(),
                        Field {
                            ty: field.r#type.to_string(),
                            default_value: field.default_value.clone(),
                            ..Field::default()
                        },
                    );
                }
                (def, None)
            }
            SubgraphType::Scalar(_) => (TypeDefinition::new(TypeKind::Scalar), None),
        };
        if let Some((fields, keys, interfaces, external)) = output {
            def.keys = keys
                .iter()
                .map(|k| Key {
                    fields: k.fields.clone(),
                    resolvable: k.resolvable,
                })
                .collect();
            def.implements = interfaces.iter().map(ToString::to_string).collect();
            for (name, field) in fields {
                let details = field.details();
                let arguments = field
                    .args
                    .iter()
                    .map(|(name, a)| {
                        (
                            name.to_string(),
                            Argument {
                                ty: a.r#type.to_string(),
                                default_value: a.default_value.clone(),
                            },
                        )
                    })
                    .collect();
                def.fields.insert(
                    name.to_string(),
                    Field {
                        ty: field.r#type.to_string(),
                        arguments,
                        external: external || field.external,
                        shareable: field.shareable,
                        requires: details.requires.clone(),
                        provides: details.provides.clone(),
                        override_from: details.r#override.clone(),
                        override_label: details.override_label.clone(),
                        // override_on_connector rejects overrides of this subgraph before expansion
                        overridden: false,
                        default_value: None,
                    },
                );
            }
        }
        schema.types.insert(name.to_string(), def);
    }
    Ok(schema)
}

fn synthetic_subgraph(
    input: &SubgraphState,
    graph: SubgraphSchema,
    index: GraphIndex,
    position: &ConnectorPosition,
) -> JsResult<SubgraphState> {
    let mut state = SubgraphState {
        graph: state::SubgraphGraph {
            id: graph.graph.into(),
            name: graph.name.into(),
            index,
            version: input.graph.version,
            url: None,
        },
        types: Default::default(),
        directives: Default::default(),
        schema: Default::default(),
        links: vec![],
        connect: None,
        specs: input.specs.clone(),
        federation: input.federation.clone(),
        type_kinds: vec![],
        field_tags: Default::default(),
    };
    for (kind, root) in input.schema.iter() {
        if graph.types.contains_key(root) {
            state.schema.set(kind, root.to_owned());
        }
    }
    // keep the local field types, arguments and declaration order, but only the coverage of this connector
    for (name, def) in &graph.types {
        let Some((name, ty)) = input.types.get_key_value(name.as_str()) else {
            continue;
        };
        let mut ty = ty.clone();
        let (fields, keys, key_fields, interfaces) = match &mut ty {
            SubgraphType::Object(t) => {
                t.external = false;
                (
                    &mut t.fields,
                    &mut t.keys,
                    &mut t.fields_used_as_keys,
                    &mut t.interfaces,
                )
            }
            SubgraphType::Interface(t) => {
                t.implemented_by
                    .retain(|member| graph.types.contains_key(member.as_str()));
                (
                    &mut t.fields,
                    &mut t.keys,
                    &mut t.fields_used_as_keys,
                    &mut t.interfaces,
                )
            }
            _ => {
                if let SubgraphType::Union(t) = &mut ty {
                    t.members.retain(|member| def.members.contains(member.as_str()));
                }
                state.types.insert(name.clone(), ty);
                continue;
            }
        };
        interfaces.retain(|i| graph.types.contains_key(i.as_str()));
        keys.clear();
        key_fields.clear();
        for key in &def.keys {
            keys.push(state::Key {
                fields: key.fields.clone(),
                resolvable: key.resolvable,
            });
            if let Some(selection) = parse_fields(&key.fields)? {
                for item in selection.selections {
                    if let Selection::Field(f) = item {
                        key_fields.insert(f.name.value);
                    }
                }
            }
        }
        fields.retain(|name, field| {
            let Some(output) = def.fields.get(name.as_str()) else {
                return false;
            };
            field.external = output.external;
            if field.details.is_some() || output.provides.is_some() {
                let details = field.details_mut();
                details.provides.clone_from(&output.provides);
                details.requires.clone_from(&output.requires);
                details.r#override.clone_from(&output.override_from);
                details.override_label.clone_from(&output.override_label);
            }
            true
        });
        // a field connector declares its field before the fields of its derived key
        if position.type_name == name.as_str() {
            if let Some(i) = position.field_name.as_deref().and_then(|f| fields.get_index_of(f)) {
                fields.move_index(i, 0);
            }
        }
        state.types.insert(name.clone(), ty);
    }
    Ok(state)
}
