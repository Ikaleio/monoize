mod channels;
pub(crate) mod keys;
mod providers;
mod requested;
mod settings;
mod view;
pub(super) use providers::{Expected, conflict, create, enable, remove_upstream, reorder, update};
pub(super) use settings::SettingsPatch;

use super::config::toml_error;
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Error {
    pub code: ErrorCode,
    /// English detail for the log and for text the controller cannot translate.
    pub message: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ErrorCode {
    /// The file changed after the controller read it.
    ConfigConflict,
    ProviderConflict,
    RoleConflict(&'static str, &'static str),
    RoleRuleConflict(&'static str, usize),
    Invalid,
    NotFound,
    AlreadyExists,
    /// A file could not be read or written.
    File,
}

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::Path;
use toml_edit::{Array, DocumentMut, InlineTable, Item, Table, TableLike, Value};

pub(super) use view::{Prepared, View, profiles};

pub(super) fn error(code: ErrorCode, message: impl Into<String>) -> Error {
    Error {
        code,
        message: message.into(),
    }
}

pub(super) fn invalid(message: impl Into<String>) -> Error {
    error(ErrorCode::Invalid, message)
}

fn shape() -> Error {
    invalid("Check the tables and arrays in the Lite configuration.")
}

fn missing(kind: &str, name: &str) -> Error {
    error(
        ErrorCode::NotFound,
        format!("{kind} '{name}' no longer exists. Reload the file."),
    )
}

pub(super) fn stale() -> Error {
    error(
        ErrorCode::ConfigConflict,
        "The file changed. Reload it before saving.",
    )
}

fn read(path: &Path) -> Result<Option<String>, Error> {
    match std::fs::read_to_string(path) {
        Ok(source) => Ok(Some(source)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(error(ErrorCode::File, format!("{}: {e}", path.display()))),
    }
}

pub(super) fn document(source: &str) -> Result<toml_edit::Document<&str>, Error> {
    toml_edit::Document::parse(source).map_err(|e| {
        invalid(toml_error(
            source,
            e.span().map_or(0, |r| r.start),
            e.message(),
        ))
    })
}

pub(super) fn load(path: &Path) -> Prepared {
    let source = read(path);
    let mut result = Prepared::new(path, source.as_ref().ok().and_then(|s| s.as_deref()));
    if let Err(e) = source.and_then(|s| s.map_or(Ok(()), |s| result.compile(&s))) {
        result.view.service.health = view::failure(e.message);
    }
    result
}

pub(super) fn save(
    path: &Path,
    current: &View,
    change: impl FnOnce(&mut DocumentMut, &View) -> Result<Expected, Error>,
) -> Result<Prepared, Error> {
    let source = read(path)?;
    if current.service.revision != view::revision(source.as_deref()) {
        return Err(stale());
    }
    let original = source.as_deref().unwrap_or_default();
    let normalized = crate::files::body(original);
    let mut doc = document(&normalized)?.into_mut();
    let expected = change(&mut doc, current)?;
    let mut updated = doc.to_string();
    if !original.is_empty() && !original.ends_with('\n') {
        updated = updated.trim_end_matches('\n').to_owned();
    }
    let updated = crate::files::formatted(original, updated);
    let mut result = Prepared::new(path, Some(&updated));
    result.compile(&updated)?;
    result.view.versions(current);
    expected.verify(current, &mut result.view)?;
    if updated == original {
        return Ok(result);
    }
    super::profiles::write_checked(path, &updated, source.is_some(), || {
        if read(path)? != source {
            return Err(stale());
        }
        Ok(())
    })?;
    Ok(result)
}

fn string_field<'a>(item: &'a Item, key: &str) -> Option<&'a str> {
    item.get(key)?.as_str()
}

fn array_items(item: Option<&Item>) -> impl Iterator<Item = &Item> {
    (0..).map_while(move |i| item?.get(i))
}

pub(super) fn set_field(table: &mut dyn TableLike, key: &str, value: impl Into<Value>) {
    let mut value = value.into();
    if let Some(old) = table.get_mut(key).and_then(Item::as_value_mut) {
        if old.as_str().is_some() && old.as_str() == value.as_str() {
            return;
        }
        *value.decor_mut() = old.decor().clone();
        *old = value;
    } else {
        table.insert(key, Item::Value(value));
    }
}

fn validate_names<'a>(names: impl Iterator<Item = &'a str>) -> Result<(), Error> {
    let mut seen = HashSet::new();
    for name in names {
        if name.trim().is_empty() || !seen.insert(name) {
            return Err(invalid("Names must be non-empty and unique."));
        }
    }
    Ok(())
}

