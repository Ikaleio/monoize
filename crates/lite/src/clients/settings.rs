use super::{Error, invalid};
use crate::files::{body, formatted};
use jsonc_parser::cst::{CstInputValue, CstObject, CstRootNode};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::Path;
use toml_edit::{DocumentMut, Item, Table, TableLike};

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
pub(super) enum Format {
    Json,
    Jsonc,
    Toml,
    Yaml,
    Cordis,
    Dotenv,
}

fn json_doc(source: &str) -> Result<CstRootNode, Error> {
    CstRootNode::parse(source, &Default::default()).map_err(|e| {
        invalid(format!(
            "Fix the JSON at line {}, column {}.",
            e.line_display(),
            e.column_display()
        ))
    })
}

fn malformed() -> Error {
    invalid("Expected a settings object. Fix the file and try again.")
}

impl Format {
    pub fn parse(self, text: &str) -> Result<Value, Error> {
        let source = body(text);
        if source.trim().is_empty() {
            return Ok(json!({}));
        }
        let value = match self {
            Self::Json | Self::Jsonc => json_doc(&source)?
                .to_serde_value()
                .unwrap_or_else(|| json!({})),
            Self::Toml => toml::from_str(&source).map_err(|e| {
                let pos = e.span().map_or(0, |s| s.start);
                let line = source.as_bytes()[..pos]
                    .iter()
                    .filter(|&&b| b == b'\n')
                    .count()
                    + 1;
                invalid(format!("Fix the TOML at line {line}."))
            })?,
            Self::Yaml => yaml_values(&text_or_empty(&source)?)?,
            Self::Cordis => super::dsh::providers(&source)?,
            Self::Dotenv => {
                let mut vars = json!({});
                for line in source.lines() {
                    if let Some((name, value)) = line.split_once('=') {
                        vars[name.trim().trim_start_matches("export ")] = value.into();
                    }
                }
                vars
            }
        };
        if !value.is_object() {
            return Err(malformed());
        }
        Ok(value)
    }

    pub fn apply(self, source: &str, patch: &Value) -> Result<String, Error> {
        let text = body(source);
        let result = match self {
            Self::Json | Self::Jsonc if source.is_empty() => {
                serde_json::to_string_pretty(patch).unwrap() + "\n"
            }
            Self::Json | Self::Jsonc => {
                let doc = json_doc(&text)?;
                set_json(doc.object_value_or_create().ok_or_else(malformed)?, patch)?;
                if self == Self::Json {
                    doc.set_trailing_commas(jsonc_parser::cst::TrailingCommaMode::Never);
                }
                doc.to_string()
            }
            Self::Toml => {
                let mut doc = text.parse::<DocumentMut>().map_err(|_| malformed())?;
                set_toml(doc.as_table_mut(), patch)?;
                doc.to_string()
            }
            Self::Yaml => {
                let doc = text_or_empty(&text)?;
                let root = doc.as_mapping().ok_or_else(malformed)?;
                set_yaml(&root, patch)?;
                if !text.is_empty() && yaml_trivia(&text) {
                    format!("{}\n{}", text.trim_end_matches('\n'), doc)
                } else {
                    doc.to_string()
                }
            }
            Self::Cordis => super::dsh::cordis(&text, patch)?,
            Self::Dotenv => super::dsh::dotenv(&text, patch),
        };
        Ok(formatted(source, result))
    }
}

fn yaml_trivia(text: &str) -> bool {
    text.lines()
        .all(|s| s.trim().is_empty() || s.trim_start().starts_with('#'))
}

fn text_or_empty(text: &str) -> Result<yaml_edit::Document, Error> {
    if yaml_trivia(text) {
        return Ok(yaml_edit::Document::new_mapping());
    }
    if text.lines().filter(|line| line.trim_end() == "---").count() > 1 {
        return Err(invalid("Use a single YAML document for client settings."));
    }
    text.parse()
        .map_err(|_| invalid("Fix the YAML and keep only one document in this file."))
}

fn yaml_values(doc: &yaml_edit::Document) -> Result<Value, Error> {
    let root = doc.as_mapping().ok_or_else(malformed)?;
    Ok(yaml_map(&root))
}

fn yaml_map(map: &yaml_edit::Mapping) -> Value {
    let mut data = json!({});
    for (key, node) in map.iter() {
        if let Some(key) = key.as_scalar() {
            data[key.as_string()] = yaml_value(&node);
        }
    }
    data
}

