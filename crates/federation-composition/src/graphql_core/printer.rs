//! Port of graphql-js 17.0.2 `language/printer` (`print`) and
//! `language/printString`.
//!
//! PERF: graphql-js builds a string per node and copies it into its parent's; this port appends
//! to one buffer (see [`super::print_buffer`]), with the same output.

use crate::graphql_core::ast::*;
use crate::graphql_core::block_string::write_block_string;
use crate::graphql_core::print_buffer::{Print, PrintBuffer};

const MAX_LINE_LENGTH: usize = 80;

/// graphql-js `print`: converts an AST into a string.
///
/// Recurses once per nesting level of the AST. A document the parser produced is within
/// [`MAX_NESTING_DEPTH`](crate::graphql_core::MAX_NESTING_DEPTH) levels, which fits any thread's stack; check
/// one built in code or deserialized with [`check_nesting_depth`](crate::graphql_core::check_nesting_depth)
/// first.
pub fn print<'a>(node: impl Into<NodeRef<'a>>) -> String {
    let mut out = String::new();
    print_to(node, &mut out);
    out
}

/// [`print()`], appending to `out`: printing many nodes into one buffer reuses its allocation.
pub fn print_to<'a>(node: impl Into<NodeRef<'a>>, out: &mut String) {
    let mut printer = Printer(PrintBuffer::new(std::mem::take(out)));
    printer.print(node.into());
    *out = printer.0.out;
}

/// [`print()`] of a document, written to `writer` one definition at a time: only the largest
/// definition's text is held in memory, not the document's.
pub fn print_to_writer(document: &Document, mut writer: impl std::io::Write) -> std::io::Result<()> {
    let mut printer = Printer(PrintBuffer::default());
    let mut any = false;
    for index in 0..document.definitions.len() {
        printer.0.out.clear();
        print_document_definition(&mut printer, &document.definitions, index);
        if printer.0.out.is_empty() {
            continue;
        }
        if any {
            writer.write_all(b"\n\n")?;
        }
        any = true;
        writer.write_all(printer.0.out.as_bytes())?;
    }
    Ok(())
}

struct Printer(PrintBuffer);

impl Print for Printer {
    fn buffer(&mut self) -> &mut PrintBuffer {
        &mut self.0
    }

