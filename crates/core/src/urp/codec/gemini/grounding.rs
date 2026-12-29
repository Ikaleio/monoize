//! Grounding metadata as citations.
//!
//! The provider lists its sources once, as chunks. A support links a range of the answer to some of
//! them by their index. A citation holds one such link. Its layout is an object of this module: the
//! chunk, the support without its lists, and the numbers that put both back into their place.
//!
//! A stream counts chunks across its frames, and ranges from the start of a part or of the whole
//! text.

use super::ORIGIN;
use super::annotations::{Answer, Cited, bytes_of, chars_of};
use super::names::{ProtoNames, fill, snake_case};
use super::search::{self, Searches};
use crate::urp::{
    Citation, CitationSource, Layout, Native, Node, Protocol, Reader, Slot, Span, Spelling,
    codec::value::{Object, Put, filled, is_filled, string},
};
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;

/// The kinds of a chunk, and the member with its address.
const KINDS: [(&str, &str); 4] = [
    ("web", "uri"),
    ("retrievedContext", "uri"),
    ("maps", "uri"),
    ("image", "sourceUri"),
];

/// Reads the supports that point into the answer. `chunks` holds those of earlier frames, and gets
/// the new ones. Uncited web results belong to the search that returned them.
pub(super) fn read(
    candidate: &mut Reader,
    answer: &Answer<'_>,
    chunks: &mut Vec<Value>,
    call: &mut Option<Node>,
) -> Vec<(u32, Citation)> {
    let mut found = Vec::new();
    candidate.group(&candidate.name("groundingMetadata"), |metadata| {
        let own = metadata.name("groundingChunks");
        let mut index = chunks.len();
        let mut search = search::read(metadata);
        if let Some(Value::Array(list)) = metadata.peek(&own) {
            chunks.extend(list.iter().cloned());
        }
        let mut cited = BTreeSet::new();
        let mut place = 0;
        metadata.list(&metadata.name("groundingSupports"), |support| {
            place += 1;
            let links = read_support(&support, place, answer, chunks);
            let new = |links: &Vec<(usize, u32, Citation)>| {
                let mut links = links.iter();
                links.any(|(_, node, citation)| !answer.knows(*node, citation))
            };
            let Some(links) = links.filter(new) else {
                return Err(support);
            };
            for (chunk, node, citation) in links {
                cited.insert(chunk);
                found.push((node, citation));
            }
            Ok(((), Slot::Typed(Spelling::Plain)))
        });
        metadata.list(&own, |chunk| {
            index += 1;
            if let Some(search) = &mut search
                && let Some(source) = search::source(&chunk, index - 1)
            {
                search.sources.push(source);
                return Ok(((), Slot::Typed(Spelling::Plain)));
            }
            match cited.contains(&(index - 1)) {
                true => Ok(((), Slot::Typed(Spelling::Plain))),
                false => Err(chunk),
            }
        });
        *call = search.map(search::node);
    });
    found
}

fn member<'a>(object: &'a Value, name: &str) -> Option<&'a Value> {
    object
        .get(name)
        .or_else(|| object.get(snake_case(name).as_ref()))
}

fn number(object: &Value, name: &str) -> Option<usize> {
    usize::try_from(member(object, name)?.as_u64()?).ok()
}

/// One citation for each chunk of a support, with the index of the chunk and the node. `None` when
/// a citation cannot hold the support.
fn read_support(
    support: &Value,
    place: usize,
    answer: &Answer<'_>,
    chunks: &[Value],
) -> Option<Vec<(usize, u32, Citation)>> {
    let segment = member(support, "segment")?;
    let range = locate(segment, answer)?;
    let indices = member(support, "groundingChunkIndices")?.as_array()?;
    let scores = member(support, "confidenceScores").and_then(Value::as_array);
    if indices.is_empty() || scores.is_some_and(|scores| scores.len() != indices.len()) {
        return None;
    }
    let read = |(order, index): (usize, &Value)| {
        let index = usize::try_from(index.as_u64()?).ok()?;
        let chunk = chunks.get(index)?;
        let mut link = Map::new();
        link.put("chunk", chunk.clone());
        link.put("support", support.clone());
        link.put("index", index);
        link.put("place", place);
        link.put_some("score", scores.map(|scores| scores[order].clone()));
        link.put_some("shift", (range.shift != 0).then_some(range.shift));
        let citation = read_link(link, &range, answer.framed)?;
        Some((index, range.node, citation))
    };
    indices.iter().enumerate().map(read).collect()
}

