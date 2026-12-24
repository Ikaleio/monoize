//! Search options, which Messages, Responses and Chat write almost alike.

use super::value::{Object, Put, exactly, string, strings};
use crate::urp::{Location, Reader, SearchOptions};
use serde_json::{Map, Value};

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