    fn print(&mut self, node: NodeRef<'_>) {
        // One function per kind, as graphql-js's `printDocASTReducer` has one `leave` per kind:
        // printing recurses once per nesting level, and a single `match` holding every kind's
        // temporaries would make each level's stack frame as large as all of them together.
        match node {
            NodeRef::Name(n) => self.push(&n.value),
            NodeRef::Variable(n) => print_variable(self, n),
            NodeRef::Document(n) => print_document(self, n),
            NodeRef::OperationDefinition(n) => print_operation_definition(self, n, false),
            NodeRef::VariableDefinition(n) => print_variable_definition(self, n),
            NodeRef::SelectionSet(n) => self.block(&n.selections),
            NodeRef::Field(n) => print_field(self, n),
            NodeRef::Argument(n) => print_name_and_value(self, &n.name, &n.value),
            NodeRef::FragmentArgument(n) => print_name_and_value(self, &n.name, &n.value),
            NodeRef::FragmentSpread(n) => print_fragment_spread(self, n),
            NodeRef::InlineFragment(n) => print_inline_fragment(self, n),
            NodeRef::FragmentDefinition(n) => print_fragment_definition(self, n),
            NodeRef::IntValue(n) => self.push(&n.value),
            NodeRef::FloatValue(n) => self.push(&n.value),
            NodeRef::StringValue(n) => print_string_value(self, n),
            NodeRef::BooleanValue(n) => self.push(if n.value { "true" } else { "false" }),
            NodeRef::NullValue(_) => self.push("null"),
            NodeRef::EnumValue(n) => self.push(&n.value),
            NodeRef::ListValue(n) => print_list_value(self, n),
            NodeRef::ObjectValue(n) => print_object_value(self, n),
            NodeRef::ObjectField(n) => print_name_and_value(self, &n.name, &n.value),
            NodeRef::Directive(n) => print_directive(self, n),
            NodeRef::NamedType(n) => self.node(&n.name),
            NodeRef::ListType(n) => print_list_type(self, n),
            NodeRef::NonNullType(n) => print_non_null_type(self, n),
            NodeRef::SchemaDefinition(n) => print_schema_definition(self, n),
            NodeRef::OperationTypeDefinition(n) => print_operation_type_definition(self, n),
            NodeRef::ScalarTypeDefinition(n) => print_scalar_type_definition(self, n),
            NodeRef::ObjectTypeDefinition(n) => print_object_type_definition(self, n),
            NodeRef::FieldDefinition(n) => print_field_definition(self, n),
            NodeRef::InputValueDefinition(n) => print_input_value_definition(self, n),
            NodeRef::InterfaceTypeDefinition(n) => print_interface_type_definition(self, n),
            NodeRef::UnionTypeDefinition(n) => print_union_type_definition(self, n),
            NodeRef::EnumTypeDefinition(n) => print_enum_type_definition(self, n),
            NodeRef::EnumValueDefinition(n) => print_enum_value_definition(self, n),
            NodeRef::InputObjectTypeDefinition(n) => print_input_object_type_definition(self, n),
            NodeRef::DirectiveDefinition(n) => print_directive_definition(self, n),
            NodeRef::SchemaExtension(n) => print_schema_extension(self, n),
            NodeRef::ScalarTypeExtension(n) => print_scalar_type_extension(self, n),
            NodeRef::ObjectTypeExtension(n) => print_object_type_extension(self, n),
            NodeRef::InterfaceTypeExtension(n) => print_interface_type_extension(self, n),
            NodeRef::UnionTypeExtension(n) => print_union_type_extension(self, n),
            NodeRef::EnumTypeExtension(n) => print_enum_type_extension(self, n),
            NodeRef::InputObjectTypeExtension(n) => print_input_object_type_extension(self, n),
            NodeRef::DirectiveExtension(n) => print_directive_extension(self, n),
            NodeRef::TypeCoordinate(n) => self.node(&n.name),
            NodeRef::MemberCoordinate(n) => print_member_coordinate(self, n),
            NodeRef::ArgumentCoordinate(n) => print_argument_coordinate(self, n),
            NodeRef::DirectiveCoordinate(n) => print_directive_coordinate(self, n),
            NodeRef::DirectiveArgumentCoordinate(n) => print_directive_argument_coordinate(self, n),
        }
    }
}

fn print_variable(p: &mut Printer, n: &Variable) {
    p.push("$");
    p.node(&n.name);
}

/// `join(definitions, "\n\n")`.
fn print_document(p: &mut Printer, n: &Document) {
    let mut any = false;
    for index in 0..n.definitions.len() {
        p.part(&mut any, "\n\n", |p| {
            print_document_definition(p, &n.definitions, index)
        });
    }
}

fn print_document_definition(p: &mut Printer, definitions: &[Definition], index: usize) {
    match &definitions[index] {
        // Divergence from graphql-js, which prints `{ a }` here and so changes the document's
        // meaning: a `{` after a definition without a body reads back as that body.
        Definition::OperationDefinition(operation) if index > 0 && takes_a_body(&definitions[index - 1]) => {
            print_operation_definition(p, operation, true)
        }
        definition => p.node(definition),
    }
}

