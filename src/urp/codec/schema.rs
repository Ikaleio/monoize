//! Translates schema dialects.

use crate::urp::{Schema, SchemaDialect};
use serde_json::{Value, json};

/// The schema as JSON Schema.
pub(super) fn json_schema(schema: Schema) -> Value {
    let Schema { dialect, mut value } = schema;
    if dialect == SchemaDialect::OpenApi {
        from_open_api(&mut value);
    }
    value
}

/// Gemini writes types in capitals and marks an optional `null` with `nullable`.
fn from_open_api(schema: &mut Value) {
    let Value::Object(object) = schema else {
        return;
    };
    if let Some(Value::String(kind)) = object.get_mut("type") {
        kind.make_ascii_lowercase();
    }
    object.shift_remove("propertyOrdering");
    for (key, value) in object.iter_mut() {
        match (key.as_str(), value) {
            ("items" | "additionalProperties", inner) => from_open_api(inner),
            ("properties" | "$defs" | "defs", Value::Object(named)) => {
                named.values_mut().for_each(from_open_api)
            }
            ("anyOf" | "prefixItems", Value::Array(items)) => {
                items.iter_mut().for_each(from_open_api)
            }
            _ => {}
        }
    }
    if object.shift_remove("nullable") != Some(Value::Bool(true)) {
        return;
    }
    if let Some(Value::Array(values)) = object.get_mut("enum")
        && !values.contains(&Value::Null)
    {
        values.push(Value::Null);
    }
    if let Some(kind) = object.get_mut("type") {
        *kind = json!([kind.take(), "null"]);
    } else if let Some(Value::Array(options)) = object.get_mut("anyOf") {
        options.push(json!({"type": "null"}));
    }
}
