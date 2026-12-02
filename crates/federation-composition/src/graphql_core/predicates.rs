//! Port of graphql-js `language/predicates`.

use crate::graphql_core::ast::{Kind, NodeRef};

/// graphql-js `isTypeSystemDefinitionNode`.
pub fn is_type_system_definition_node<'a>(node: impl Into<NodeRef<'a>>) -> bool {
    let node = node.into();
    node.kind() == Kind::SchemaDefinition || is_type_definition_node(node) || node.kind() == Kind::DirectiveDefinition
}

/// graphql-js `isTypeDefinitionNode`.
pub fn is_type_definition_node<'a>(node: impl Into<NodeRef<'a>>) -> bool {
    matches!(
        node.into().kind(),
        Kind::ScalarTypeDefinition
            | Kind::ObjectTypeDefinition
            | Kind::InterfaceTypeDefinition
            | Kind::UnionTypeDefinition
            | Kind::EnumTypeDefinition
            | Kind::InputObjectTypeDefinition
    )
}

/// graphql-js `isTypeSystemExtensionNode`.
pub fn is_type_system_extension_node<'a>(node: impl Into<NodeRef<'a>>) -> bool {
    let node = node.into();
    node.kind() == Kind::SchemaExtension || node.kind() == Kind::DirectiveExtension || is_type_extension_node(node)
}

/// graphql-js `isTypeExtensionNode`.
pub fn is_type_extension_node<'a>(node: impl Into<NodeRef<'a>>) -> bool {
    matches!(
        node.into().kind(),
        Kind::ScalarTypeExtension
            | Kind::ObjectTypeExtension
            | Kind::InterfaceTypeExtension
            | Kind::UnionTypeExtension
            | Kind::EnumTypeExtension
            | Kind::InputObjectTypeExtension
    )
}