/// Whether a `{` printed right after `definition` would be parsed as part of it: a type,
/// interface, input or enum definition or extension without fields or values, or a schema
/// extension without operation types.
fn takes_a_body(definition: &Definition) -> bool {
    match definition {
        Definition::ObjectTypeDefinition(n) => n.fields.is_empty(),
        Definition::InterfaceTypeDefinition(n) => n.fields.is_empty(),
        Definition::InputObjectTypeDefinition(n) => n.fields.is_empty(),
        Definition::EnumTypeDefinition(n) => n.values.is_empty(),
        Definition::ObjectTypeExtension(n) => n.fields.is_empty(),
        Definition::InterfaceTypeExtension(n) => n.fields.is_empty(),
        Definition::InputObjectTypeExtension(n) => n.fields.is_empty(),
        Definition::EnumTypeExtension(n) => n.values.is_empty(),
        Definition::SchemaExtension(n) => n.operation_types.is_empty(),
        _ => false,
    }
}

/// `prefix = wrap("", description, "\n") + join([operation, join([name, varDefs]), directives],
/// " ")`, then the selection set alone when the prefix is `query` (unless `keyword`), or after
/// the prefix and a space.
fn print_operation_definition(p: &mut Printer, n: &OperationDefinition, keyword: bool) {
    let start = p.len();
    p.description(&n.description);
    let mut any = false;
    p.part(&mut any, " ", |p| p.push(n.operation.as_str()));
    p.part(&mut any, " ", |p| {
        p.optional(&n.name);
        print_variable_definitions(p, &n.variable_definitions);
    });
    p.part(&mut any, " ", |p| p.join(&n.directives, " "));
    if !keyword && &p.0.out[start..] == "query" {
        p.truncate(start);
    } else {
        p.push(" ");
    }
    p.node(&n.selection_set);
}

/// `wrap("(", join(varDefs, ", "), ")")`, or `wrap("(\n", join(varDefs, "\n"), "\n)")` when a
/// variable definition spans lines.
fn print_variable_definitions(p: &mut Printer, nodes: &[VariableDefinition]) {
    let line = p.len();
    p.push("(");
    let (first, any) = p.items(nodes, ", ", false);
    if !any {
        p.truncate(line);
        return;
    }
    p.push(")");
    if p.0.items_break_lines(first) {
        p.0.relayout(first, line, "(\n", "\n)", false);
    } else {
        p.0.end_items(first);
    }
}

fn print_variable_definition(p: &mut Printer, n: &VariableDefinition) {
    p.description(&n.description);
    p.node(&n.variable);
    p.push(": ");
    p.node(&n.ty);
    p.wrap(" = ", |p| p.optional(&n.default_value), "");
    p.wrap(" ", |p| p.join(&n.directives, " "), "");
}

fn print_field(p: &mut Printer, n: &Field) {
    let start = p.len();
    p.wrap("", |p| p.optional(&n.alias), ": ");
    p.node(&n.name);
    print_wrapped_args(p, start, &n.arguments);
    p.wrap(" ", |p| p.join(&n.directives, " "), "");
    p.wrap(" ", |p| p.optional(&n.selection_set), "");
}

/// `wrappedLineAndArgs(prefix, args)`: `prefix + wrap("(", join(args, ", "), ")")`, or when that
/// line is longer than 80, `prefix + wrap("(\n", indent(join(args, "\n")), "\n)")`. The prefix
/// is the text written since `prefix_start`.
fn print_wrapped_args<T: AsNodeRef>(p: &mut Printer, prefix_start: usize, args: &[T]) {
    let line = p.len();
    p.push("(");
    let (first, any) = p.items(args, ", ", false);
    if !any {
        p.truncate(line);
        return;
    }
    p.push(")");
    if p.0.line_length(prefix_start) > MAX_LINE_LENGTH {
        p.0.relayout(first, line, "(\n", "\n)", true);
    } else {
        p.0.end_items(first);
    }
}

fn print_name_and_value(p: &mut Printer, name: &Name, value: &Value) {
    p.node(name);
    p.push(": ");
    p.node(value);
}

fn print_fragment_spread(p: &mut Printer, n: &FragmentSpread) {
    let start = p.len();
    p.push("...");
    p.node(&n.name);
    print_wrapped_args(p, start, &n.arguments);
    p.wrap(" ", |p| p.join(&n.directives, " "), "");
}

