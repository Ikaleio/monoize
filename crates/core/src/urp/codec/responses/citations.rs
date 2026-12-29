//! The annotations of a text part.

use super::{ORIGIN, is_list, type_of, typed};
use crate::urp::{
    Citation, CitationSource, Losses, Native, Owner, Reader, Slot, Span, Spelling,
    codec::value::{Parsed, Put, filled, is_filled, string, token, unsigned},
};
use serde_json::Value;

const FILES: [&str; 3] = ["file_citation", "container_file_citation", "file_path"];

/// Reads the annotations of a part that has the text `text`.
pub(super) fn list(reader: &mut Reader, text: &str) -> Vec<Citation> {
    if !is_list(reader.peek("annotations")) {
        return Vec::new();
    }
    let length = text.chars().count() as u64;
    reader
        .list("annotations", |value| {
            read(value, length).map(|citation| (citation, Slot::Typed(Spelling::Plain)))
        })
        .unwrap_or_default()
}

/// Reads one annotation. A range that ends after `length` stays in the layout.
pub(super) fn read(value: Value, length: u64) -> Parsed<Citation> {
    let Value::Object(object) = value else {
        return Err(value);
    };
    let kind = type_of(&object);
    let web = kind == "url_citation" && is_filled(object.get("url"));
    let file = FILES.contains(&kind) && is_filled(object.get("file_id"));
    if !web && !file {
        return Ok(Citation {
            source: CitationSource::Opaque {
                origin: ORIGIN,
                body: Value::Object(object),
            },
            answer: None,
            cited_text: None,
            native: None,
        });
    }
    let mut reader = Reader::new(object);
    let _ = reader.take_spelled("type", token);
    let answer = answer(&mut reader, length);
    let source = if web {
        CitationSource::Url {
            url: reader.take("url", filled).unwrap_or_default(),
            title: reader.take("title", string),
        }
    } else {
        CitationSource::File {
            file_id: reader.take("file_id", filled).unwrap_or_default(),
            filename: reader.take("filename", string),
            container_id: reader.take("container_id", filled),
        }
    };
    Ok(Citation {
        source,
        answer,
        cited_text: None,
        native: Some(Native::new(ORIGIN, reader.finish())),
    })
}

fn answer(reader: &mut Reader, length: u64) -> Option<Span> {
    let start = reader.peek("start_index")?.as_u64()?;
    let end = reader.peek("end_index")?.as_u64()?;
    if start > end || end > length {
        return None;
    }
    Some(Span {
        start: reader.take("start_index", unsigned)?,
        end: reader.take("end_index", unsigned)?,
    })
}

pub(super) fn write_all(citations: Vec<Citation>, losses: &mut Losses) -> Vec<Value> {
    let mut written = Vec::with_capacity(citations.len());
    for citation in citations {
        match write(citation) {
            Some(citation) => written.push(citation),
            None => losses.add(Owner::Node, None, "citations"),
        }
    }
    written
}

/// `None` for a citation that the protocol has no form for.
fn write(citation: Citation) -> Option<Value> {
    let Citation {
        source,
        answer,
        // The protocol points at the answer only.
        cited_text: _,
        native,
    } = citation;
    let layout = native.and_then(|native| native.into_layout(ORIGIN));
    let mut object = match source {
        CitationSource::Opaque { origin, body } => return (origin == ORIGIN).then_some(body),
        CitationSource::Url { url, title } => {
            let mut object = typed("url_citation");
            // A point marks a source for the block without attributing particular words to it.
            if layout.is_none() && answer.is_none() {
                object.put("start_index", 0);
                object.put("end_index", 0);
            }
            object.put("url", url);
            object.put_some("title", title);
            object
        }
        CitationSource::File {
            file_id,
            filename,
            container_id,
        } => {
            let native = layout
                .as_ref()
                .and_then(|layout| layout.token("type", |kind| FILES.contains(&kind)));
            let mut object = typed(match (native, &container_id) {
                (Some(kind), _) => kind,
                (None, Some(_)) => "container_file_citation",
                (None, None) => "file_citation",
            });
            object.put("file_id", file_id);
            object.put_some("filename", filename);
            object.put_some("container_id", container_id);
            object
        }
        CitationSource::Document { .. } => return None,
    };
    if let Some(Span { start, end }) = answer {
        object.put("start_index", start);
        object.put("end_index", end);
    }
    Some(Value::Object(layout.unwrap_or_default().fill(object)))
}
