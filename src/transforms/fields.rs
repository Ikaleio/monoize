//! Reads and changes one control of a request by its path, such as `reasoning.effort`.
//!
//! The URP types themselves define the paths, through their JSON form. A path that no type has and a
//! value of a wrong type are therefore errors, and a new field needs no code here. Two prefixes
//! lead out of the types:
//!
//! - `extra.` names a member that the operator adds to the native body.
//! - `native.` names a member of the client that URP does not represent. It can only be removed.

use crate::urp::{Native, Request};
use serde_json::{Map, Value, json};

/// Members of a request that are no controls and have operations of their own.
const NO_CONTROLS: [&str; 4] = ["input", "tools", "native", "extra"];

const EXTRA: &str = "extra.";
const NATIVE: &str = "native.";

/// Where a path leads.
enum Place<'a> {
    Extra(&'a str),
    Native(&'a str),
    Control(&'a str),
}

fn place(path: &str) -> Result<Place<'_>, String> {
    if path.split('.').any(str::is_empty) {
        return Err(format!("`{path}` is not a path"));
    }
    if let Some(rest) = path.strip_prefix(EXTRA) {
        return Ok(Place::Extra(rest));
    }
    if let Some(rest) = path.strip_prefix(NATIVE) {
        return Ok(Place::Native(rest));
    }
    let root = path.split('.').next().unwrap_or_default();
    if NO_CONTROLS.contains(&root) {
        return Err(format!("`{root}` is not a control"));
    }
    Ok(Place::Control(path))
}

/// The current value. `None` when it is not set, or when no type has the path.
pub fn get(request: &mut Request, path: &str) -> Result<Option<Value>, String> {
    match place(path)? {
        Place::Extra(path) => Ok(find(&request.extra, path).cloned()),
        Place::Native(path) => Ok(request.native.as_ref().and_then(|n| native(n, path))),
        Place::Control(path) => with_controls(request, |request| {
            Ok(find(&controls(request)?, path).cloned())
        }),
    }
}

/// Sets a value. `null` removes it.
pub fn set(request: &mut Request, path: &str, value: Value) -> Result<(), String> {
    if value.is_null() {
        return remove(request, path);
    }
    match place(path)? {
        Place::Extra(path) => {
            insert(&mut request.extra, path, value);
            Ok(())
        }
        Place::Native(_) => Err(format!("`{path}` can only be removed, use `{EXTRA}`")),
        Place::Control(path) => with_controls(request, |request| {
            let mut fields = controls(request)?;
            insert(&mut fields, path, value.clone());
            let changed: Request = serde_json::from_value(Value::Object(fields))
                .map_err(|error| format!("`{path}` cannot be {value}: {error}"))?;
            // A type skips a member that it does not have, and the value is then gone.
            if find(&controls(&changed)?, path) != Some(&value) && !is_empty(&value) {
                return Err(format!("a request has no control `{path}`"));
            }
            *request = changed;
            Ok(())
        }),
    }
}

/// Removes a value. A value that is not set stays that way.
pub fn remove(request: &mut Request, path: &str) -> Result<(), String> {
    match place(path)? {
        Place::Extra(path) => {
            take(&mut request.extra, path);
            Ok(())
        }
        Place::Native(path) => {
            if let Some(native) = &mut request.native {
                native.remove_unknown(path);
            }
            Ok(())
        }
        Place::Control(path) => with_controls(request, |request| {
            let mut fields = controls(request)?;
            if take(&mut fields, path) {
                *request = serde_json::from_value(Value::Object(fields))
                    .map_err(|error| format!("`{path}` cannot be removed: {error}"))?;
            }
            Ok(())
        }),
    }
}

/// Whether a request can have a value here, for a rule that names no value.
pub fn check(path: &str) -> Result<(), String> {
    let Place::Control(path) = place(path)? else {
        return Ok(());
    };
    // One of these fits every control that exists.
    let samples = json!([
        "auto", "text", "client", "provider", 1, 0.5, true, ["text"], {},
        {"tier": "auto"}, {"ttl": "1h"}, {"store": true}, {"now": {}},
    ]);
    let fits = |value: &Value| {
        let mut request = Request::default();
        set(&mut request, path, value.clone()).is_ok()
            && get(&mut request, path).is_ok_and(|found| found.is_some())
    };
    let known = samples.as_array().is_some_and(|all| all.iter().any(fits));
    known
        .then_some(())
        .ok_or_else(|| format!("a request has no control `{path}`"))
}

/// Keeps everything large out of the JSON form, and what that form leaves out.
fn with_controls<T>(
    request: &mut Request,
    work: impl FnOnce(&mut Request) -> Result<T, String>,
) -> Result<T, String> {
    let input = std::mem::take(&mut request.input);
    let tools = std::mem::take(&mut request.tools);
    let native = request.native.take();
    let extra = std::mem::take(&mut request.extra);
    let managed = request.cache.managed;
    let result = work(request);
    request.input = input;
    request.tools = tools;
    request.native = native;
    request.extra = extra;
    request.cache.managed = managed;
    result
}

fn controls(request: &Request) -> Result<Map<String, Value>, String> {
    match serde_json::to_value(request) {
        Ok(Value::Object(fields)) => Ok(fields),
        Ok(_) => Ok(Map::new()),
        Err(error) => Err(error.to_string()),
    }
}

/// The types leave out an empty list or object, because it means the same as absence.
fn is_empty(value: &Value) -> bool {
    match value {
        Value::Array(items) => items.is_empty(),
        Value::Object(members) => members.is_empty(),
        _ => false,
    }
}

fn native(native: &Native, path: &str) -> Option<Value> {
    native.unknown().into_iter().find_map(|(known, value)| {
        let rest = path.strip_prefix(known.as_str())?;
        match rest.strip_prefix('.') {
            Some(rest) => find(value.as_object()?, rest).cloned(),
            None => rest.is_empty().then(|| value.clone()),
        }
    })
}

pub fn find<'a>(object: &'a Map<String, Value>, path: &str) -> Option<&'a Value> {
    match path.split_once('.') {
        Some((key, rest)) => find(object.get(key)?.as_object()?, rest),
        None => object.get(path),
    }
}

/// Writes a value, and the objects on the way to it.
pub fn insert(object: &mut Map<String, Value>, path: &str, value: Value) {
    let Some((key, rest)) = path.split_once('.') else {
        object.insert(path.to_owned(), value);
        return;
    };
    let inner = object.entry(key).or_insert(Value::Null);
    if !inner.is_object() {
        *inner = Value::Object(Map::new());
    }
    if let Value::Object(inner) = inner {
        insert(inner, rest, value);
    }
}

/// Removes a value. Returns whether it was there.
pub fn take(object: &mut Map<String, Value>, path: &str) -> bool {
    match path.split_once('.') {
        Some((key, rest)) => object
            .get_mut(key)
            .and_then(Value::as_object_mut)
            .is_some_and(|inner| take(inner, rest)),
        None => object.shift_remove(path).is_some(),
    }
}