fn update_list<'a>(
    table: &mut dyn TableLike,
    key: &str,
    values: impl Iterator<Item = &'a str> + Clone,
) {
    let Some(array) = table.get_mut(key).and_then(Item::as_array_mut) else {
        return set_field(table, key, values.collect::<Array>());
    };
    if array.iter().filter_map(Value::as_str).eq(values.clone()) {
        return;
    }
    // After a comma, toml_edit puts the inline comment in the *next* prefix.
    let mut saved = HashMap::<String, Vec<(Value, String)>>::new();
    let (mut after, end) = split_comments(array.trailing().as_str().unwrap_or_default());
    let end = end.to_owned();
    for i in (0..array.len()).rev() {
        let mut item = array.remove(i);
        let prefix = item
            .decor()
            .prefix()
            .and_then(|s| s.as_str())
            .unwrap_or_default();
        let (previous, leading) = split_comments(prefix);
        let leading = leading.to_owned();
        item.decor_mut().set_prefix(leading);
        if let Some(name) = item.as_str() {
            saved
                .entry(name.to_owned())
                .or_default()
                .push((item, after));
        }
        after = previous;
    }
    for name in values {
        let (mut item, inline) = saved
            .get_mut(name)
            .and_then(Vec::pop)
            .unwrap_or_else(|| (Value::from(name), String::new()));
        let prefix = item
            .decor()
            .prefix()
            .and_then(|s| s.as_str())
            .unwrap_or(if array.is_empty() { "" } else { " " });
        if !after.is_empty() && !prefix.starts_with('\n') {
            after.push('\n');
        }
        after.push_str(prefix);
        item.decor_mut().set_prefix(after);
        array.push_formatted(item);
        after = inline;
    }
    after.push_str(&end);
    array.set_trailing(after);
}

fn split_comments(prefix: &str) -> (String, &str) {
    if let Some((line, _)) = prefix.split_once('\n')
        && line.contains('#')
    {
        (line.into(), &prefix[line.len()..])
    } else {
        (String::new(), prefix)
    }
}

pub(super) fn activate(doc: &mut DocumentMut, name: Option<&str>) {
    match name {
        Some(name) => set_field(doc.as_table_mut(), "active_profile", name),
        None => {
            doc.remove("active_profile");
        }
    }
}

