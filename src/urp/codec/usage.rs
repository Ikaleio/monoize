//! Reads and writes token counts by a table of native names.

use super::value::{Object, Parsed, Put};
use crate::urp::{Layout, Reader, Spelling, TokenCounts};
use serde_json::{Map, Value};

/// A native count and the typed field that holds it.
pub(super) type Count = (&'static str, fn(&mut TokenCounts) -> &mut Option<u64>);

/// The counts of one native object. The first group of a table has no name, because its counts are
/// members of the usage object itself.
pub(super) type Group = (&'static str, &'static [Count]);

/// A count, also from a provider that writes it as a decimal or as text.
pub(super) fn count(value: Value) -> Parsed<u64> {
    let read = match &value {
        Value::Number(number) => number.as_u64().or_else(|| {
            let decimal = number.as_f64()?;
            (decimal >= 0.0 && decimal.fract() == 0.0).then_some(decimal as u64)
        }),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    };
    read.ok_or(value)
}

/// The reasoning that the output of an OpenAI usage object leaves out. Only the total can tell.
/// Reasoning above the output cannot, because some vendors count one token too many.
pub(super) fn reasoning_apart(
    [input, output, reasoning, total]: [Option<&Value>; 4],
) -> Option<u64> {
    let known = |value: Option<&Value>| count(value?.clone()).ok();
    let reasoning = known(reasoning).filter(|count| *count > 0)?;
    let sum = known(input)?
        .checked_add(known(output)?)?
        .checked_add(reasoning)?;
    (known(total)? == sum).then_some(reasoning)
}

/// Takes an output that leaves out the reasoning `apart`, which the typed count includes.
pub(super) fn take_visible(reader: &mut Reader, key: &str, apart: u64) -> Option<u64> {
    reader.take_spelled(key, |value| {
        count(value).map(|visible| (visible + apart, Spelling::WithoutReasoning))
    })
}

/// Turns the output back into what the native object counted under `key`.
pub(super) fn restore_visible(layout: &Layout, key: &str, counts: &mut TokenCounts) {
    if layout.spelling(key) == Some(&Spelling::WithoutReasoning) {
        let reasoning = counts.reasoning.unwrap_or(0);
        counts.output = counts.output.map(|all| all.saturating_sub(reasoning));
    }
}

pub(super) fn read(table: &[Group], reader: &mut Reader) -> TokenCounts {
    let mut counts = TokenCounts::default();
    for (name, group) in table {
        let mut read = |reader: &mut Reader| {
            for (key, field) in *group {
                if let Some(value) = reader.take(key, count) {
                    *field(&mut counts) = Some(value);
                }
            }
        };
        if name.is_empty() {
            read(reader);
        } else {
            reader.group(name, read);
        }
    }
    counts
}

/// Writes every count that the provider reported. A zero that the native object did not have is
/// left out, because the client would read it as a report.
pub(super) fn write(table: &[Group], counts: &TokenCounts, layout: &Layout) -> Object {
    let mut counts = counts.clone();
    let mut object = Map::new();
    for (name, group) in table {
        let own = if name.is_empty() {
            Some(layout)
        } else {
            layout.nested(name)
        };
        let mut members = Map::new();
        for (key, field) in *group {
            let had = own.is_some_and(|own| own.is_typed(key));
            if let Some(value) = *field(&mut counts)
                && (value > 0 || had || layout.is_empty())
            {
                members.put(key, value);
            }
        }
        if name.is_empty() {
            object.extend(members);
        } else if !members.is_empty() {
            object.put(name, members);
        }
    }
    object
}