fn print_inline_fragment(p: &mut Printer, n: &InlineFragment) {
    let mut any = false;
    p.part(&mut any, " ", |p| p.push("..."));
    p.part(&mut any, " ", |p| p.wrap("on ", |p| p.optional(&n.type_condition), ""));
    p.part(&mut any, " ", |p| p.join(&n.directives, " "));
    p.part(&mut any, " ", |p| p.node(&n.selection_set));
}

fn print_fragment_definition(p: &mut Printer, n: &FragmentDefinition) {
    p.description(&n.description);
    p.push("fragment ");
    p.node(&n.name);
    p.wrap("(", |p| p.join(&n.variable_definitions, ", "), ")");
    p.push(" on ");
    p.node(&n.type_condition);
    p.push(" ");
    p.wrap("", |p| p.join(&n.directives, " "), " ");
    p.node(&n.selection_set);
}

fn print_string_value(p: &mut Printer, n: &StringValue) {
    if n.block {
        p.0.push_built(|text| write_block_string(text, &n.value, false));
    } else {
        write_string(&mut p.0.out, &n.value);
    }
}

/// `"[" + join(values, ", ") + "]"`, or when that is longer than 80,
/// `"[\n" + indent(join(values, "\n")) + "\n]"`.
fn print_list_value(p: &mut Printer, n: &ListValue) {
    let start = p.len();
    p.push("[");
    let (first, _) = p.items(&n.values, ", ", false);
    p.push("]");
    if p.0.line_length(start) > MAX_LINE_LENGTH {
        p.0.relayout(first, start, "[\n", "\n]", true);
    } else {
        p.0.end_items(first);
    }
}

/// `"{ " + join(fields, ", ") + " }"`, or when that is longer than 80, `block(fields)`.
fn print_object_value(p: &mut Printer, n: &ObjectValue) {
    let start = p.len();
    p.push("{ ");
    let (first, _) = p.items(&n.fields, ", ", false);
    p.push(" }");
    if p.0.line_length(start) > MAX_LINE_LENGTH {
        p.0.relayout(first, start, "{\n", "\n}", true);
    } else {
        p.0.end_items(first);
    }
}

fn print_directive(p: &mut Printer, n: &Directive) {
    p.push("@");
    p.node(&n.name);
    p.wrap("(", |p| p.join(&n.arguments, ", "), ")");
}

fn print_list_type(p: &mut Printer, n: &ListType) {
    p.push("[");
    p.node(&n.ty);
    p.push("]");
}

fn print_non_null_type(p: &mut Printer, n: &NonNullType) {
    p.node(&n.ty);
    p.push("!");
}

fn print_schema_definition(p: &mut Printer, n: &SchemaDefinition) {
    p.description(&n.description);
    let mut any = false;
    p.part(&mut any, " ", |p| p.push("schema"));
    p.part(&mut any, " ", |p| p.join(&n.directives, " "));
    p.part(&mut any, " ", |p| p.block(&n.operation_types));
}

fn print_operation_type_definition(p: &mut Printer, n: &OperationTypeDefinition) {
    p.push(n.operation.as_str());
    p.push(": ");
    p.node(&n.ty);
}

fn print_scalar_type_definition(p: &mut Printer, n: &ScalarTypeDefinition) {
    p.description(&n.description);
    let mut any = false;
    p.part(&mut any, " ", |p| p.push("scalar"));
    p.part(&mut any, " ", |p| p.node(&n.name));
    p.part(&mut any, " ", |p| p.join(&n.directives, " "));
}

/// `join([keyword, name, wrap("implements ", join(interfaces, " & ")), join(directives, " "),
/// block(fields)], " ")` of object and interface definitions and extensions.
fn print_object_like(
    p: &mut Printer,
    keyword: &str,
    name: &Name,
    interfaces: &[NamedType],
    directives: &[Directive],
    fields: &[FieldDefinition],
) {
    let mut any = false;
    p.part(&mut any, " ", |p| p.push(keyword));
    p.part(&mut any, " ", |p| p.node(name));
    p.part(&mut any, " ", |p| {
        p.wrap("implements ", |p| p.join(interfaces, " & "), "")
    });
    p.part(&mut any, " ", |p| p.join(directives, " "));
    p.part(&mut any, " ", |p| p.block(fields));
}