/// A range of the text of a node.
struct Range<'a> {
    node: u32,
    part: usize,
    text: &'a str,
    start: usize,
    end: usize,
    /// Position in the text of the node, less the one that the provider wrote.
    shift: i64,
}

/// Finds the words that a segment means. The provider does not document where the offsets of a
/// stream start, and it leaves out the part when a thought stands in front. The words decide.
fn locate<'a>(segment: &Value, answer: &'a Answer<'_>) -> Option<Range<'a>> {
    let part = number(segment, "partIndex").unwrap_or(0);
    let start = number(segment, "startIndex").unwrap_or(0);
    let length = number(segment, "endIndex")?.checked_sub(start)?;
    let words = member(segment, "text").and_then(Value::as_str);
    let words = words.filter(|words| !words.is_empty());
    if words.is_some_and(|words| words.len() != length) {
        return None;
    }
    let range = |node: u32, text: &'a str, at: usize| {
        let found = text.get(at..at.checked_add(length)?)?;
        words.is_none_or(|words| words == found).then_some(Range {
            node,
            part,
            text,
            start: at,
            end: at + length,
            shift: at as i64 - start as i64,
        })
    };
    let named = answer.part(part);
    let named = named.and_then(|(node, text, base)| {
        range(node, text, start + base).or_else(|| range(node, text, start))
    });
    named.or_else(|| {
        let mut texts = answer.texts.iter().rev();
        texts.find_map(|(node, text)| range(*node, &text.text, text.text.find(words?)?))
    })
}

fn read_link(link: Object, range: &Range<'_>, framed: bool) -> Option<Citation> {
    let chunk = link.get("chunk")?;
    let (kind, address) = KINDS
        .into_iter()
        .find(|(kind, _)| member(chunk, kind).is_some())?;
    if !is_filled(member(member(chunk, kind)?, address)) {
        return None;
    }
    let mut link = Reader::new(link);
    let source = link.object("chunk", |chunk| {
        chunk.object(&chunk.name(kind), |source| CitationSource::Url {
            url: source
                .take(&source.name(address), filled)
                .unwrap_or_default(),
            title: source.take("title", string),
        })
    });
    link.object("support", |support| {
        support.object(&support.name("segment"), |segment| {
            for name in ["startIndex", "endIndex", "text"] {
                let _ = segment.take(&segment.name(name), |_| Ok(()));
            }
            let _ = segment.take(&segment.name("partIndex"), |value| {
                match !framed && value.as_u64() == Some(range.part as u64) {
                    true => Ok(()),
                    false => Err(value),
                }
            });
        });
        for name in ["groundingChunkIndices", "confidenceScores"] {
            let _ = support.take(&support.name(name), |_| Ok(()));
        }
    });
    Some(Citation {
        source: source.flatten()?,
        answer: Some(Span {
            start: chars_of(range.text, range.start),
            end: chars_of(range.text, range.end),
        }),
        cited_text: None,
        native: Some(Native::new(ORIGIN, link.finish())),
    })
}

/// Google distinguishes search results from attributions such as a license on generated code.
/// Messages has web_search_result_location; the two OpenAI APIs use url_citation.
pub(super) fn is_support(citation: &Citation) -> bool {
    let Some(native) = &citation.native else {
        return false;
    };
    match native.origin() {
        Protocol::Messages | Protocol::ChatCompletion | Protocol::Responses => {
            matches!(citation.source, CitationSource::Url { .. })
        }
        ORIGIN => native
            .layout(ORIGIN)
            .is_some_and(|layout| layout.nested("support").is_some()),
        _ => false,
    }
}

