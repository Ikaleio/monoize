//! What a candidate says about its text: citations with byte ranges, and token scores.

use super::names::{ProtoNames, fill};
use super::{ORIGIN, grounding};
use crate::urp::{
    Citation, CitationSource, Layout, Losses, Native, Owner, Reader, Slot, Span, Spelling, Text,
    TokenLogprob, TokenScore,
    codec::value::{Object, Put, filled, is_filled, string},
};
use serde_json::{Map, Number, Value, json};

/// The texts of an answer, for offsets that point into it.
#[derive(Debug, Default)]
pub(super) struct Answer<'a> {
    /// Every text node so far, by its index.
    pub texts: Vec<(u32, &'a Text)>,
    pub parts: Vec<Place>,
    /// The parts are those of a stream frame, and not of the whole answer.
    pub framed: bool,
}

/// Where a part of this frame went.
#[derive(Debug, Clone, Copy)]
pub(super) struct Place {
    pub part: usize,
    pub node: u32,
    /// Bytes of the node in front of the part, and of the part.
    pub base: usize,
    pub length: usize,
}

impl<'a> Answer<'a> {
    fn text(&self, node: u32) -> Option<&'a Text> {
        let mut texts = self.texts.iter();
        texts.find_map(|(index, text)| (*index == node).then_some(*text))
    }

    /// Whether an earlier frame brought the same citation.
    pub fn knows(&self, node: u32, citation: &Citation) -> bool {
        self.text(node).is_some_and(|text| {
            let mut known = text.citations.iter();
            known.any(|known| (&known.source, known.answer) == (&citation.source, citation.answer))
        })
    }

    /// The text that holds a part, and where the part starts in it.
    pub fn part(&self, part: usize) -> Option<(u32, &'a str, usize)> {
        let place = self.parts.iter().find(|place| place.part == part)?;
        Some((place.node, &self.text(place.node)?.text, place.base))
    }
}

/// The Unicode scalar offset of a byte offset.
pub(super) fn chars_of(text: &str, bytes: usize) -> u64 {
    text[..bytes].chars().count() as u64
}

pub(super) fn bytes_of(text: &str, chars: u64) -> Option<usize> {
    let ends = std::iter::once(text.len());
    let mut offsets = text.char_indices().map(|(at, _)| at).chain(ends);
    offsets.nth(usize::try_from(chars).ok()?)
}

/// Reads everything that a candidate says about its text, by node.
pub(super) fn read_citations(
    candidate: &mut Reader,
    answer: &Answer<'_>,
    chunks: &mut Vec<Value>,
    search: &mut Option<crate::urp::Node>,
) -> Vec<(u32, Citation)> {
    let mut found = grounding::read(candidate, answer, chunks, search);
    candidate.group(&candidate.name("citationMetadata"), |metadata| {
        metadata.list(&metadata.name("citationSources"), |source| {
            let (node, citation) = read_source(source, answer)?;
            found.push((node, citation));
            Ok(((), Slot::Typed(Spelling::Plain)))
        });
    });
    found
}

/// A source without a range is about the whole answer. One whose range is not inside of a single
/// text stays in the layout.
fn read_source(source: Value, answer: &Answer<'_>) -> Result<(u32, Citation), Value> {
    let offset = |camel: &str, snake: &str| {
        let value = source.get(camel).or_else(|| source.get(snake))?;
        usize::try_from(value.as_u64()?).ok()
    };
    let start = offset("startIndex", "start_index").unwrap_or(0);
    let place = match offset("endIndex", "end_index") {
        Some(end) => span_of(start, end, answer).map(|(node, span)| (node, Some(span))),
        None => answer.texts.first().map(|(node, _)| (*node, None)),
    };
    let (Some((node, span)), true) = (place, is_filled(source.get("uri"))) else {
        return Err(source);
    };
    let Value::Object(object) = source else {
        return Err(source);
    };
    let mut reader = Reader::new(object);
    if span.is_some() {
        for name in ["startIndex", "endIndex"] {
            let _ = reader.take(&reader.name(name), |_| Ok(()));
        }
    }
    let source = CitationSource::Url {
        url: reader.take("uri", filled).unwrap_or_default(),
        title: reader.take("title", string),
    };
    let citation = Citation {
        source,
        answer: span,
        cited_text: None,
        native: Some(Native::new(ORIGIN, reader.finish())),
    };
    Ok((node, citation))
}