pub(super) fn yaml_value(node: &yaml_edit::YamlNode) -> Value {
    if let Some(map) = node.as_mapping() {
        return yaml_map(map);
    }
    if let Some(seq) = node.as_sequence() {
        return Value::Array(seq.values().map(|n| yaml_value(&n)).collect());
    }
    let text = node.to_string();
    if matches!(text.trim(), "" | "~" | "null" | "NULL" | "Null") {
        return Value::Null;
    }
    serde_json::from_str(&text).unwrap_or_else(|_| {
        node.as_scalar()
            .map(|s| s.as_string())
            .unwrap_or(text)
            .into()
    })
}

fn set_yaml(map: &yaml_edit::Mapping, patch: &Value) -> Result<(), Error> {
    for (key, value) in patch.as_object().ok_or_else(malformed)? {
        let key = key.as_str();
        if value.is_null() {
            map.remove(key);
        } else if let Some(text) = value.as_str() {
            map.set(key, text);
        } else if let Some(n) = value.as_i64() {
            map.set(key, n);
        } else if let Some(child) = map.get_mapping(key) {
            set_yaml(&child, value)?;
        } else if map.get(key).is_none_or(|n| yaml_value(&n).is_null()) {
            let child = yaml_edit::Mapping::new();
            set_yaml(&child, value)?;
            map.set(key, child);
        } else {
            return Err(malformed());
        }
    }
    Ok(())
}

fn input(value: &Value) -> CstInputValue {
    match value {
        Value::Bool(b) => (*b).into(),
        Value::Null => CstInputValue::Null,
        Value::Number(n) => CstInputValue::Number(n.to_string()),
        Value::String(s) => s.into(),
        Value::Array(a) => CstInputValue::Array(a.iter().map(input).collect()),
        Value::Object(o) => {
            CstInputValue::Object(o.iter().map(|(k, v)| (k.clone(), input(v))).collect())
        }
    }
}

fn set_json(object: CstObject, patch: &Value) -> Result<(), Error> {
    for (key, next) in patch.as_object().ok_or_else(malformed)? {
        let Some(prop) = object.get(key) else {
            if !next.is_null() {
                object.append(key, input(next));
            }
            continue;
        };
        if next.is_null() {
            prop.remove();
        } else if matches!(key.as_str(), "providerRules" | "providerModelRules") && next.is_array()
        {
            let array = prop.array_value().ok_or_else(malformed)?;
            for item in next.as_array().unwrap() {
                array.append(input(item));
            }
        } else if next.is_object()
            && prop
                .value()
                .and_then(|v| v.to_serde_value())
                .is_some_and(|v| v.is_null())
        {
            prop.set_value(input(next));
        } else if next.is_object() {
            set_json(prop.object_value().ok_or_else(malformed)?, next)?;
        } else if prop.value().and_then(|n| n.to_serde_value()).as_ref() != Some(next) {
            prop.set_value(input(next));
        }
    }
    Ok(())
}

fn set_toml(table: &mut dyn TableLike, patch: &Value) -> Result<(), Error> {
    for (key, next) in patch.as_object().ok_or_else(malformed)? {
        if next.is_null() {
            table.remove(key);
        } else if next.is_object() {
            let entry = table.entry(key).or_insert_with(|| {
                let mut child = Table::new();
                child.set_implicit(true);
                Item::Table(child)
            });
            set_toml(entry.as_table_like_mut().ok_or_else(malformed)?, next)?;
        } else if let Some(value) = next.as_str() {
            crate::edit::set_field(table, key, value);
        } else if let Some(value) = next.as_bool() {
            crate::edit::set_field(table, key, value);
        } else if let Some(value) = next.as_i64() {
            crate::edit::set_field(table, key, value);
        } else if let Some(args) = next.as_array() {
            let mut values = toml_edit::Array::new();
            for arg in args {
                values.push(arg.as_str().ok_or_else(malformed)?);
            }
            crate::edit::set_field(table, key, values);
        } else {
            return Err(malformed());
        }
    }
    Ok(())
}