pub(super) fn save_profile(
    doc: &mut DocumentMut,
    previous: Option<&str>,
    name: &str,
    ids: &[String],
) -> Result<(), Error> {
    if name.trim().is_empty() {
        return Err(invalid("Choose a profile name."));
    }
    if ids.is_empty()
        || ids
            .iter()
            .any(|id| !array_items(doc.get("upstreams")).any(|u| string_field(u, "id") == Some(id)))
    {
        return Err(invalid("Select existing providers."));
    }
    validate_names(ids.iter().map(String::as_str))?;
    let active = previous.is_some() && previous == doc.get("active_profile").and_then(Item::as_str);
    let profiles = doc.entry("profiles").or_insert_with(|| {
        let mut table = Table::new();
        table.set_implicit(true);
        Item::Table(table)
    });
    let inline = profiles.is_inline_table();
    let profiles = profiles.as_table_like_mut().ok_or_else(|| {
        invalid(format!(
            "Cannot save profile '{name}': profiles must be a table."
        ))
    })?;
    if previous != Some(name) && profiles.contains_key(name) {
        return Err(error(
            ErrorCode::AlreadyExists,
            format!("Profile '{name}' already exists."),
        ));
    }
    if let Some(old) = previous {
        let item = profiles.get(old).ok_or_else(|| missing("Profile", old))?;
        if !view::profile_editable(item) {
            return Err(invalid(format!(
                "Open the file to edit the upstreams of profile '{old}'."
            )));
        }
        if old != name {
            let profile = profiles
                .remove(old)
                .ok_or_else(|| missing("Profile", old))?;
            profiles.insert(name, profile);
        }
    } else {
        profiles.insert(
            name,
            if inline {
                toml_edit::value(InlineTable::new())
            } else {
                Item::Table(Table::new())
            },
        );
    }
    let profile = profiles
        .get_mut(name)
        .and_then(Item::as_table_like_mut)
        .ok_or_else(|| invalid("Profile must be a table."))?;
    update_list(profile, "use_upstreams", ids.iter().map(String::as_str));
    if active {
        activate(doc, Some(name));
    }
    Ok(())
}

pub(super) fn remove_profile(doc: &mut DocumentMut, name: &str) -> Result<(), Error> {
    doc.get_mut("profiles")
        .and_then(Item::as_table_like_mut)
        .and_then(|t| t.remove(name))
        .ok_or_else(|| missing("Profile", name))?;
    if doc.get("active_profile").and_then(Item::as_str) == Some(name) {
        activate(doc, None);
    }
    Ok(())
}

fn update_profile_references(doc: &mut DocumentMut, id: &str) -> Result<(), Error> {
    let Some(profiles) = doc.get_mut("profiles").and_then(Item::as_table_like_mut) else {
        return Ok(());
    };
    let mut empty = Vec::new();
    for (name, profile) in profiles.iter_mut() {
        let simple = profile.as_table_like().is_some_and(|t| t.len() == 1);
        let Some(ids) = profile
            .get_mut("use_upstreams")
            .and_then(Item::as_array_mut)
        else {
            continue;
        };
        let Some(index) = ids.iter().position(|item| item.as_str() == Some(id)) else {
            continue;
        };
        {
            ids.remove(index);
            if ids.is_empty() {
                if !simple {
                    return Err(invalid(format!(
                        "Choose another upstream in profile '{}' in the file before removing this one.",
                        name.get()
                    )));
                }
                empty.push(name.get().to_owned());
            }
        }
    }
    for name in empty {
        remove_profile(doc, &name)?;
    }
    Ok(())
}

// TOML 1.0 inline tables cannot hold comments. Move decorated names to
// a regular table when an array first acquires model targets.
fn commented_mapping(list: &Array) -> Option<Table> {
    let mut map = Table::new();
    let prefix = |i| match list.get(i) {
        Some(v) => v
            .decor()
            .prefix()
            .and_then(|s| s.as_str())
            .unwrap_or_default(),
        None => list.trailing().as_str().unwrap_or_default(),
    };
    if !(0..=list.len()).any(|i| prefix(i).contains('#')) {
        return None;
    }
    for (i, item) in list.iter().enumerate() {
        let Some(name) = item.as_str() else { continue };
        let mut key = toml_edit::Key::new(name);
        let leading = split_comments(prefix(i)).1.trim_start_matches('\n');
        key.leaf_decor_mut().set_prefix(leading.to_owned());
        let mut target = Value::from("");
        target
            .decor_mut()
            .set_suffix(split_comments(prefix(i + 1)).0);
        map.insert_formatted(&key, Item::Value(target));
    }
    if let Some(suffix) = list.decor().suffix() {
        map.decor_mut().set_suffix(suffix.clone());
    }
    Some(map)
}

