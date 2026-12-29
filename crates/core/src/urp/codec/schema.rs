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

/// Gemini's Schema message uses OpenAPI types and ProtoJSON int64 strings. The separate
/// parametersJsonSchema dialect is already JSON Schema and never needs these rewrites.
fn from_open_api(schema: &mut Value) {
    let Value::Object(object) = schema else {
        return;
    };
    if let Some(Value::String(kind)) = object.get_mut("type") {
        kind.make_ascii_lowercase();
    } else if !object.contains_key("type") && object.contains_key("properties") {
        object.insert("type".into(), "object".into());
    }
    object.shift_remove("propertyOrdering");
    if object.get("format").is_some_and(|format| format == "enum") && object.contains_key("enum") {
        object.shift_remove("format");
    }
    for (source, target) in [("defs", "$defs"), ("ref", "$ref")] {
        if !object.contains_key(target)
            && let Some(value) = object.shift_remove(source)
        {
            object.insert(target.into(), value);
        }
    }
    for (key, value) in object.iter_mut() {
        match (key.as_str(), value) {
            ("$ref", Value::String(reference)) if reference.starts_with("#/defs/") => {
                reference.insert(2, '$');
            }
            (
                "minLength" | "maxLength" | "minItems" | "maxItems" | "minProperties"
                | "maxProperties",
                bound,
            ) => {
                if let Some(count) = bound.as_str().and_then(|s| s.parse::<u64>().ok()) {
                    *bound = count.into();
                }
            }
            ("items" | "additionalProperties", inner) => from_open_api(inner),
            ("properties" | "$defs" | "defs", Value::Object(named)) => {
                named.values_mut().for_each(from_open_api)
            }
            ("anyOf" | "oneOf" | "allOf" | "prefixItems", Value::Array(items)) => {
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