// Descend into a newly inserted subtree too: a user may have added a sibling
// under one of our keys since the write. Never restore over a changed leaf.
fn restored(name: &str, before: &Value, written: &Value, current: &Value) -> Option<Value> {
    if before == written {
        return None;
    }
    if current == written && !before.is_object() {
        return Some(before.clone());
    }
    if name == "ANTHROPIC_CUSTOM_HEADERS" {
        let ours = written
            .as_str()?
            .lines()
            .find(|line| line.starts_with("Authorization: Bearer "))?;
        let lines = current.as_str()?;
        if !lines.lines().any(|line| line == ours) {
            return None;
        }
        let kept = lines
            .lines()
            .filter(|line| *line != ours)
            .collect::<Vec<_>>()
            .join("\n");
        return Some(if kept.is_empty() {
            before.clone()
        } else {
            kept.into()
        });
    }
    let object = written.as_object()?;
    let present = current.as_object()?;
    let mut patch = json!({});
    for (key, value) in object {
        if matches!(name, "providers" | "model_providers" | "models" | "cordis")
            && before.get(key).is_none()
            && current.get(key).is_some()
        {
            patch[key] = Value::Null;
        } else if let Some(old) = restored(key, &before[key], value, &current[key]) {
            patch[key] = old;
        }
    }
    let changes = patch.as_object().unwrap();
    if changes.is_empty() {
        return None;
    }
    if before.is_null() && changes.len() == present.len() && changes.values().all(Value::is_null) {
        return Some(Value::Null);
    }
    Some(patch)
}

pub(super) fn restore(
    format: Format,
    original: Option<&str>,
    written: &str,
    current: &str,
) -> Result<Option<String>, Error> {
    let before = format.parse(original.unwrap_or_default())?;
    let last = format.parse(written)?;
    let now = format.parse(current)?;
    let mut patch = json!({});
    for (key, value) in last.as_object().unwrap() {
        if format == Format::Cordis && before.get(key).is_none() {
            patch[key] = Value::Null;
        } else if let Some(old) = restored(key, &before[key], value, &now[key]) {
            patch[key] = old;
        }
    }
    if format == Format::Json && last["config"]["providerConfigRules"]["providerRules"].is_array() {
        // ZCode normalizes its JSON on startup, even for an unselected provider.
        // A real edit (including a comment) still requires the three-way restore.
        if now == last && serde_json::from_str::<Value>(current).is_ok() {
            return Ok(original.map(str::to_owned));
        }
        return restore_rules(current, &before, &last, &now, patch).map(Some);
    }
    if format == Format::Toml {
        super::codex::restore_selection(&before, &last, &now, &mut patch);
    }
    let source = format.apply(current, &patch)?;
    let empty = source.trim().is_empty()
        || source
            .chars()
            .filter(|c| !c.is_whitespace())
            .eq("{}".chars());
    Ok((original.is_some() || !empty).then_some(source))
}

fn restore_rules(
    source: &str,
    before: &Value,
    last: &Value,
    now: &Value,
    mut patch: Value,
) -> Result<String, Error> {
    let text = body(source);
    let doc = json_doc(&text)?;
    let root = doc.object_value().ok_or_else(malformed)?;
    let existing = &before["config"]["providerConfigRules"]["providerRules"];
    let written = &last["config"]["providerConfigRules"]["providerRules"];
    let mine = |id: &Value| {
        written
            .as_array()
            .into_iter()
            .flatten()
            .any(|r| &r["providerId"] == id)
            && !existing
                .as_array()
                .into_iter()
                .flatten()
                .any(|r| &r["providerId"] == id)
    };
    if let Some(config) = root.object_value("config") {
        for (group, name) in [
            ("providerConfigRules", "providerRules"),
            ("modelConfigRules", "providerModelRules"),
        ] {
            let Some(array) = config.object_value(group).and_then(|g| g.array_value(name)) else {
                continue;
            };
            if let Some(update) = patch
                .get_mut("config")
                .and_then(|c| c.get_mut(group))
                .and_then(Value::as_object_mut)
                && update.get(name).is_some_and(Value::is_array)
            {
                update.remove(name);
            }
            for item in array.elements().into_iter().rev() {
                if item
                    .to_serde_value()
                    .is_some_and(|v| mine(&v["providerId"]))
                {
                    item.remove();
                }
            }
        }
    }
    if mine(&now["config"]["defaultModelSelection"]["providerId"])
        && !patch.get("config").is_some_and(Value::is_null)
    {
        patch["config"]["defaultModelSelection"] =
            before["config"]["defaultModelSelection"].clone();
    }
    set_json(root, &patch)?;
    Ok(formatted(source, doc.to_string()))
}

pub(super) fn explain(path: &Path, mut error: Error) -> Error {
    error.message = format!("{}: {}", path.display(), error.message);
    error
}