fn sparse<T: serde::Serialize + PartialEq>(
    table: &mut dyn TableLike,
    key: &str,
    next: &T,
    old: Option<&T>,
    default: &T,
) -> Result<(), Error> {
    if old == Some(next) {
        return Ok(());
    }
    if next == default {
        table.remove(key);
        return Ok(());
    }
    field(table, key, next, old)
}

// Compare against the typed value, not its spelling in the file. This preserves
// e.g. environment references, protocol aliases and glob redirect tables.
fn field<T: serde::Serialize + ?Sized>(
    table: &mut dyn TableLike,
    key: &str,
    value: &T,
    previous: Option<&T>,
) -> Result<(), Error> {
    let json = serde_json::to_value(value).map_err(|e| invalid(e.to_string()))?;
    let before = previous
        .map(serde_json::to_value)
        .transpose()
        .map_err(|e| invalid(e.to_string()))?;
    if before.as_ref() == Some(&json) {
        return Ok(());
    }
    if json.is_null() {
        table.remove(key);
        return Ok(());
    }
    let mut value = if key == "transforms" {
        // TOML represents an absent transform config by omitting the field,
        // whereas the console serializes it as a JSON null.
        let mut rules = json.clone();
        if let Some(values) = rules.as_array_mut() {
            for rule in values
                .iter_mut()
                .filter_map(serde_json::Value::as_object_mut)
            {
                rule.retain(|_, v| !v.is_null());
            }
        }
        toml::Value::try_from(rules)
    } else {
        toml::Value::try_from(value)
    }
    .map_err(|_| invalid(format!("{key} cannot be represented in TOML")))?;
    compact(key, &mut value, table.get(key));
    write_value(table, key, value, before.as_ref(), Some(&json));
    Ok(())
}

// Serde emits complete runtime policies. Keep the defaults implicit in new
// TOML, but leave an explicitly configured default (and its comments) alone.
fn compact(key: &str, value: &mut toml::Value, existing: Option<&Item>) {
    use monoize_core::{
        media::{ImageCompressConfig, UrlResolveConfig},
        monoize_routing::ResponsesOptions,
    };
    if let Some(list) = value.as_array_mut() {
        for (i, v) in list.iter_mut().enumerate() {
            compact(key, v, existing.and_then(|t| t.get(i)));
        }
        return;
    }
    let Some(map) = value.as_table_mut() else {
        return;
    };
    let defaults = match key {
        "responses" => toml::Value::try_from(ResponsesOptions::default()).ok(),
        "compress_input" | "compress_output" => {
            toml::Value::try_from(ImageCompressConfig::default()).ok()
        }
        "resolve_input_urls" | "resolve_output_urls" => {
            toml::Value::try_from(UrlResolveConfig::default()).ok()
        }
        "transforms"
        | "model_overrides"
        | "capability_overrides"
        | "media_policy"
        | "downstream_wire" => None,
        _ => return,
    };
    map.retain(|name, field| {
        let before = existing.and_then(|t| t.get(name));
        if before.is_none()
            && ((name == "enabled" && field.as_bool() == Some(true))
                || defaults.as_ref().and_then(|d| d.get(name)) == Some(field))
        {
            return false;
        }
        compact(name, field, before);
        true
    });
}

fn inline(value: toml::Value) -> Value {
    match value {
        toml::Value::String(v) => v.into(),
        toml::Value::Integer(v) => v.into(),
        toml::Value::Float(v) => v.into(),
        toml::Value::Boolean(v) => v.into(),
        toml::Value::Datetime(v) => v.into(),
        toml::Value::Array(v) => Value::Array(v.into_iter().map(inline).collect()),
        toml::Value::Table(t) => {
            let mut result = InlineTable::new();
            for (k, v) in t {
                result.insert(&k, inline(v));
            }
            result.fmt();
            result.into()
        }
    }
}

