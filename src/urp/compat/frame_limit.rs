//! Spreads the words of a long frame over several, for a client that cannot read long lines.
//!
//! Only what a client adds up piece by piece can be spread. Any other frame stays as long as it is.

use crate::payload;
use crate::upstream::serialized_json_len;
use crate::urp::{Protocol, codec::WireFrame};
use serde_json::{Map, Value, json};

type Object = Map<String, Value>;

/// What a line has before the JSON.
const PREFIX: usize = "data: ".len();

pub struct FrameLimit {
    client: Protocol,
    /// The longest line in bytes.
    limit: usize,
    /// How many frames the client got on top of those that the encoder numbered.
    added: u64,
}

/// A frame in parts.
struct Parts {
    /// Everything but the words and what comes after them.
    head: Value,
    runs: Vec<Run>,
    /// What has to come after the words, such as the finish reason.
    tail: Option<Value>,
}

/// Words that go on from frame to frame.
struct Run {
    words: String,
    /// The score of each token, unless they do not line up with the words.
    scores: Vec<Value>,
    /// A frame that brings more of these words and nothing else.
    more: Value,
    places: Vec<Place>,
}

/// The pointers to one copy of the words, or to their scores.
struct Place {
    head: String,
    more: String,
    is_scores: bool,
}

impl Place {
    fn words(at: &str) -> Self {
        Self {
            head: at.to_owned(),
            more: at.to_owned(),
            is_scores: false,
        }
    }

    fn scores(at: &str) -> Self {
        Self {
            is_scores: true,
            ..Self::words(at)
        }
    }
}

impl FrameLimit {
    pub fn new(client: Protocol, limit: usize) -> Self {
        Self {
            client,
            limit,
            added: 0,
        }
    }

    pub fn apply(&mut self, frame: WireFrame) -> Vec<WireFrame> {
        let WireFrame { name, mut data } = frame;
        advance(&mut data, self.added);
        // Words on disk are out of reach here.
        if PREFIX + serialized_json_len(&data) <= self.limit || payload::contains_large(&data) {
            return vec![WireFrame { name, data }];
        }
        let parts = match self.client {
            Protocol::Responses => responses(&mut data),
            Protocol::ChatCompletion => chat(&mut data),
            Protocol::Messages => messages(&mut data),
            Protocol::Gemini => gemini(&mut data),
            _ => None,
        };
        let Some(parts) = parts else {
            if self.client == Protocol::Responses {
                self.shorten_repeats(&mut data);
            }
            return vec![WireFrame { name, data }];
        };
        let mut frames = self.spread(parts);
        for (more, frame) in (0..).zip(&mut frames) {
            advance(frame, more);
        }
        self.added += frames.len() as u64 - 1;
        let named = |data| WireFrame {
            name: name.clone(),
            data,
        };
        frames.into_iter().map(named).collect()
    }

    fn spread(&self, parts: Parts) -> Vec<Value> {
        let mut frames = Vec::new();
        let mut head = Some(parts.head);
        for run in parts.runs {
            let (mut words, mut scores) = (run.words.as_str(), run.scores.as_slice());
            let copies = run.places.iter().filter(|place| !place.is_scores).count();
            while !words.is_empty() {
                let is_head = head.is_some();
                let mut frame = head.take().unwrap_or_else(|| run.more.clone());
                let room = self.limit.checked_sub(PREFIX + serialized_json_len(&frame));
                let (length, count) = match room {
                    Some(room) => fitting(words, scores, copies, room),
                    // More frames of this length would not help.
                    None => (words.len(), scores.len()),
                };
                let (piece, rest) = words.split_at(length);
                let (piece_scores, rest_scores) = scores.split_at(count);
                for place in &run.places {
                    let at = if is_head { &place.head } else { &place.more };
                    if let Some(slot) = frame.pointer_mut(at) {
                        *slot = match place.is_scores {
                            true => piece_scores.into(),
                            false => piece.into(),
                        };
                    }
                }
                frames.push(frame);
                (words, scores) = (rest, rest_scores);
            }
        }
        frames.extend(parts.tail);
        frames
    }

