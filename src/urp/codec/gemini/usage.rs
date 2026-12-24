//! Token counts. The provider counts thoughts apart from the answer and tool results apart from
//! the prompt, and lists the counts by modality.

use super::ORIGIN;
use super::names::{ProtoNames, fill};
use crate::urp::{
    Layout, MediumCounts, Native, Reader, Service, Slot, Spelling, Tier, TokenCounts, Usage,
    codec::usage::{Count, count},
    codec::value::{Object, Parsed, Put, token},
};
use serde_json::{Map, Value};

const PROMPT: &str = "promptTokenCount";
const ANSWER: &str = "candidatesTokenCount";
const TOTAL: &str = "totalTokenCount";

/// The last [`FOREIGN`] are names of gateways. The provider itself has no such counts.
const COUNTS: [Count; 8] = [
    (PROMPT, |counts| &mut counts.input),
    (ANSWER, |counts| &mut counts.output),
    ("toolUsePromptTokenCount", |counts| &mut counts.tool_prompt),
    ("thoughtsTokenCount", |counts| &mut counts.reasoning),
    ("cachedContentTokenCount", |counts| &mut counts.cache_read),
    ("cacheCreationTokenCount", |counts| &mut counts.cache_write),
    ("acceptedPredictionOutputTokenCount", |counts| {
        &mut counts.accepted_prediction
    }),
    ("rejectedPredictionOutputTokenCount", |counts| {
        &mut counts.rejected_prediction
    }),
];

const FOREIGN: usize = 3;

type List = (
    &'static str,
    fn(&mut TokenCounts) -> &mut Option<MediumCounts>,
);

const LISTS: [List; 4] = [
    ("promptTokensDetails", |counts| &mut counts.input_by_medium),
    ("cacheTokensDetails", |counts| {
        &mut counts.cache_read_by_medium
    }),
    ("toolUsePromptTokensDetails", |counts| {
        &mut counts.tool_prompt_by_medium
    }),
    ("candidatesTokensDetails", |counts| {
        &mut counts.output_by_medium
    }),
];

