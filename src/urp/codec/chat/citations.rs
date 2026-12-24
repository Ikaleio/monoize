//! Citations, which stand in the `annotations` of a message and point into its text.

use super::ORIGIN;
use crate::urp::{
    Citation, CitationSource, Native, Reader, Slot, Span, Spelling,
    codec::value::{Object, Put, exactly, filled, is_filled, string, unsigned},
};
use serde_json::{Map, Value};

const URL: &str = "url_citation";

/// Reads the `annotations` of a text with `length` characters. A range outside of it stays in the
/// layout.
pub(super) fn list(reader: &mut Reader, length: u64) -> Vec<Citation> {
    let filled = reader
        .peek("annotations")
        .and_then(Value::as_array)
        .is_some_and(|items| !items.is_empty());
    if !filled {
        return Vec::new();
    }
    reader
        .list("annotations", |value| {
            Ok((read(value, length), Slot::Typed(Spelling::Plain)))
        })
        .unwrap_or_default()
}

/// Drops the ranges outside of a text whose length was not known when the citations came.
pub(super) fn fit(citations: &mut [Citation], length: u64) {
    for citation in citations {
        citation.answer = citation.answer.filter(|span| span.end <= length);
    }
}

fn read(value: Value, length: u64) -> Citation {
    let object = match value {
        Value::Object(object)
            if object.get("type").is_some_and(|kind| kind == URL)
                && object
                    .get(URL)
                    .is_some_and(|inner| is_filled(inner.get("url"))) =>
        {
            object
        }
        body => {
            return Citation {
                source: CitationSource::Opaque {
                    origin: ORIGIN,
                    body,
                },
                answer: None,
                cited_text: None,
                native: None,
            };
        }
    };
    let mut reader = Reader::new(object);
    let _ = reader.take("type", exactly(URL));
    let read = reader.object(URL, |inner| {
        let url = inner.take("url", filled).unwrap_or_default();
        (url, inner.take("title", string), read_span(inner, length))
    });
    let (url, title, answer) = read.unwrap_or_default();
    Citation {
        source: CitationSource::Url { url, title },
        answer,
        cited_text: None,
        native: Some(Native::new(ORIGIN, reader.finish())),
    }
}

fn read_span(reader: &mut Reader, length: u64) -> Option<Span> {
    let end_at = |key: &str| reader.peek(key).and_then(Value::as_u64);
    end_at("start_index")
        .zip(end_at("end_index"))
        .filter(|(start, end)| start <= end && *end <= length)?;
    Some(Span {
        start: reader.take("start_index", unsigned)?,
        end: reader.take("end_index", unsigned)?,
    })
}

/// Writes a citation of a text that stands `offset` characters into the message and has `length` of
/// them. `None` for a source that Chat has no form for.
pub(super) fn write(citation: Citation, offset: u64, length: u64) -> Option<Value> {
    let Citation {
        source,
        answer,
        // Every form of Chat quotes the answer and not the source.
        cited_text: _,
        native,
    } = citation;
    let (url, title) = match source {
        CitationSource::Opaque { origin, body } => return (origin == ORIGIN).then_some(body),
        CitationSource::Url { url, title } => (url, title),
        CitationSource::Document { .. } | CitationSource::File { .. } => return None,
    };
    let layout = native
        .and_then(|native| native.into_layout(ORIGIN))
        .unwrap_or_default();
    let mut inner = Map::new();
    inner.put("url", url);
    inner.put_some("title", title);
    // A citation of another protocol without a range is about the whole text.
    let whole = layout.is_empty().then_some(Span {
        start: 0,
        end: length,
    });
    if let Some(span) = answer.or(whole) {
        inner.put("start_index", span.start + offset);
        inner.put("end_index", span.end + offset);
    }
    let mut object: Object = Map::new();
    object.put("type", URL);
    object.put(URL, inner);
    Some(Value::Object(layout.fill(object)))
}