    /// Empties the long items in a frame that repeats them. The client has their words by then.
    fn shorten_repeats(&self, data: &mut Value) {
        let is_item = data["type"] == "response.output_item.done";
        let items = match is_item {
            true => data.get_mut("item").map(std::slice::from_mut),
            false => data
                .pointer_mut("/response/output")
                .and_then(|output| output.as_array_mut().map(Vec::as_mut_slice)),
        };
        for item in items.unwrap_or_default() {
            if serialized_json_len(item) <= self.limit {
                continue;
            }
            let (lists, member): (&[&str], _) = match item.get("type").and_then(Value::as_str) {
                Some("message") => (&["content"], "text"),
                Some("reasoning") => (&["summary", "content"], "text"),
                Some("function_call") => {
                    item["arguments"] = "".into();
                    continue;
                }
                _ => continue,
            };
            for list in lists {
                let parts = item.get_mut(list).and_then(Value::as_array_mut);
                for words in parts
                    .into_iter()
                    .flatten()
                    .filter_map(|p| p.get_mut(member))
                {
                    *words = "".into();
                }
            }
        }
    }
}

/// How many bytes of the words fit into the room, and how many scores go with them. The first
/// character or token always does, so that every frame brings something.
fn fitting(words: &str, scores: &[Value], copies: usize, room: usize) -> (usize, usize) {
    let mut used = 0;
    if scores.is_empty() {
        for (at, letter) in words.char_indices() {
            used += written_len(letter) * copies;
            if used > room && at > 0 {
                return (at, 0);
            }
        }
        return (words.len(), 0);
    }
    let (mut fits, mut end) = ((0, 0), 0);
    for (score, count) in scores.iter().zip(1..) {
        used += serialized_json_len(score) + ",".len();
        end += token_len(score);
        // A token can end within a character.
        if !words.is_char_boundary(end) {
            continue;
        }
        let new = words[fits.0..end].chars().map(written_len);
        used += new.sum::<usize>() * copies;
        if used > room && fits.1 > 0 {
            return fits;
        }
        fits = (end, count);
    }
    (words.len(), scores.len())
}

/// The bytes of a character in a JSON string.
fn written_len(letter: char) -> usize {
    match letter {
        '"' | '\\' | '\n' | '\r' | '\t' | '\u{8}' | '\u{c}' => 2,
        '\0'..='\u{1f}' => 6,
        _ => letter.len_utf8(),
    }
}

/// The bytes that a token adds to the words.
fn token_len(score: &Value) -> usize {
    let bytes = score.get("bytes").and_then(Value::as_array).map(Vec::len);
    let token = || score.get("token").and_then(Value::as_str).map(str::len);
    bytes.or_else(token).unwrap_or(0)
}

/// Moves the number of a Responses frame.
fn advance(data: &mut Value, by: u64) {
    if by > 0
        && let Some(number) = data.get_mut("sequence_number")
        && let Some(known) = number.as_u64()
    {
        *number = (known + by).into();
    }
}

fn take_words(data: &mut Value, at: &str) -> Option<String> {
    match data.pointer_mut(at)? {
        Value::String(words) if !words.is_empty() => Some(std::mem::take(words)),
        _ => None,
    }
}

/// Takes the scores out if they spell the words. Others stay in the first frame.
fn take_scores(data: &mut Value, at: &str, words: &str) -> Vec<Value> {
    match data.pointer_mut(at) {
        Some(Value::Array(scores))
            if scores.iter().map(token_len).sum::<usize>() == words.len() =>
        {
            std::mem::take(scores)
        }
        _ => Vec::new(),
    }
}

fn responses(data: &mut Value) -> Option<Parts> {
    const WORDS: &str = "/delta";
    const SCORES: &str = "/logprobs";
    let event = data.get("type")?.as_str()?;
    // Each piece of a recording is Base64 that is complete in itself.
    if !event.ends_with(".delta") || event == "response.audio.delta" {
        return None;
    }
    let words = take_words(data, WORDS)?;
    let scores = take_scores(data, SCORES, &words);
    let mut places = vec![Place::words(WORDS)];
    if !scores.is_empty() {
        places.push(Place::scores(SCORES));
    }
    let head = data.take();
    let run = Run {
        words,
        scores,
        more: head.clone(),
        places,
    };
    Some(Parts {
        head,
        runs: vec![run],
        tail: None,
    })
}

