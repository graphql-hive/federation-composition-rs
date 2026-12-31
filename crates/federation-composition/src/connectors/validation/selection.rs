use crate::connectors::{
    expand::output_items,
    mapping::OutputShape,
    schema::{split_type_ref, TypeKind},
    ConnectVersion, Connector, Diagnostic, SubgraphSchema,
};

impl SubgraphSchema {
    pub(super) fn selection(&self, connector: &Connector, seen: &mut Vec<(String, String)>) -> Result<(), Diagnostic> {
        let parent = connector.position.type_name.as_str();
        let mut path = vec![parent];
        let field = connector.position.field_name.as_deref();
        let output = if let Some(name) = field {
            let definition = self
                .lookup_field(parent, name)
                .map_err(|reason| Diagnostic::new("GRAPHQL_ERROR", "", reason))?;
            // a connector on an interface field does not resolve it on the types
            if self.kind(parent) == Some(TypeKind::Object) {
                seen.push((parent.into(), name.into()));
            }
            split_type_ref(&definition.ty).0
        } else {
            if self.kind(parent) != Some(TypeKind::Object) {
                return Err(Diagnostic::new(
                    "GRAPHQL_ERROR",
                    "",
                    "type connectors require an object type",
                ));
            }
            parent
        };
        let legacy = self.version != ConnectVersion::V0_4;
        let validate = (field.is_some() || connector.selection.has_group())
            && match self.kind(output) {
                Some(TypeKind::Object) => true,
                Some(TypeKind::Interface | TypeKind::Union) => !legacy,
                _ => false,
            };
        // expansion uses the inferred shape even when validation uses legacy selection groups
        let invalid = |error: crate::connectors::mapping::ShapeError| {
            Diagnostic::new("INVALID_SELECTION", "selection", error.to_string())
        };
        let shape = connector
            .selection
            .infer(Vec::new(), validate && !legacy, false)
            .map_err(invalid)?;
        if !validate {
            return Ok(());
        }
        let shape = if legacy {
            connector.selection.legacy_shape().map_err(invalid)?
        } else {
            shape
        };
        self.walk_selection(output, &shape, &mut path, seen)?;
        if field.is_some() && parent == output {
            return Err(Diagnostic::new(
                "CIRCULAR_REFERENCE",
                "selection",
                format!("connector returns its own parent type {parent}"),
            ));
        }
        Ok(())
    }