fn write_value(
    table: &mut dyn TableLike,
    key: &str,
    value: toml::Value,
    previous: Option<&serde_json::Value>,
    current: Option<&serde_json::Value>,
) {
    if previous.is_some() && previous == current && table.contains_key(key) {
        return;
    }
    if let toml::Value::Table(values) = &value
        && let Some(old) = table.get_mut(key).and_then(Item::as_table_like_mut)
    {
        let removed: Vec<_> = old
            .iter()
            .filter(|(k, _)| {
                !values.contains_key(*k) && previous.is_some_and(|v| v.get(k).is_some())
            })
            .map(|(k, _)| k.to_owned())
            .collect();
        for key in removed {
            old.remove(&key);
        }
        for (k, v) in values {
            write_value(
                old,
                k,
                v.clone(),
                previous.and_then(|p| p.get(k)),
                current.and_then(|p| p.get(k)),
            );
        }
        return;
    }
    if let toml::Value::Array(list) = &value
        && list.iter().all(toml::Value::is_str)
        && table.get(key).is_some_and(Item::is_array)
    {
        return update_list(table, key, list.iter().filter_map(toml::Value::as_str));
    }
    if let toml::Value::Array(list) = &value
        && list.iter().all(toml::Value::is_table)
        && !list.is_empty()
        && let Some(array) = table.get_mut(key).and_then(Item::as_array_of_tables_mut)
    {
        update_tables(
            array,
            list,
            previous
                .and_then(|v| v.as_array())
                .map(Vec::as_slice)
                .unwrap_or_default(),
            current
                .and_then(|v| v.as_array())
                .map(Vec::as_slice)
                .unwrap_or_default(),
        );
        return;
    }
    set_field(table, key, inline(value));
}

fn update_tables(
    array: &mut toml_edit::ArrayOfTables,
    values: &[toml::Value],
    before: &[serde_json::Value],
    after: &[serde_json::Value],
) {
    let mut old: Vec<_> = std::mem::take(array).into_iter().map(Some).collect();
    let position = old
        .first()
        .and_then(Option::as_ref)
        .and_then(Table::position);
    // First reserve exact matches, including duplicates. Only then reuse a
    // remaining table for an edited rule. Its comments travel with the rule.
    let mut used = vec![false; old.len()];
    let mut matches = Vec::with_capacity(after.len());
    for value in after {
        let matched = before
            .iter()
            .zip(&used)
            .position(|(v, taken)| !taken && v == value);
        if let Some(index) = matched {
            used[index] = true;
        }
        matches.push(matched);
    }
    let mut free = used
        .iter()
        .enumerate()
        .filter_map(|(i, taken)| (!taken).then_some(i));
    for (i, value) in values.iter().enumerate() {
        let index = matches.get(i).copied().flatten().or_else(|| free.next());
        let mut row = index
            .and_then(|j| old.get_mut(j))
            .and_then(Option::take)
            .unwrap_or_default();
        let previous = index.and_then(|j| before.get(j));
        if let Some(table) = value.as_table() {
            row.retain(|k, _| {
                table.contains_key(k) || !previous.is_some_and(|p| p.get(k).is_some())
            });
            for (k, v) in table {
                write_value(
                    &mut row,
                    k,
                    v.clone(),
                    previous.and_then(|p| p.get(k)),
                    after.get(i).and_then(|p| p.get(k)),
                );
            }
        }
        if let Some(position) = position {
            move_table(&mut row, position);
        }
        array.push(row);
    }
}

fn move_table(table: &mut Table, position: isize) {
    table.set_position(position);
    for (_, item) in table.iter_mut() {
        if let Some(child) = item.as_table_mut() {
            move_table(child, position);
        } else if let Some(array) = item.as_array_of_tables_mut() {
            for child in array.iter_mut() {
                move_table(child, position);
            }
        }
    }
}
