//! Search options, which Messages, Responses and Chat write almost alike.

use super::value::{Object, Put, exactly, filled, is_filled, sealed, string, strings};
use crate::payload;
use crate::urp::{
    Location, Native, Protocol, Reader, SearchAction, SearchOptions, SearchSource, Slot, Spelling,
    ToolStatus, WebSearch,
};
use serde_json::{Map, Value};

pub(super) fn query(query: String, status: ToolStatus) -> Box<WebSearch> {
    Box::new(WebSearch {
        action: Some(SearchAction::Search {
            query: Some(query),
            queries: Vec::new(),
        }),
        status: Some(status),
        ..WebSearch::default()
    })
}

/// Once all fragments are in, the query belongs to the typed action, not the JSON arguments.
pub(in crate::urp) fn split_query(text: &str) -> Option<(String, Option<String>)> {
    // Only the parser of whole arguments keeps a marker that the client spelled as text.
    if payload::may_hold_marker(text.as_bytes()) {
        return None;
    }
    let mut input: Object = serde_json::from_str(text).ok()?;
    let query = string(input.shift_remove("query")?).ok()?;
    let rest = (!input.is_empty()).then(|| Value::Object(input).to_string());
    Some((query, rest))
}

/// Protocols with a single list of sources prefer the title of a detailed result.
pub(super) fn results(search: &mut WebSearch) -> Vec<SearchSource> {
    let mut sources = std::mem::take(&mut search.sources);
    for result in std::mem::take(&mut search.results) {
        match sources.iter_mut().find(|source| source.url == result.url) {
            Some(source) if result.title.is_some() => source.title = result.title,
            Some(_) => {}
            None => sources.push(result),
        }
    }
    sources
}

pub(super) fn sources(reader: &mut Reader, key: &str, origin: Protocol) -> Vec<SearchSource> {
    reader
        .list(key, |value| {
            if !is_filled(value.get("url")) {
                return Err(value);
            }
            let Value::Object(object) = value else {
                return Err(value);
            };
            let mut source = Reader::new(object);
            let encrypted = (origin == Protocol::Messages)
                .then(|| source.take("encrypted_content", sealed(origin)))
                .flatten();
            let source = SearchSource {
                url: source.take("url", filled).unwrap_or_default(),
                title: source.take("title", string),
                encrypted,
                native: Some(Native::new(origin, source.finish())),
            };
            Ok((source, Slot::Typed(Spelling::Plain)))
        })
        .unwrap_or_default()
}

pub(super) fn write_sources(sources: Vec<SearchSource>, target: Protocol) -> Vec<Value> {
    sources
        .into_iter()
        .map(|source| {
            let layout = source.native.and_then(|native| native.into_layout(target));
            let mut object = Map::new();
            if layout.is_none() {
                let kind = if target == Protocol::Messages {
                    "web_search_result"
                } else {
                    "url"
                };
                object.put("type", kind);
            }
            if target == Protocol::Messages {
                let sealed = source.encrypted.filter(|state| state.origin == target);
                object.put_some("encrypted_content", sealed.map(|state| state.value));
            }
            object.put("url", source.url);
            if target == Protocol::Messages || layout.is_some() {
                object.put_some("title", source.title);
            }
            Value::Object(layout.unwrap_or_default().fill(object))
        })
        .collect()
}

/// Reads `allowed_domains` and `blocked_domains`.
pub(super) fn read_domains(reader: &mut Reader, options: &mut SearchOptions) {
    options.allowed_domains = reader
        .take_spelled("allowed_domains", strings)
        .unwrap_or_default();
    options.blocked_domains = reader
        .take_spelled("blocked_domains", strings)
        .unwrap_or_default();
}

pub(super) fn write_domains(allowed: Vec<String>, blocked: Vec<String>, object: &mut Object) {
    for (key, domains) in [("allowed_domains", allowed), ("blocked_domains", blocked)] {
        if !domains.is_empty() {
            object.put(key, domains);
        }
    }
}

/// Reads a `user_location` whose members stand next to its type.
pub(super) fn read_location(reader: &mut Reader) -> Option<Location> {
    if reader.peek("user_location")?.get("type")? != "approximate" {
        return None;
    }
    reader.object("user_location", |place| {
        let _ = place.take("type", exactly("approximate"));
        read_place(place)
    })
}

pub(super) fn write_location(location: Location) -> Value {
    let mut object = write_place(location);
    object.put("type", "approximate");
    Value::Object(object)
}

pub(super) fn read_place(reader: &mut Reader) -> Location {
    Location {
        city: reader.take("city", string),
        region: reader.take("region", string),
        country: reader.take("country", string),
        timezone: reader.take("timezone", string),
    }
}

pub(super) fn write_place(location: Location) -> Object {
    let Location {
        city,
        region,
        country,
        timezone,
    } = location;
    let mut object = Map::new();
    object.put_some("city", city);
    object.put_some("region", region);
    object.put_some("country", country);
    object.put_some("timezone", timezone);
    object
}