type MediumCount = (&'static str, fn(&mut MediumCounts) -> &mut Option<u64>);

const MEDIA: [MediumCount; 5] = [
    ("TEXT", |counts| &mut counts.text),
    ("IMAGE", |counts| &mut counts.image),
    ("AUDIO", |counts| &mut counts.audio),
    ("VIDEO", |counts| &mut counts.video),
    ("DOCUMENT", |counts| &mut counts.document),
];

pub(super) fn read(value: Value) -> Parsed<Usage> {
    let Value::Object(object) = value else {
        return Err(value);
    };
    let mut reader = Reader::new(object);
    let mut counts = TokenCounts::default();
    for (name, field) in COUNTS {
        *field(&mut counts) = reader.take(&reader.name(name), count);
    }
    for (name, field) in LISTS {
        *field(&mut counts) = read_list(&reader.name(name), &mut reader);
    }
    counts.input = joined(counts.input, counts.tool_prompt);
    counts.output = joined(counts.output, counts.reasoning);
    let sum = joined(counts.input, counts.output);
    let total = reader.take(&reader.name(TOTAL), |value| match value.as_u64() {
        Some(total) if Some(total) == sum => Ok(total),
        _ => Err(value),
    });
    // The provider leaves out a zero, for example after it refused the prompt.
    counts.output = counts.output.or(total.map(|_| 0));
    let tier = reader.take_spelled(&reader.name("serviceTier"), |value| {
        token(value).map(|(name, spelling)| (Tier::read(ORIGIN, &name), spelling))
    });
    Ok(Usage {
        counts,
        service: Service {
            tier,
            ..Service::default()
        },
        native: Some(Native::new(ORIGIN, reader.finish())),
        ..Usage::default()
    })
}

fn joined(count: Option<u64>, part: Option<u64>) -> Option<u64> {
    match (count, part) {
        (Some(count), Some(part)) => Some(count.saturating_add(part)),
        (count, part) => count.or(part),
    }
}

/// Reads a list in which every modality is known and has a count.
fn read_list(name: &str, reader: &mut Reader) -> Option<MediumCounts> {
    let known = |entry: &Value| {
        let name = entry.get("modality").and_then(Value::as_str);
        name.and_then(|name| MEDIA.iter().find(|(known, _)| *known == name))
            .copied()
    };
    let list = reader.peek(name)?.as_array()?;
    let readable = |entry: &Value| {
        let tokens = ["tokenCount", "token_count"]
            .iter()
            .find_map(|name| entry.get(name));
        known(entry).is_some() && tokens.is_some_and(Value::is_u64)
    };
    if list.is_empty() || !list.iter().all(readable) {
        return None;
    }
    let mut counts = MediumCounts::default();
    reader.list(name, |entry| {
        let field = known(&entry);
        let Value::Object(object) = entry else {
            return Err(entry);
        };
        let mut entry = Reader::new(object);
        let read = entry.take(&entry.name("tokenCount"), count);
        if let Some((_, field)) = field {
            *field(&mut counts) = read;
        }
        let _ = entry.take_spelled("modality", token);
        Ok(((), Slot::Object(entry.finish())))
    });
    Some(counts)
}

/// Writes the counts that were reported. A zero of another protocol is left out.
pub(super) fn write(usage: Usage) -> Object {
    let Usage {
        mut counts,
        // Billing reads these, and the protocol has no list of model runs or tool prices.
        iterations: _,
        tools: _,
        service,
        native,
    } = usage;
    let layout = native.and_then(|native| native.into_layout(ORIGIN));
    let native = layout.is_some();
    let layout = layout.unwrap_or_default();
    let total = joined(counts.input, counts.output);
    let apart = |total: Option<u64>, part: Option<u64>| {
        total.map(|total| total.saturating_sub(part.unwrap_or(0)))
    };
    counts.input = apart(counts.input, counts.tool_prompt);
    counts.output = apart(counts.output, counts.reasoning);
    if !native {
        complete(counts.input, &mut counts.input_by_medium);
        complete(counts.output, &mut counts.output_by_medium);
    }

    let mut object = Map::new();
    for (index, (name, field)) in COUNTS.into_iter().enumerate() {
        let had = layout.is_typed(&layout.name(name));
        let known = index < COUNTS.len() - FOREIGN;
        let main = !native && matches!(name, PROMPT | ANSWER);
        let value = field(&mut counts).filter(|value| had || main || (known && *value > 0));
        object.put_some(name, value);
    }
    for (name, field) in LISTS {
        if let Some(media) = field(&mut counts).take() {
            let list = write_list(media, &layout, &layout.name(name));
            if !list.is_empty() {
                object.put(name, list);
            }
        }
    }
    if !native || layout.is_typed(&layout.name(TOTAL)) {
        object.put_some(TOTAL, total);
    }
    let Service {
        tier,
        speed: _,
        region: _,
    } = service;
    if let Some(tier) = tier {
        let key = layout.name("serviceTier");
        let token = layout.token(&key, |name| Tier::read(ORIGIN, name) == tier);
        object.put_some("serviceTier", token.or_else(|| tier.reported(ORIGIN)));
    }
    fill(layout, object)
}

/// The entries of a list add up to its count. Other protocols may only name the media that are not
/// text.
fn complete(total: Option<u64>, media: &mut Option<MediumCounts>) {
    let (Some(total), Some(media)) = (total, media) else {
        return;
    };
    if media.text.is_none() {
        let named = MEDIA.iter().filter_map(|(_, field)| *field(media));
        media.text = total.checked_sub(named.sum());
    }
}

/// Writes the entries in the order of the client's list, then those that it did not have.
fn write_list(mut media: MediumCounts, layout: &Layout, name: &str) -> Vec<Value> {
    let order: &[Slot] = match layout.get(name) {
        Some(Slot::List(slots)) => slots,
        _ => &[],
    };
    let native = |slot: &Slot| match slot {
        Slot::Object(entry) => match entry.get("modality") {
            Some(Slot::Typed(Spelling::Token(name))) => {
                MEDIA.iter().find(|(known, _)| known == name).copied()
            }
            _ => None,
        },
        _ => None,
    };
    let listed = order.iter().filter_map(native).map(|entry| (entry, true));
    let mut written = Vec::new();
    for ((name, field), listed) in listed.chain(MEDIA.map(|entry| (entry, false))) {
        // Other protocols report a zero for every medium they know.
        if let Some(count) = field(&mut media).take().filter(|n| *n > 0 || listed) {
            let mut entry = Map::new();
            entry.put("modality", name);
            entry.put("tokenCount", count);
            written.push(Value::Object(entry));
        }
    }
    written
}