fn print_object_type_definition(p: &mut Printer, n: &ObjectTypeDefinition) {
    p.description(&n.description);
    print_object_like(p, "type", &n.name, &n.interfaces, &n.directives, &n.fields);
}

fn print_field_definition(p: &mut Printer, n: &FieldDefinition) {
    p.description(&n.description);
    p.node(&n.name);
    print_args_definition(p, &n.arguments);
    p.push(": ");
    p.node(&n.ty);
    p.wrap(" ", |p| p.join(&n.directives, " "), "");
}

/// The argument list of `FieldDefinition` and `DirectiveDefinition`: `wrap("(", join(args,
/// ", "), ")")`, or `wrap("(\n", indent(join(args, "\n")), "\n)")` when an argument spans lines.
fn print_args_definition(p: &mut Printer, args: &[InputValueDefinition]) {
    let line = p.len();
    p.push("(");
    let (first, any) = p.items(args, ", ", false);
    if !any {
        p.truncate(line);
        return;
    }
    p.push(")");
    if p.0.items_break_lines(first) {
        p.0.relayout(first, line, "(\n", "\n)", true);
    } else {
        p.0.end_items(first);
    }
}

fn print_input_value_definition(p: &mut Printer, n: &InputValueDefinition) {
    p.description(&n.description);
    let mut any = false;
    p.part(&mut any, " ", |p| {
        p.node(&n.name);
        p.push(": ");
        p.node(&n.ty);
    });
    p.part(&mut any, " ", |p| p.wrap("= ", |p| p.optional(&n.default_value), ""));
    p.part(&mut any, " ", |p| p.join(&n.directives, " "));
}

fn print_interface_type_definition(p: &mut Printer, n: &InterfaceTypeDefinition) {
    p.description(&n.description);
    print_object_like(p, "interface", &n.name, &n.interfaces, &n.directives, &n.fields);
}

/// `join([keyword, name, join(directives, " "), wrap("= ", join(types, " | "))], " ")`.
fn print_union_like(p: &mut Printer, keyword: &str, name: &Name, directives: &[Directive], types: &[NamedType]) {
    let mut any = false;
    p.part(&mut any, " ", |p| p.push(keyword));
    p.part(&mut any, " ", |p| p.node(name));
    p.part(&mut any, " ", |p| p.join(directives, " "));
    p.part(&mut any, " ", |p| p.wrap("= ", |p| p.join(types, " | "), ""));
}

fn print_union_type_definition(p: &mut Printer, n: &UnionTypeDefinition) {
    p.description(&n.description);
    print_union_like(p, "union", &n.name, &n.directives, &n.types);
}

/// `join([keyword, name, join(directives, " "), block(members)], " ")` of enum and input object
/// definitions and extensions.
fn print_block_like<T: AsNodeRef>(
    p: &mut Printer,
    keyword: &str,
    name: &Name,
    directives: &[Directive],
    members: &[T],
) {
    let mut any = false;
    p.part(&mut any, " ", |p| p.push(keyword));
    p.part(&mut any, " ", |p| p.node(name));
    p.part(&mut any, " ", |p| p.join(directives, " "));
    p.part(&mut any, " ", |p| p.block(members));
}

fn print_enum_type_definition(p: &mut Printer, n: &EnumTypeDefinition) {
    p.description(&n.description);
    print_block_like(p, "enum", &n.name, &n.directives, &n.values);
}

fn print_enum_value_definition(p: &mut Printer, n: &EnumValueDefinition) {
    p.description(&n.description);
    let mut any = false;
    p.part(&mut any, " ", |p| p.node(&n.name));
    p.part(&mut any, " ", |p| p.join(&n.directives, " "));
}