fn messages(data: &mut Value) -> Option<Parts> {
    if data.get("type")? != "content_block_delta" {
        return None;
    }
    // Clients keep the last signature instead of adding up its pieces, so it has to stay whole.
    let member = ["text", "thinking", "partial_json"]
        .into_iter()
        .find(|member| data["delta"].get(member).is_some())?;
    let place = Place::words(&format!("/delta/{member}"));
    let words = take_words(data, &place.head)?;
    let head = data.take();
    let more = json!({
        "type": head["type"],
        "index": head["index"],
        "delta": {"type": head["delta"]["type"], member: ""},
    });
    let run = Run {
        words,
        scores: Vec::new(),
        more,
        places: vec![place],
    };
    Some(Parts {
        head,
        runs: vec![run],
        tail: None,
    })
}

fn gemini(data: &mut Value) -> Option<Parts> {
    let [candidate] = data.get("candidates")?.as_array()?.as_slice() else {
        return None;
    };
    let content = candidate.get("content")?.as_object()?;
    let [part] = content.get("parts")?.as_array()?.as_slice() else {
        return None;
    };
    let only = |object: &Object, members: [&str; 2]| {
        object.keys().all(|key| members.contains(&key.as_str()))
    };
    if !only(content, ["role", "parts"]) || !only(part.as_object()?, ["text", "thought"]) {
        return None;
    }
    let place = Place::words("/candidates/0/content/parts/0/text");
    let words = take_words(data, &place.head)?;
    let mut tail = data.take();
    let mut candidate = tail["candidates"][0].take();
    let mut head = tail.clone();
    head["candidates"][0] = json!({"content": candidate["content"].take()});
    if let Some(index) = candidate.get("index") {
        head["candidates"][0]["index"] = index.clone();
    }
    if let (Value::Object(head), Value::Object(candidate)) = (&mut head, &mut candidate) {
        // The names stand in every frame, and the counts only in the last one.
        head.retain(|key, value| key == "candidates" || value.is_string());
        candidate.remove("content");
    }
    let has_counts = tail.as_object()?.len() > head.as_object()?.len();
    let has_facts = candidate.as_object()?.keys().any(|key| key != "index");
    let tail = (has_counts || has_facts).then(|| {
        tail["candidates"][0] = candidate;
        tail
    });
    let run = Run {
        words,
        scores: Vec::new(),
        more: head.clone(),
        places: vec![place],
    };
    Some(Parts {
        head,
        runs: vec![run],
        tail,
    })
}

/// Words in a chunk of Chat.
struct Found {
    place: Place,
    /// The delta that brings more of them.
    more: Value,
    /// The member of `logprobs` that scores them.
    scores: Option<&'static str>,
}

impl Found {
    /// `head` and `at` are the places of the words in the delta of the chunk and in `more`.
    fn new(head: &str, at: &str, more: Value) -> Self {
        let pointer = |at| format!("/choices/0/delta/{at}");
        Self {
            place: Place {
                head: pointer(head),
                more: pointer(at),
                is_scores: false,
            },
            more,
            scores: None,
        }
    }

    fn member(name: &str) -> Self {
        Self::new(name, name, json!({name: ""}))
    }
}