/// Some web sources come without a position in the answer.
struct Link {
    chunk: (Option<usize>, Value),
    support: Option<Support>,
}

/// A support under construction.
struct Support {
    place: Option<u64>,
    node: u32,
    span: Span,
    object: Object,
    /// The number and the value of each chunk that it cites.
    chunks: Vec<(Option<usize>, Value)>,
    scores: Vec<Value>,
}

/// Writes the metadata of one candidate object. `layout` is how it arrived, and `known` holds the
/// chunks that the client already has.
pub(super) fn write(
    cited: Vec<Cited<'_>>,
    layout: Option<&Layout>,
    known: &mut Vec<Value>,
    searches: Searches,
) -> Object {
    let mut supports: Vec<Support> = Vec::new();
    let mut fresh = Vec::with_capacity(searches.chunks.len());
    for chunk in searches.chunks {
        if missing(known, &mut fresh, &chunk) {
            fresh.push(chunk);
        }
    }
    for cited in cited {
        let Some(Link { chunk, support }) = write_link(cited) else {
            continue;
        };
        if missing(known, &mut fresh, &chunk) {
            if support.is_none() {
                fresh.push(chunk);
                continue;
            }
            fresh.push(chunk.clone());
        }
        let Some(mut link) = support else { continue };
        let same = supports.last_mut().filter(|last| {
            (last.place, last.node, last.span) == (link.place, link.node, link.span)
        });
        match same {
            Some(support) => {
                support.chunks.push(chunk);
                support.scores.extend(link.scores);
            }
            None => {
                link.chunks.push(chunk);
                supports.push(link);
            }
        }
    }
    supports.sort_by_key(|support| support.place);
    fresh.sort_by_key(|(index, _)| *index);

    // The list keeps the chunks that nobody cites, and they count too.
    let slots = layout.and_then(|layout| layout.get(&layout.name("groundingChunks")));
    let mut typed = Vec::with_capacity(fresh.len());
    let mut fresh = fresh.into_iter().map(|(_, chunk)| chunk);
    if let Some(Slot::List(slots)) = slots {
        for slot in slots {
            match slot {
                Slot::Raw(chunk) => known.push(chunk.clone()),
                _ => typed.extend(fresh.next().inspect(|chunk| known.push(chunk.clone()))),
            }
        }
    }
    typed.extend(fresh.inspect(|chunk| known.push(chunk.clone())));

    let mut metadata = Map::new();
    if !searches.queries.is_empty() {
        metadata.put("webSearchQueries", searches.queries);
    }
    if !typed.is_empty() {
        metadata.put("groundingChunks", typed);
    }
    if !supports.is_empty() {
        let supports = supports.into_iter().map(|support| {
            let Support {
                mut object,
                chunks,
                scores,
                ..
            } = support;
            let indices = chunks
                .iter()
                .filter_map(|(index, chunk)| find(known, *index, chunk));
            object.put("groundingChunkIndices", indices.collect::<Vec<_>>());
            if scores.len() == chunks.len() {
                object.put("confidenceScores", scores);
            }
            Value::Object(object)
        });
        metadata.put("groundingSupports", supports.collect::<Vec<_>>());
    }
    metadata
}

/// Only translated web chunks (no native index) identify a source by URI. Native positions
/// can distinguish otherwise identical chunks, and each support must keep its original index.
fn same_uri(left: &Value, right: &Value) -> bool {
    left.pointer("/web/uri")
        .is_some_and(|uri| Some(uri) == right.pointer("/web/uri"))
}

fn missing(
    known: &[Value],
    fresh: &mut [(Option<usize>, Value)],
    chunk: &(Option<usize>, Value),
) -> bool {
    if find(known, chunk.0, &chunk.1).is_some() {
        return false;
    }
    if chunk.0.is_some() {
        return !fresh.contains(chunk);
    }
    let Some((_, held)) = fresh
        .iter_mut()
        .find(|(index, value)| index.is_none() && same_uri(value, &chunk.1))
    else {
        return true;
    };
    if held.pointer("/web/title").is_none()
        && let Some(title) = chunk.1.pointer("/web/title")
    {
        held["web"]["title"] = title.clone();
    }
    false
}