fn print_input_object_type_definition(p: &mut Printer, n: &InputObjectTypeDefinition) {
    p.description(&n.description);
    print_block_like(p, "input", &n.name, &n.directives, &n.fields);
}

fn print_directive_definition(p: &mut Printer, n: &DirectiveDefinition) {
    p.description(&n.description);
    p.push("directive @");
    p.node(&n.name);
    print_args_definition(p, &n.arguments);
    p.wrap(" ", |p| p.join(&n.directives, " "), "");
    if n.repeatable {
        p.push(" repeatable");
    }
    p.push(" on ");
    p.join(&n.locations, " | ");
}

fn print_schema_extension(p: &mut Printer, n: &SchemaExtension) {
    let mut any = false;
    p.part(&mut any, " ", |p| p.push("extend schema"));
    p.part(&mut any, " ", |p| p.join(&n.directives, " "));
    p.part(&mut any, " ", |p| p.block(&n.operation_types));
}

fn print_scalar_type_extension(p: &mut Printer, n: &ScalarTypeExtension) {
    let mut any = false;
    p.part(&mut any, " ", |p| p.push("extend scalar"));
    p.part(&mut any, " ", |p| p.node(&n.name));
    p.part(&mut any, " ", |p| p.join(&n.directives, " "));
}

fn print_object_type_extension(p: &mut Printer, n: &ObjectTypeExtension) {
    print_object_like(p, "extend type", &n.name, &n.interfaces, &n.directives, &n.fields);
}

fn print_interface_type_extension(p: &mut Printer, n: &InterfaceTypeExtension) {
    print_object_like(p, "extend interface", &n.name, &n.interfaces, &n.directives, &n.fields);
}

fn print_union_type_extension(p: &mut Printer, n: &UnionTypeExtension) {
    print_union_like(p, "extend union", &n.name, &n.directives, &n.types);
}

fn print_enum_type_extension(p: &mut Printer, n: &EnumTypeExtension) {
    print_block_like(p, "extend enum", &n.name, &n.directives, &n.values);
}

fn print_input_object_type_extension(p: &mut Printer, n: &InputObjectTypeExtension) {
    print_block_like(p, "extend input", &n.name, &n.directives, &n.fields);
}

fn print_directive_extension(p: &mut Printer, n: &DirectiveExtension) {
    let mut any = false;
    p.part(&mut any, " ", |p| {
        p.push("extend directive @");
        p.node(&n.name);
    });
    p.part(&mut any, " ", |p| p.join(&n.directives, " "));
}

fn print_member_coordinate(p: &mut Printer, n: &MemberCoordinate) {
    p.node(&n.name);
    p.wrap(".", |p| p.node(&n.member_name), "");
}

fn print_argument_coordinate(p: &mut Printer, n: &ArgumentCoordinate) {
    p.node(&n.name);
    p.wrap(".", |p| p.node(&n.field_name), "");
    p.wrap("(", |p| p.node(&n.argument_name), ":)");
}

fn print_directive_coordinate(p: &mut Printer, n: &DirectiveCoordinate) {
    p.push("@");
    p.node(&n.name);
}

fn print_directive_argument_coordinate(p: &mut Printer, n: &DirectiveArgumentCoordinate) {
    p.push("@");
    p.node(&n.name);
    p.wrap("(", |p| p.node(&n.argument_name), ":)");
}

/// graphql-js `printString`: a double-quoted string with JSON-style escapes.
fn write_string(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '\u{8}' => out.push_str("\\b"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\u{c}' => out.push_str("\\f"),
            '\r' => out.push_str("\\r"),
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{0}'..='\u{1f}' | '\u{7f}'..='\u{9f}' => {
                use std::fmt::Write;
                let _ = write!(out, "\\u{:04X}", c as u32);
            }
            _ => out.push(c),
        }
    }
    out.push('"');
}