fn chat(data: &mut Value) -> Option<Parts> {
    let [choice] = data.get("choices")?.as_array()?.as_slice() else {
        return None;
    };
    let index = choice.get("index").cloned();
    let found = chat_words(choice.get("delta")?.as_object()?);
    if found.is_empty() {
        return None;
    }
    let ends = |choice: &Value| {
        choice
            .get("finish_reason")
            .is_some_and(|name| !name.is_null())
    };
    let has_end = ends(choice) || data.get("usage").is_some_and(Value::is_object);
    let mut runs: Vec<(Run, Object, Value)> = Vec::with_capacity(found.len());
    for Found {
        place,
        more,
        scores,
    } in found
    {
        let words = take_words(data, &place.head)?;
        let Value::Object(more) = more else {
            continue;
        };
        // A thought can stand in several members, and a client that reads one of them compares it
        // with the others in the same chunk.
        let is_copy = |(run, known, _): &&mut (Run, Object, Value)| {
            run.words == words && more.keys().all(|key| !known.contains_key(key))
        };
        if let Some((run, known, _)) = runs.iter_mut().find(is_copy) {
            run.places.push(place);
            known.extend(more);
            continue;
        }
        let mut run = Run {
            words,
            scores: Vec::new(),
            more: Value::Null,
            places: vec![place],
        };
        let mut logprobs = Value::Null;
        if let Some(member) = scores {
            let at = format!("/choices/0/logprobs/{member}");
            run.scores = take_scores(data, &at, &run.words);
            if !run.scores.is_empty() {
                run.places.push(Place::scores(&at));
                logprobs = json!({member: []});
            }
        }
        runs.push((run, more, logprobs));
    }
    let mut head = data.take();
    let tail = has_end.then(|| {
        let mut tail = head.clone();
        tail["choices"][0]["delta"] = json!({});
        if let Some(Value::Object(choice)) = tail.pointer_mut("/choices/0") {
            choice.remove("logprobs");
        }
        if let Value::Object(head) = &mut head {
            head.remove("usage");
        }
        for name in ["finish_reason", "native_finish_reason"] {
            if let Some(reason) = head["choices"][0].get_mut(name) {
                *reason = Value::Null;
            }
        }
        tail
    });
    let runs = runs.into_iter().map(|(mut run, delta, logprobs)| {
        let mut choice = Object::new();
        choice.extend(index.clone().map(|index| ("index".to_owned(), index)));
        choice.insert("delta".to_owned(), Value::Object(delta));
        choice.insert("logprobs".to_owned(), logprobs);
        choice.insert("finish_reason".to_owned(), Value::Null);
        let mut more = head.clone();
        more["choices"] = json!([choice]);
        run.more = more;
        run
    });
    let runs = runs.collect();
    Some(Parts { head, runs, tail })
}

fn chat_words(delta: &Object) -> Vec<Found> {
    let has_words = |value: Option<&Value>| {
        let words = value.and_then(Value::as_str);
        words.is_some_and(|words| !words.is_empty())
    };
    let list = |key: &str| {
        let entries = delta.get(key).and_then(Value::as_array);
        entries.into_iter().flatten().enumerate()
    };
    let mut found = Vec::new();
    for name in ["reasoning", "reasoning_content"] {
        if has_words(delta.get(name)) {
            found.push(Found::member(name));
        }
    }
    for (at, entry) in list("reasoning_details") {
        for key in ["summary", "text"] {
            if has_words(entry.get(key)) {
                let mut more = entry.clone();
                more[key] = "".into();
                more.as_object_mut().map(|more| more.remove("signature"));
                found.push(Found::new(
                    &format!("reasoning_details/{at}/{key}"),
                    &format!("reasoning_details/0/{key}"),
                    json!({"reasoning_details": [more]}),
                ));
            }
        }
    }
    for name in ["content", "refusal"] {
        if has_words(delta.get(name)) {
            found.push(Found {
                scores: Some(name),
                ..Found::member(name)
            });
        }
    }
    for (at, call) in list("tool_calls") {
        // Without an index, nothing says which call goes on.
        let Some(index) = call.get("index") else {
            continue;
        };
        for (body, key) in [("function", "arguments"), ("custom", "input")] {
            if has_words(call.get(body).and_then(|body| body.get(key))) {
                found.push(Found::new(
                    &format!("tool_calls/{at}/{body}/{key}"),
                    &format!("tool_calls/0/{body}/{key}"),
                    json!({"tool_calls": [{"index": index, body: {key: ""}}]}),
                ));
            }
        }
    }
    let call = delta.get("function_call");
    if has_words(call.and_then(|call| call.get("arguments"))) {
        let at = "function_call/arguments";
        found.push(Found::new(
            at,
            at,
            json!({"function_call": {"arguments": ""}}),
        ));
    }
    found
}