/// Finds a byte range of the whole answer in the text of one node.
fn span_of(start: usize, end: usize, answer: &Answer<'_>) -> Option<(u32, Span)> {
    let mut offset = 0;
    for (node, text) in &answer.texts {
        let text = text.text.as_str();
        if let Some(from) = start.checked_sub(offset)
            && end <= offset + text.len()
            && text.get(from..end.checked_sub(offset)?).is_some()
        {
            let span = Span {
                start: chars_of(text, from),
                end: chars_of(text, end - offset),
            };
            return Some((*node, span));
        }
        offset += text.len();
    }
    None
}

/// A citation on its way out.
#[derive(Debug)]
pub(super) struct Cited<'a> {
    pub citation: Citation,
    pub node: u32,
    pub text: &'a str,
    /// Position of the text among the parts of its message. `None` leaves the one that arrived.
    pub part: Option<usize>,
    /// Bytes of answer text in front of the node.
    pub before: usize,
}

/// Writes citations into a candidate. `layout` is how that one arrived.
pub(super) fn write_citations(
    cited: Vec<Cited<'_>>,
    searches: super::search::Searches,
    layout: Option<&Layout>,
    chunks: &mut Vec<Value>,
    candidate: &mut Object,
    losses: &mut Losses,
) {
    let (supports, sources): (Vec<_>, Vec<_>) = cited
        .into_iter()
        .partition(|cited| grounding::is_support(&cited.citation));
    let nested = |name: &'static str| layout.and_then(|layout| layout.nested(&layout.name(name)));
    let metadata = nested("groundingMetadata");
    if !supports.is_empty() || metadata.is_some() || !searches.is_empty() {
        let written = grounding::write(supports, metadata, chunks, searches);
        candidate.put("groundingMetadata", written);
    }
    let mut written = Vec::with_capacity(sources.len());
    for source in sources {
        match write_source(source) {
            Some(source) if written.contains(&source) => {}
            Some(source) => written.push(source),
            None => losses.add(Owner::Node, None, "citations"),
        }
    }
    if !written.is_empty() {
        candidate.put("citationMetadata", json!({"citationSources": written}));
    }
}

fn write_source(cited: Cited<'_>) -> Option<Value> {
    let Citation {
        source,
        answer,
        // The protocol has no member for the words of the source.
        cited_text: _,
        native,
    } = cited.citation;
    let CitationSource::Url { url, title } = source else {
        return None;
    };
    let layout = native.and_then(|native| native.into_layout(ORIGIN));
    let native = layout.is_some();
    let layout = layout.unwrap_or_default();
    let mut object = Map::new();
    if let Some(span) = answer {
        let start = cited.before + bytes_of(cited.text, span.start)?;
        if start > 0 || !native || layout.is_typed(&layout.name("startIndex")) {
            object.put("startIndex", start);
        }
        object.put("endIndex", cited.before + bytes_of(cited.text, span.end)?);
    }
    object.put("uri", url);
    object.put_some("title", title);
    Some(Value::Object(fill(layout, object)))
}

/// Reads token scores that spell the text parts of this frame, by node. Scores that the typed form
/// cannot repeat exactly stay in the layout.
pub(super) fn read_logprobs(
    candidate: &mut Reader,
    answer: &Answer<'_>,
) -> Vec<(u32, Vec<TokenLogprob>)> {
    let read = candidate.group(&candidate.name("logprobsResult"), |result| {
        let chosen = result.name("chosenCandidates");
        let top = result.name("topCandidates");
        let scores = scores(result.peek(&chosen)?, result.peek(&top))?;
        let nodes = split_scores(scores, answer)?;
        for name in [chosen, top] {
            let _ = result.take(&name, |_| Ok(()));
        }
        Some(nodes)
    });
    read.flatten().unwrap_or_default()
}

