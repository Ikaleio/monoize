//! Citations of a text block.

use super::ORIGIN;
use crate::urp::{
    Citation, CitationSource, DocumentUnit, Native, Reader, Span,
    codec::value::{Parsed, Put, exactly, filled, is_filled, string, unsigned},
};
use serde_json::{Map, Value};

/// The native type of a document citation, and the names of its ends.
fn location(unit: DocumentUnit) -> (&'static str, &'static str, &'static str) {
    match unit {
        DocumentUnit::Character => ("char_location", "start_char_index", "end_char_index"),
        DocumentUnit::Page => ("page_location", "start_page_number", "end_page_number"),
        DocumentUnit::Block => (
            "content_block_location",
            "start_block_index",
            "end_block_index",
        ),
    }
}

const WEB: &str = "web_search_result_location";

pub(super) fn read(value: Value) -> Parsed<Citation> {
    let Value::Object(object) = value else {
        return Err(value);
    };
    let kind = object.get("type").and_then(Value::as_str).unwrap_or("");
    let unit = [
        DocumentUnit::Character,
        DocumentUnit::Page,
        DocumentUnit::Block,
    ]
    .into_iter()
    .find(|unit| location(*unit).0 == kind);
    let number = |key: &str| object.get(key).is_some_and(Value::is_u64);
    let readable = match unit {
        Some(unit) => {
            let (_, start, end) = location(unit);
            number(start) && number(end) && number("document_index")
        }
        None => kind == WEB && is_filled(object.get("url")),
    };
    if !readable {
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
    let source = match unit {
        Some(unit) => {
            let (kind, start, end) = location(unit);
            let _ = reader.take("type", exactly(kind));
            CitationSource::Document {
                index: reader.take("document_index", unsigned).unwrap_or(0),
                unit,
                span: Span {
                    start: reader.take(start, unsigned).unwrap_or(0),
                    end: reader.take(end, unsigned).unwrap_or(0),
                },
                title: reader.take("document_title", string),
                file_id: reader.take("file_id", filled),
            }
        }
        None => {
            let _ = reader.take("type", exactly(WEB));
            CitationSource::Url {
                url: reader.take("url", filled).unwrap_or_default(),
                title: reader.take("title", string),
            }
        }
    };
    Ok(Citation {
        source,
        answer: None,
        cited_text: reader.take("cited_text", string),
        native: Some(Native::new(ORIGIN, reader.finish())),
    })
}

/// `None` for a citation that Messages has no form for.
pub(super) fn write(citation: Citation) -> Option<Value> {
    let Citation {
        source,
        answer: _,
        cited_text,
        native,
    } = citation;
    let mut object = Map::new();
    match source {
        CitationSource::Opaque { origin, body } => return (origin == ORIGIN).then_some(body),
        // The web form needs an `encrypted_index` that only its provider can issue.
        CitationSource::Url { url, title } if native.is_some() => {
            object.put("type", WEB);
            object.put("url", url);
            object.put_some("title", title);
        }
        CitationSource::Url { .. } | CitationSource::File { .. } => return None,
        CitationSource::Document {
            index,
            unit,
            span,
            title,
            file_id,
        } => {
            let (kind, start, end) = location(unit);
            object.put("type", kind);
            object.put("document_index", index);
            object.put_some("document_title", title);
            object.put(start, span.start);
            object.put(end, span.end);
            object.put_some("file_id", file_id);
        }
    }
    object.put_some("cited_text", cited_text);
    let layout = native.and_then(|native| native.into_layout(ORIGIN))?;
    Some(Value::Object(layout.fill(object)))
}