/// The number of a chunk that the client has.
fn find(known: &[Value], index: Option<usize>, chunk: &Value) -> Option<usize> {
    let same = |index: &usize| known.get(*index) == Some(chunk);
    let named = index.filter(same);
    named.or_else(|| {
        known
            .iter()
            .position(|known| known == chunk || (index.is_none() && same_uri(known, chunk)))
    })
}

/// One chunk and its support. `None` for a native link that lost its range, for example because a
/// transform changed the words.
fn write_link(cited: Cited<'_>) -> Option<Link> {
    let Cited {
        citation,
        node,
        text,
        part,
        before: _,
    } = cited;
    let Citation {
        source,
        answer,
        cited_text: _,
        native,
    } = citation;
    let CitationSource::Url { url, title } = source else {
        return None;
    };
    let Some(layout) = native.and_then(|native| native.into_layout(ORIGIN)) else {
        let mut web = Map::new();
        web.put("uri", url);
        web.put_some("title", title);
        return Some(Link {
            chunk: (None, json!({"web": web})),
            support: answer.and_then(|span| web_support(node, part, text, span)),
        });
    };
    let span = answer?;
    let raw = |name: &str| match layout.get(name) {
        Some(Slot::Raw(value)) => Some(value.clone()),
        _ => None,
    };
    let place = raw("place").and_then(|place| place.as_u64());
    let index = number(&json!({"index": raw("index")}), "index");
    let scores = raw("score").into_iter().collect();
    let shift = raw("shift").and_then(|shift| shift.as_i64()).unwrap_or(0);

    let chunk = layout.nested("chunk")?;
    let (kind, address) = KINDS
        .into_iter()
        .find(|(kind, _)| chunk.has(&chunk.name(kind)))?;
    let mut source = Map::new();
    source.put(address, url);
    source.put_some("title", title);

    let segment = layout.nested("support")?;
    let segment = segment.nested(&segment.name("segment"))?;
    let typed = |name: &'static str| segment.is_typed(&segment.name(name));
    let start = bytes_of(text, span.start)?;
    let end = bytes_of(text, span.end)?;
    let words = text.get(start..end)?;
    let native = |at: usize| (at as i64 - shift).max(0);
    let mut range = Map::new();
    if let Some(part) = part
        && (part > 0 || segment.has(&segment.name("partIndex")))
    {
        range.put("partIndex", part);
    }
    if native(start) > 0 || typed("startIndex") {
        range.put("startIndex", native(start));
    }
    range.put("endIndex", native(end));
    if typed("text") {
        range.put("text", words);
    }
    let mut link = fill(
        layout,
        Map::from_iter([
            ("chunk".to_owned(), json!({kind: source})),
            ("support".to_owned(), json!({"segment": range})),
        ]),
    );
    let chunk = link.shift_remove("chunk")?;
    let Some(Value::Object(object)) = link.shift_remove("support") else {
        return None;
    };
    Some(Link {
        chunk: (index, chunk),
        support: Some(Support {
            place,
            node,
            span,
            object,
            chunks: Vec::new(),
            scores,
        }),
    })
}

fn web_support(node: u32, part: Option<usize>, text: &str, span: Span) -> Option<Support> {
    if span.start >= span.end {
        return None;
    }
    let start = bytes_of(text, span.start)?;
    let end = bytes_of(text, span.end)?;
    let mut segment = Map::new();
    segment.put_some("partIndex", part);
    segment.put("startIndex", start);
    segment.put("endIndex", end);
    segment.put("text", &text[start..end]);
    let mut object = Map::new();
    object.put("segment", segment);
    Some(Support {
        place: None,
        node,
        span,
        object,
        chunks: Vec::new(),
        scores: Vec::new(),
    })
}