fn score(value: &Value) -> Option<TokenScore> {
    let Value::Number(logprob) = value.get("logProbability")? else {
        return None;
    };
    let score = TokenScore {
        token: value.get("token")?.as_str()?.to_owned(),
        token_id: value.get("tokenId").and_then(Value::as_u64),
        bytes: None,
        logprob: logprob.clone(),
    };
    (write_score(&score) == *value).then_some(score)
}

fn scores(chosen: &Value, top: Option<&Value>) -> Option<Vec<TokenLogprob>> {
    let chosen = chosen.as_array()?;
    let top = match top {
        Some(top) => Some(top.as_array().filter(|top| top.len() == chosen.len())?),
        None => None,
    };
    let read = |(at, value): (usize, &Value)| {
        let others = match top {
            Some(top) => top[at].get("candidates")?.as_array()?.as_slice(),
            None => &[],
        };
        Some(TokenLogprob {
            chosen: score(value)?,
            top: others.iter().map(score).collect::<Option<_>>()?,
        })
    };
    chosen.iter().enumerate().map(read).collect()
}

fn split_scores(
    scores: Vec<TokenLogprob>,
    answer: &Answer<'_>,
) -> Option<Vec<(u32, Vec<TokenLogprob>)>> {
    let mut scores = scores.into_iter().peekable();
    let mut split = Vec::new();
    for place in &answer.parts {
        let text = answer.text(place.node)?.text.get(place.base..)?;
        let mut rest = text.get(..place.length)?;
        let mut own = Vec::new();
        while !rest.is_empty() {
            let next = scores.next()?;
            rest = rest.strip_prefix(next.chosen.token.as_str())?;
            own.push(next);
        }
        if !own.is_empty() {
            split.push((place.node, own));
        }
    }
    scores.peek().is_none().then_some(split)
}

fn write_score(score: &TokenScore) -> Value {
    let TokenScore {
        token,
        token_id,
        // Another protocol sends the bytes of a token that is only a part of a letter. The protocol
        // has no member for them.
        bytes: _,
        logprob,
    } = score;
    let mut object = Map::new();
    object.put("token", token.as_str());
    object.put_some("tokenId", *token_id);
    object.put("logProbability", Value::Number(logprob.clone()));
    Value::Object(object)
}

/// Writes the scores into a candidate. `layout` is how that one arrived.
pub(super) fn write_logprobs(
    logprobs: &[TokenLogprob],
    layout: Option<&Layout>,
    candidate: &mut Object,
) {
    if logprobs.is_empty() {
        return;
    }
    let native = layout.and_then(|layout| layout.nested(&layout.name("logprobsResult")));
    let chosen = logprobs.iter().map(|score| write_score(&score.chosen));
    let mut result = Map::new();
    result.put("chosenCandidates", chosen.collect::<Vec<_>>());
    let listed = native.is_some_and(|native| native.is_typed(&native.name("topCandidates")));
    if listed || logprobs.iter().any(|score| !score.top.is_empty()) {
        let top = logprobs.iter().map(|score| {
            let others = score.top.iter().map(write_score);
            json!({"candidates": others.collect::<Vec<_>>()})
        });
        result.put("topCandidates", top.collect::<Vec<_>>());
    }
    if native.is_none() {
        let scores = logprobs
            .iter()
            .filter_map(|score| score.chosen.logprob.as_f64());
        let sum: f64 = scores.sum();
        let number = |value: f64| Number::from_f64(value).map(Value::Number);
        result.put_some("logProbabilitySum", number(sum));
        candidate.put_some("avgLogprobs", number(sum / logprobs.len() as f64));
    }
    candidate.put("logprobsResult", result);
}