    fn walk_selection<'a>(
        &'a self,
        parent: &'a str,
        shape: &OutputShape,
        path: &mut Vec<&'a str>,
        seen: &mut Vec<(String, String)>,
    ) -> Result<(), Diagnostic> {
        use OutputShape::*;
        if let Array(item) = shape {
            return self.walk_selection(parent, item, path, seen);
        }
        if let OneOf(_) = shape {
            let mut choices = Vec::new();
            output_items(shape, &mut choices);
            if choices.iter().any(|choice| matches!(choice, Object(_)))
                && choices.iter().any(|choice| !matches!(choice, Object(_) | Unknown))
            {
                return Err(Diagnostic::new(
                    "INVALID_SELECTION",
                    "selection",
                    format!("{parent} needs an object, not a primitive value"),
                ));
            }
            let mut matched = false;
            let mut failure = None;
            for choice in choices {
                let depth = path.len();
                match self.walk_selection(parent, choice, path, seen) {
                    Ok(()) => matched |= matches!(choice, Object(_)),
                    Err(error) => {
                        failure.get_or_insert(error);
                        path.truncate(depth);
                    }
                }
            }
            if let Some(mut error) = failure {
                // rover uses a generic code if no object arm fits
                if !matched && error.code == "SELECTED_FIELD_NOT_FOUND" && self.kind(parent) == Some(TypeKind::Object) {
                    error.code = "GRAPHQL_ERROR";
                }
                return Err(error);
            }
            return Ok(());
        }
        let Object(fields) = shape else { return Ok(()) };
        let names = match fields.get("__typename") {
            Some(OneOf(choices)) => choices.as_slice(),
            Some(other) => std::slice::from_ref(other),
            None => &[],
        };
        let abstract_type = matches!(self.kind(parent), Some(TypeKind::Interface | TypeKind::Union));
        if abstract_type {
            if !names.is_empty() {
                // interface fields count as resolved on all implementations, not just this arm
                for name in fields.keys() {
                    if self.lookup_field(parent, name).is_ok() {
                        seen.push((parent.into(), name.clone()));
                    }
                }
                for name in names {
                    let member = self
                        .output_member(parent, name)
                        .map_err(|reason| Diagnostic::new("SATISFIABILITY_ERROR", "selection", reason))?;
                    self.walk_fields(member, fields, path, seen)?;
                }
                return Ok(());
            }
            for name in fields.keys() {
                if self.lookup_field(parent, name).is_err() {
                    return Err(Diagnostic::new(
                        "SELECTED_FIELD_NOT_FOUND",
                        "selection",
                        format!("{parent}.{name} is not declared; add a literal __typename to select member fields"),
                    ));
                }
            }
            for member in self.concrete_types(parent) {
                self.walk_fields(member, fields, path, seen)?;
            }
            return Ok(());
        }
        for name in names {
            let StringLiteral(name) = name else { continue };
            if name != parent {
                return Err(Diagnostic::new(
                    "INVALID_SELECTION",
                    "selection",
                    format!("expected __typename {parent}, found {name}"),
                ));
            }
        }
        self.walk_fields(parent, fields, path, seen)
    }

    fn walk_fields<'a>(
        &'a self,
        parent: &'a str,
        fields: &indexmap::IndexMap<String, OutputShape>,
        path: &mut Vec<&'a str>,
        seen: &mut Vec<(String, String)>,
    ) -> Result<(), Diagnostic> {
        use OutputShape::*;
        fn has_object(shape: &OutputShape) -> bool {
            match shape {
                Object(_) => true,
                Array(item) => has_object(item),
                OneOf(choices) => choices.iter().any(has_object),
                _ => false,
            }
        }
        let legacy = self.version != ConnectVersion::V0_4;
        path.push(parent);
        for (name, child) in fields {
            if name == "__typename" {
                continue;
            }
            let problem =
                |code, message: &str| Diagnostic::new(code, "selection", format!("{parent}.{name} {message}"));
            let field = self
                .lookup_field(parent, name)
                .map_err(|_| problem("SELECTED_FIELD_NOT_FOUND", "is not declared"))?;
            let target = split_type_ref(&field.ty).0;
            let group = has_object(child);
            let kind = self.kind(target);
            if group && kind.is_none() {
                return Err(problem("MISSING_SCHEMA_TYPE", &format!("has unknown type {target}")));
            }
            let object = kind == Some(TypeKind::Object);
            if (!legacy || (group && field.arguments.is_empty())) && path.contains(&target) {
                return Err(problem(
                    "CIRCULAR_REFERENCE",
                    "returns a type already selected on this path",
                ));
            }
            if !field.arguments.is_empty() {
                return Err(problem(
                    "CONNECTORS_FIELD_WITH_ARGUMENTS",
                    "has arguments and must have its own connector",
                ));
            }
            seen.push((parent.into(), name.clone()));
            if group && !object {
                return Err(problem(
                    "GROUP_SELECTION_IS_NOT_OBJECT",
                    "is not an object and cannot have a group selection",
                ));
            }
            if object && !group && legacy {
                return Err(problem(
                    "GROUP_SELECTION_REQUIRED_FOR_OBJECT",
                    "is an object and requires a group selection",
                ));
            }
            if group {
                self.walk_selection(target, child, path, seen)?;
            }
        }
        path.pop();
        Ok(())
    }
}
